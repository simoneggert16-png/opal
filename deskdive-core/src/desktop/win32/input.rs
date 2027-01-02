use std::cell::{Cell, OnceCell};
use std::sync::{
    OnceLock,
    atomic::{AtomicI32, AtomicU64, Ordering},
    mpsc,
};

use tokio::sync::broadcast;
use windows_sys::Win32::{
    Foundation::{LRESULT, WAIT_FAILED, WPARAM},
    System::LibraryLoader::GetModuleHandleW,
    UI::Input::KeyboardAndMouse::*,
};

use super::*;

const MARKER: usize = 0x4444_5645;
const WARP_SETTLE_WINDOW_MS: u64 = 80;
const WARP_ECHO_MAX_DISPLACEMENT: f64 = 18.0;
const XBUTTON1: u16 = 0x0001;

/// Outcome of a Win32 message-pump step. Treating `-1` as truthy spins forever.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[allow(dead_code)]
pub(super) enum Pumped {
    Message,
    Quit,
    Failed,
}

#[allow(dead_code)]
pub(super) fn pumped(get_message: i32) -> Pumped {
    match get_message {
        0 => Pumped::Quit,
        -1 => Pumped::Failed,
        _ => Pumped::Message,
    }
}

/// Whether a message-loop exit lost the hooks unexpectedly: `GetMessageW`
/// failed (`-1`), or `WM_QUIT` arrived when shutdown was not requested.
pub(super) fn loop_lost(pumped: Pumped, stopping: bool) -> bool {
    match pumped {
        Pumped::Message => false,
        Pumped::Quit => !stopping,
        Pumped::Failed => true,
    }
}

/// Request shutdown even if the queue cannot accept `WM_QUIT`. Keeps the wait
/// bounded in case a callback stalls, and only clears `active_lost` after exit.
#[allow(dead_code)]
pub(super) fn shutdown_monitor(
    handle: Option<std::thread::JoinHandle<()>>,
    stopping: &std::sync::atomic::AtomicBool,
    active_lost: &std::sync::atomic::AtomicBool,
    post_quit: impl FnOnce() -> bool,
) -> bool {
    use std::time::Duration;

    stopping.store(true, Ordering::SeqCst);
    let Some(handle) = handle else {
        return false;
    };
    if !handle.is_finished() && !post_quit() {
        active_lost.store(true, Ordering::SeqCst);
    }
    let start = Instant::now();
    while !handle.is_finished() {
        if start.elapsed() >= Duration::from_secs(1)
            || handle.thread().id() == std::thread::current().id()
        {
            active_lost.store(true, Ordering::SeqCst);
            return false;
        }
        std::thread::sleep(Duration::from_millis(1));
    }
    let _ = handle.join();
    active_lost.store(false, Ordering::SeqCst);
    true
}

/// When the hook thread dies unexpectedly, Escape double-tap can no longer be
/// observed: emit two physical Escape presses as a fail-safe stop.
pub(super) fn hooks_lost(at: Instant) -> [InputEvent; 2] {
    let esc = |t| InputEvent {
        source: InputSource::Physical,
        at: t,
        kind: InputKind::Key {
            key: "Escape".into(),
            pressed: true,
        },
    };
    [esc(at), esc(at + std::time::Duration::from_millis(10))]
}

static CLOCK: OnceLock<Instant> = OnceLock::new();
static LAST_WARP_MS: AtomicU64 = AtomicU64::new(0);
static LAST_WARP_X: AtomicI32 = AtomicI32::new(0);
static LAST_WARP_Y: AtomicI32 = AtomicI32::new(0);
static LAST_WARP_SEQ: AtomicU64 = AtomicU64::new(0);

fn now_ms() -> u64 {
    CLOCK.get_or_init(Instant::now).elapsed().as_millis() as u64
}

fn mark_warp_settle() {
    LAST_WARP_MS.store(now_ms().max(1), Ordering::Release);
}

fn record_warp(x: i32, y: i32) {
    LAST_WARP_X.store(x, Ordering::Relaxed);
    LAST_WARP_Y.store(y, Ordering::Relaxed);
    LAST_WARP_MS.store(now_ms().max(1), Ordering::Relaxed);
    LAST_WARP_SEQ.fetch_add(1, Ordering::Release);
}

fn recent_synthetic_echo(dx: f64, dy: f64) -> bool {
    let last = LAST_WARP_MS.load(Ordering::Acquire);
    last != 0
        && now_ms().saturating_sub(last) <= WARP_SETTLE_WINDOW_MS
        && dx.hypot(dy) <= WARP_ECHO_MAX_DISPLACEMENT
}

pub(crate) fn is_own_input() -> bool {
    unsafe { GetMessageExtraInfo() as usize == MARKER }
}

fn send(inputs: &[INPUT]) -> Result<(), DesktopError> {
    let sent = unsafe {
        SendInput(
            inputs.len() as u32,
            inputs.as_ptr(),
            size_of::<INPUT>() as i32,
        )
    } as usize;
    if sent != inputs.len() {
        let error = io::Error::last_os_error();
        // The only batches are Unicode down/up pairs. Release a partial pair
        // here, since the outer driver cannot track individual UTF-16 units.
        if sent % 2 == 1 {
            unsafe { SendInput(1, &inputs[sent], size_of::<INPUT>() as i32) };
        }
        let operation = format!("SendInput ({sent}/{})", inputs.len());
        return Err(DesktopError::Backend(if error.raw_os_error() == Some(0) {
            operation
        } else {
            format!("{operation}: {error}")
        }));
    }
    Ok(())
}

fn mouse(dx: i32, dy: i32, data: u32, flags: MOUSE_EVENT_FLAGS) -> Result<(), DesktopError> {
    send(&[INPUT {
        r#type: INPUT_MOUSE,
        Anonymous: INPUT_0 {
            mi: MOUSEINPUT {
                dx,
                dy,
                mouseData: data,
                dwFlags: flags,
                time: 0,
                dwExtraInfo: MARKER,
            },
        },
    }])
}

fn absolute(pixel: i32, origin: i32, extent: u32) -> Result<i32, DesktopError> {
    let offset = i64::from(pixel) - i64::from(origin);
    if !(0..i64::from(extent)).contains(&offset) {
        return Err(DesktopError::InvalidInput(format!(
            "Screen coordinate {pixel}"
        )));
    }
    // SendInput quantizes an unsigned 16-bit axis into pixel bins. Aim
    // at the center of the target pixel, including on negative-origin screens.
    Ok(((2 * offset + 1) * 32768 / i64::from(extent)) as i32)
}

pub(super) fn move_to(x: i32, y: i32) -> Result<(), DesktopError> {
    // CRITICAL: Keep PerMonitorV2 active ACROSS SendInput! Dropping PhysicalPixels
    // before SendInput causes Windows to map 0..65535 onto the DPI-unaware virtual
    // screen (e.g. 3440x2340 instead of 4320x3240 on mixed-DPI dual monitors),
    // shifting every single click left & up by hundreds of pixels.
    let _pixels = gdi::PhysicalPixels::enter().map_err(backend)?;
    let bounds = gdi::workspace_current_dpi().map_err(backend)?;
    mouse(
        absolute(x, bounds.x, bounds.width)?,
        absolute(y, bounds.y, bounds.height)?,
        0,
        MOUSEEVENTF_ABSOLUTE | MOUSEEVENTF_VIRTUALDESK | MOUSEEVENTF_MOVE,
    )?;
    // Universal multi-monitor cross-DPI safety net: on asymmetric/mixed-DPI multi-monitor
    // topologies (negative origins, L-shaped monitors, 100%+200% scaling), SendInput can
    // occasionally clip by a few pixels on a cross-monitor jump. Verify physical position
    // and settle cleanly via SetCursorPos (retrying up to 3x across DPI boundaries).
    let mut actual = POINT::default();
    if unsafe { GetPhysicalCursorPos(&mut actual) } != 0
        && (actual.x.abs_diff(x) > 2 || actual.y.abs_diff(y) > 2)
    {
        let mut settled = None;
        for _ in 0..3 {
            mark_warp_settle();
            if unsafe { SetCursorPos(x, y) } == 0 {
                continue;
            }
            if unsafe { GetPhysicalCursorPos(&mut actual) } != 0 {
                settled = Some((actual.x, actual.y));
                if actual.x == x && actual.y == y {
                    break;
                }
            } else {
                settled = Some((x, y));
            }
        }
        if let Some((sx, sy)) = settled {
            record_warp(sx, sy);
        }
    }
    Ok(())
}

pub(super) fn button(button: MouseButton, pressed: bool) -> Result<(), DesktopError> {
    let _pixels = gdi::PhysicalPixels::enter().map_err(backend)?;
    let flags = match (button, pressed) {
        (MouseButton::Left, true) => MOUSEEVENTF_LEFTDOWN,
        (MouseButton::Left, false) => MOUSEEVENTF_LEFTUP,
        (MouseButton::Right, true) => MOUSEEVENTF_RIGHTDOWN,
        (MouseButton::Right, false) => MOUSEEVENTF_RIGHTUP,
        (MouseButton::Middle, true) => MOUSEEVENTF_MIDDLEDOWN,
        (MouseButton::Middle, false) => MOUSEEVENTF_MIDDLEUP,
    };
    mouse(0, 0, 0, flags)
}

pub(super) fn wheel(delta: i32) -> Result<(), DesktopError> {
    let _pixels = gdi::PhysicalPixels::enter().map_err(backend)?;
    mouse(
        0,
        0,
        delta.saturating_mul(WHEEL_DELTA as i32) as u32,
        MOUSEEVENTF_WHEEL,
    )
}

fn keyboard(vk: u16, scan: u16, flags: KEYBD_EVENT_FLAGS) -> INPUT {
    INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 {
            ki: KEYBDINPUT {
                wVk: vk,
                wScan: scan,
                dwFlags: flags,
                time: 0,
                dwExtraInfo: MARKER,
            },
        },
    }
}

fn virtual_key(key: &str) -> Option<u16> {
    Some(match key.to_ascii_lowercase().as_str() {
        "ctrl" | "control" => VK_CONTROL,
        "alt" | "option" => VK_MENU,
        "shift" => VK_SHIFT,
        "super" | "meta" | "win" | "windows" | "cmd" | "command" => VK_LWIN,
        "esc" | "escape" => VK_ESCAPE,
        "return" | "enter" => VK_RETURN,
        "tab" => VK_TAB,
        "backspace" => VK_BACK,
        "space" => VK_SPACE,
        "home" => VK_HOME,
        "end" => VK_END,
        "insert" => VK_INSERT,
        "delete" | "del" => VK_DELETE,
        "left" | "arrowleft" => VK_LEFT,
        "right" | "arrowright" => VK_RIGHT,
        "up" | "arrowup" => VK_UP,
        "down" | "arrowdown" => VK_DOWN,
        "pageup" | "page_up" => VK_PRIOR,
        "pagedown" | "page_down" => VK_NEXT,
        "capslock" | "caps_lock" => VK_CAPITAL,
        "printscreen" | "print_screen" | "prtsc" | "prtscn" | "print" | "snapshot" => VK_SNAPSHOT,
        "pause" | "break" => VK_PAUSE,
        "numlock" | "num_lock" => VK_NUMLOCK,
        "scrolllock" | "scroll_lock" => VK_SCROLL,
        "menu" | "apps" | "contextmenu" => VK_APPS,
        "volumemute" | "mute" => VK_VOLUME_MUTE,
        "volumedown" => VK_VOLUME_DOWN,
        "volumeup" => VK_VOLUME_UP,
        "mediaplaypause" | "playpause" => VK_MEDIA_PLAY_PAUSE,
        "medianext" | "nexttrack" => VK_MEDIA_NEXT_TRACK,
        "mediaprev" | "prevtrack" => VK_MEDIA_PREV_TRACK,
        name if name.chars().count() == 1 => {
            let ch = name.chars().next()?;
            if ch.is_ascii_alphanumeric() {
                u16::from((ch as u8).to_ascii_uppercase())
            } else {
                let code_unit = u16::try_from(ch as u32).ok()?;
                let hwnd = unsafe { GetForegroundWindow() };
                let thread_id = if hwnd.is_null() {
                    0
                } else {
                    unsafe { GetWindowThreadProcessId(hwnd, null_mut()) }
                };
                let layout = unsafe {
                    let hkl = GetKeyboardLayout(thread_id);
                    if hkl.is_null() {
                        GetKeyboardLayout(0)
                    } else {
                        hkl
                    }
                };
                let code = unsafe {
                    if layout.is_null() {
                        VkKeyScanW(code_unit)
                    } else {
                        VkKeyScanExW(code_unit, layout)
                    }
                };
                if code == -1 {
                    return None;
                }
                let vk = code as u16 & 0xff;
                if vk == 0 {
                    return None;
                }
                vk
            }
        }
        name => {
            let number = name.strip_prefix('f')?.parse::<u16>().ok()?;
            if !(1..=24).contains(&number) {
                return None;
            }
            VK_F1 + number - 1
        }
    })
}

/// Whether `SendInput` needs `KEYEVENTF_EXTENDEDKEY` for this key.
///
/// `MapVirtualKeyW(MAPVK_VK_TO_VSC_EX)` drops the `0xE0` prefix for the
/// arrow/navigation keys, which share scan codes with the numeric keypad.
/// Without the flag Windows reports the keypad scan code, so browsers see
/// e.g. `code="Numpad2"` for ArrowDown. Match those virtual keys explicitly
/// and keep the prefix check for keys that do carry it (e.g. `VK_LWIN`).
fn is_extended_key(vk: u16, scan_code: u32) -> bool {
    matches!(
        vk,
        VK_LEFT
            | VK_RIGHT
            | VK_UP
            | VK_DOWN
            | VK_HOME
            | VK_END
            | VK_PRIOR
            | VK_NEXT
            | VK_INSERT
            | VK_DELETE
            | VK_NUMLOCK
            | VK_DIVIDE
            | VK_SNAPSHOT
    ) || scan_code >> 8 == 0xe0
}

pub(super) fn validate_key(key: &str) -> Result<(), DesktopError> {
    virtual_key(key)
        .map(|_| ())
        .ok_or_else(|| DesktopError::InvalidInput(key.to_owned()))
}

pub(super) fn key(key: &str, pressed: bool) -> Result<(), DesktopError> {
    let vk = virtual_key(key).ok_or_else(|| DesktopError::InvalidInput(key.to_owned()))?;
    let code = unsafe { MapVirtualKeyW(vk.into(), MAPVK_VK_TO_VSC_EX) };
    let mut flags = if pressed { 0 } else { KEYEVENTF_KEYUP };
    if is_extended_key(vk, code) {
        flags |= KEYEVENTF_EXTENDEDKEY;
    }
    send(&[keyboard(vk, code as u16 & 0xff, flags)])
}

pub(super) fn type_char(ch: char) -> Result<(), DesktopError> {
    send(unicode_pairs(ch, &mut [INPUT::default(); 4]))
}

fn unicode_pairs(ch: char, inputs: &mut [INPUT; 4]) -> &[INPUT] {
    let mut written = 0;
    for &unit in ch.encode_utf16(&mut [0; 2]).iter() {
        inputs[written] = keyboard(0, unit, KEYEVENTF_UNICODE);
        inputs[written + 1] = keyboard(0, unit, KEYEVENTF_UNICODE | KEYEVENTF_KEYUP);
        written += 2;
    }
    &inputs[..written]
}

struct Watch {
    tx: broadcast::Sender<Result<InputEvent, String>>,
    cursor: Cell<POINT>,
    escape_down: Cell<bool>,
    last_warp_seq: Cell<u64>,
}

// Both low-level hooks execute on the thread which installed them. Keep
// callbacks short and never wait for the controller to consume an event.
thread_local! {
    static WATCH: OnceCell<Watch> = const { OnceCell::new() };
}

fn source(flags: u32, injected: u32, marker: usize) -> InputSource {
    if flags & injected != 0 || marker == MARKER {
        InputSource::Synthetic
    } else {
        InputSource::Physical
    }
}

fn is_on_pill(pt: POINT) -> bool {
    unsafe {
        let hwnd = WindowFromPoint(pt);
        if hwnd.is_null() {
            return false;
        }
        if !GetPropW(hwnd, PILL_PROPERTY).is_null() {
            return true;
        }
        let root = GetAncestor(hwnd, GA_ROOT);
        !root.is_null() && root != hwnd && !GetPropW(root, PILL_PROPERTY).is_null()
    }
}

fn is_opal_control_hotkey(vk: u16) -> bool {
    // Ignore bare modifiers (so starting Ctrl+Alt+M / Ctrl+Shift+Space never triggers takeover)
    // and ignore Opal's own control hotkeys (Ctrl+Alt+M Mute, Ctrl+Alt+Space Voice, etc.).
    if matches!(
        vk,
        VK_CONTROL
            | VK_LCONTROL
            | VK_RCONTROL
            | VK_MENU
            | VK_LMENU
            | VK_RMENU
            | VK_SHIFT
            | VK_LSHIFT
            | VK_RSHIFT
            | VK_LWIN
            | VK_RWIN
    ) {
        return true;
    }
    let ctrl = unsafe { GetAsyncKeyState(i32::from(VK_CONTROL)) } < 0;
    let alt = unsafe { GetAsyncKeyState(i32::from(VK_MENU)) } < 0;
    if ctrl && alt && matches!(vk, 0x4D /* M */ | 0x20 /* Space */ | 0x43 /* C */ | 0x56 /* V */) {
        return true;
    }
    false
}

impl Watch {
    fn emit(&self, source: InputSource, kind: InputKind) {
        let _ = self.tx.send(Ok(InputEvent {
            source,
            at: Instant::now(),
            kind,
        }));
    }

    fn on_mouse(&self, message: u32, event: &MSLLHOOKSTRUCT) {
        let warp_seq = LAST_WARP_SEQ.load(Ordering::Acquire);
        if warp_seq != self.last_warp_seq.get() {
            self.last_warp_seq.set(warp_seq);
            self.cursor.set(POINT {
                x: LAST_WARP_X.load(Ordering::Relaxed),
                y: LAST_WARP_Y.load(Ordering::Relaxed),
            });
        }
        // Track both sources so the next hardware delta never includes a
        // preceding SendInput jump.
        let previous = self.cursor.replace(event.pt);
        let src = source(event.flags, LLMHF_INJECTED, event.dwExtraInfo);
        let kind = match message {
            WM_MOUSEMOVE => {
                let dx = f64::from(event.pt.x) - f64::from(previous.x);
                let dy = f64::from(event.pt.y) - f64::from(previous.y);
                if src == InputSource::Physical
                    && (recent_synthetic_echo(dx, dy) || is_on_pill(event.pt))
                {
                    return;
                }
                InputKind::Motion { dx, dy }
            }
            WM_MOUSEWHEEL | WM_MOUSEHWHEEL => {
                let raw = i32::from((event.mouseData >> 16) as i16);
                let steps = raw / WHEEL_DELTA as i32;
                InputKind::Scroll {
                    delta: if steps == 0 { raw.signum() } else { steps },
                }
            }
            _ => {
                let (button, pressed) = match message {
                    WM_LBUTTONDOWN | WM_LBUTTONUP => {
                        (MouseButton::Left, message == WM_LBUTTONDOWN)
                    }
                    WM_RBUTTONDOWN | WM_RBUTTONUP => {
                        (MouseButton::Right, message == WM_RBUTTONDOWN)
                    }
                    WM_MBUTTONDOWN | WM_MBUTTONUP => {
                        (MouseButton::Middle, message == WM_MBUTTONDOWN)
                    }
                    WM_XBUTTONDOWN | WM_XBUTTONUP => {
                        // Preserve XBUTTON1 for Opal push-to-talk; treat other side buttons as takeover.
                        let xbutton = (event.mouseData >> 16) as u16;
                        if src == InputSource::Physical && xbutton == XBUTTON1 {
                            return;
                        }
                        (MouseButton::Middle, message == WM_XBUTTONDOWN)
                    }
                    _ => return,
                };
                let on_overlay = is_on_pill(event.pt);
                InputKind::Button {
                    button,
                    pressed,
                    on_overlay,
                }
            }
        };
        self.emit(src, kind);
    }

    fn on_key(&self, event: &KBDLLHOOKSTRUCT) {
        let src = source(event.flags, LLKHF_INJECTED, event.dwExtraInfo);
        // Never let hardware volume/media keys or Opal's own Mute/HUD hotkeys abort an active desktop task.
        if src == InputSource::Physical
            && (matches!(
                event.vkCode as u16,
                VK_VOLUME_MUTE
                    | VK_VOLUME_DOWN
                    | VK_VOLUME_UP
                    | VK_MEDIA_NEXT_TRACK
                    | VK_MEDIA_PREV_TRACK
                    | VK_MEDIA_STOP
                    | VK_MEDIA_PLAY_PAUSE
            ) || is_opal_control_hotkey(event.vkCode as u16))
        {
            return;
        }
        let pressed = event.flags & LLKHF_UP == 0;
        let escape = event.vkCode == u32::from(VK_ESCAPE);
        // Auto-repeat from one held Escape must not count as a second tap.
        if escape && src == InputSource::Physical && self.escape_down.replace(pressed) && pressed {
            return;
        }
        // Only Escape carries meaning for takeover. Don't collect typed text.
        let key = if escape { "Escape" } else { "Key" };
        self.emit(
            src,
            InputKind::Key {
                key: key.into(),
                pressed,
            },
        );
    }
}

unsafe extern "system" fn mouse_hook(code: i32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    if code == HC_ACTION as i32 {
        WATCH.with(|watch| {
            if let Some(watch) = watch.get() {
                watch.on_mouse(wp as u32, unsafe { &*(lp as *const MSLLHOOKSTRUCT) });
            }
        });
    }
    unsafe { CallNextHookEx(null_mut(), code, wp, lp) }
}

unsafe extern "system" fn key_hook(code: i32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    if code == HC_ACTION as i32 {
        WATCH.with(|watch| {
            if let Some(watch) = watch.get() {
                watch.on_key(unsafe { &*(lp as *const KBDLLHOOKSTRUCT) });
            }
        });
    }
    unsafe { CallNextHookEx(null_mut(), code, wp, lp) }
}

pub(super) struct Hooks([HHOOK; 2]);

impl Hooks {
    pub(super) fn install() -> io::Result<Self> {
        let mut hooks = Self([null_mut(); 2]);
        let module = unsafe { GetModuleHandleW(null()) };
        let callbacks: [(WINDOWS_HOOK_ID, HOOKPROC); 2] = [
            (WH_MOUSE_LL, Some(mouse_hook)),
            (WH_KEYBOARD_LL, Some(key_hook)),
        ];
        for (handle, (id, callback)) in hooks.0.iter_mut().zip(callbacks) {
            *handle = unsafe { SetWindowsHookExW(id, callback, module, 0) };
            if handle.is_null() {
                return Err(io::Error::last_os_error());
            }
        }
        Ok(hooks)
    }
}

impl Drop for Hooks {
    fn drop(&mut self) {
        for handle in self.0 {
            if !handle.is_null() {
                unsafe { UnhookWindowsHookEx(handle) };
            }
        }
    }
}

fn watch(
    tx: &broadcast::Sender<Result<InputEvent, String>>,
    ready: mpsc::SyncSender<()>,
) -> io::Result<()> {
    let _pixels = PhysicalPixels::enter()?;
    let mut cursor = POINT::default();
    if unsafe { GetPhysicalCursorPos(&mut cursor) } == 0 {
        return Err(io::Error::last_os_error());
    }
    WATCH.with(|state| {
        let _ = state.set(Watch {
            tx: tx.clone(),
            cursor: Cell::new(cursor),
            escape_down: Cell::new(false),
            last_warp_seq: Cell::new(LAST_WARP_SEQ.load(Ordering::Acquire)),
        });
    });
    let _hooks = Hooks::install()?;
    let _ = ready.send(());
    let mut msg = MSG::default();
    while tx.receiver_count() != 0 {
        // Low-level events wake the thread immediately. The timeout only
        // bounds teardown after the stream has been dropped.
        unsafe {
            if MsgWaitForMultipleObjectsEx(0, null(), 50, QS_ALLINPUT, MWMO_INPUTAVAILABLE)
                == WAIT_FAILED
            {
                if loop_lost(Pumped::Failed, tx.receiver_count() == 0) {
                    for ev in hooks_lost(Instant::now()) {
                        let _ = tx.send(Ok(ev));
                    }
                }
                return Err(io::Error::last_os_error());
            }
            while PeekMessageW(&mut msg, null_mut(), 0, 0, PM_REMOVE) != 0 {
                if msg.message == WM_QUIT {
                    let stopping = tx.receiver_count() == 0;
                    if loop_lost(Pumped::Quit, stopping) {
                        for ev in hooks_lost(Instant::now()) {
                            let _ = tx.send(Ok(ev));
                        }
                    }
                    return Ok(());
                }
                DispatchMessageW(&msg);
            }
        }
    }
    Ok(())
}

pub(super) fn events() -> BoxStream<'static, Result<InputEvent, DesktopError>> {
    let (tx, rx) = broadcast::channel(4096);
    let (ready, installed) = mpsc::sync_channel(1);
    let thread = std::thread::Builder::new()
        .name("deskdive-input".into())
        .spawn(move || {
            if let Err(error) = watch(&tx, ready) {
                let _ = tx.send(Err(error.to_string()));
            }
        });
    if let Err(error) = thread {
        return Box::pin(futures::stream::once(async move { Err(backend(error)) }));
    }
    // events() must return only after the hooks can observe the first action.
    let _ = installed.recv();
    Box::pin(futures::stream::unfold(rx, |mut rx| async move {
        loop {
            match rx.recv().await {
                Ok(event) => return Some((event.map_err(DesktopError::Backend), rx)),
                Err(broadcast::error::RecvError::Lagged(n)) => {
                    tracing::warn!("input hook lagged by {n} events");
                    continue;
                }
                Err(broadcast::error::RecvError::Closed) => return None,
            }
        }
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn virtual_screen_pixels_round_trip_through_sendinput() {
        let origin = -2560;
        for extent in [1_u32, 1920, 2560 + 3840] {
            for offset in 0..extent {
                let axis = absolute(origin + offset as i32, origin, extent).unwrap();
                assert_eq!((axis as u32 * extent) >> 16, offset);
            }
            assert!(absolute(origin - 1, origin, extent).is_err());
            assert!(absolute(origin + extent as i32, origin, extent).is_err());
        }
    }

    #[test]
    fn injected_flags_and_own_marker_each_identify_synthetic_events() {
        assert_eq!(source(0, LLMHF_INJECTED, MARKER), InputSource::Synthetic);
        assert_eq!(
            source(LLMHF_INJECTED, LLMHF_INJECTED, 0),
            InputSource::Synthetic
        );
        assert_eq!(
            source(LLKHF_INJECTED, LLKHF_INJECTED, 0),
            InputSource::Synthetic
        );
        assert_eq!(source(LLKHF_UP, LLKHF_INJECTED, 0), InputSource::Physical);
    }

    #[test]
    fn unicode_pairs_release_each_tagged_utf16_unit() {
        for ch in ['A', '字', '🌊'] {
            let mut buffer = [INPUT::default(); 4];
            let inputs = unicode_pairs(ch, &mut buffer);
            assert_eq!(inputs.len(), ch.len_utf16() * 2);
            for (pair, unit) in inputs
                .as_chunks::<2>()
                .0
                .iter()
                .zip(ch.encode_utf16(&mut [0; 2]))
            {
                for (input, flags) in pair
                    .iter()
                    .zip([KEYEVENTF_UNICODE, KEYEVENTF_UNICODE | KEYEVENTF_KEYUP])
                {
                    assert_eq!(input.r#type, INPUT_KEYBOARD);
                    let event = unsafe { input.Anonymous.ki };
                    assert_eq!(
                        (event.wVk, event.wScan, event.dwFlags, event.dwExtraInfo),
                        (0, *unit, flags, MARKER)
                    );
                }
            }
        }
    }

    #[test]
    fn arrow_and_navigation_keys_are_extended_without_e0_prefix() {
        // Scan codes as returned by MapVirtualKeyW(MAPVK_VK_TO_VSC_EX) on
        // Windows 11: no 0xE0 prefix, shared with the numeric keypad.
        for (vk, scan_code) in [
            (VK_LEFT, 0x004b),
            (VK_UP, 0x0048),
            (VK_RIGHT, 0x004d),
            (VK_DOWN, 0x0050),
            (VK_HOME, 0x0047),
            (VK_END, 0x004f),
            (VK_PRIOR, 0x0049),
            (VK_NEXT, 0x0051),
            (VK_INSERT, 0x0052),
            (VK_DELETE, 0x0053),
            (VK_NUMLOCK, 0x0045),
            (VK_DIVIDE, 0x0035),
            (VK_SNAPSHOT, 0x0037),
        ] {
            assert!(is_extended_key(vk, scan_code), "vk {vk:#x}");
        }
        // Keys that do carry the prefix stay extended via the scan code.
        assert!(is_extended_key(VK_LWIN, 0xe05b));
        // Ordinary keys are not extended.
        assert!(!is_extended_key(u16::from(b'A'), 0x001e));
        assert!(!is_extended_key(VK_RETURN, 0x001c));
        assert!(!is_extended_key(VK_ESCAPE, 0x0001));
        assert!(!is_extended_key(VK_F1, 0x003b));
        assert!(!is_extended_key(VK_SPACE, 0x0039));
        assert_eq!(virtual_key("PrintScreen"), Some(VK_SNAPSHOT));
        assert_eq!(virtual_key("PrtSc"), Some(VK_SNAPSHOT));
        assert_eq!(virtual_key("Menu"), Some(VK_APPS));
        assert_eq!(virtual_key("🌊"), None);
    }

    #[test]
    fn held_escape_is_one_tap_until_physical_release() {
        let (tx, mut rx) = broadcast::channel(8);
        let watch = Watch {
            tx,
            cursor: Cell::default(),
            escape_down: Cell::new(false),
            last_warp_seq: Cell::new(LAST_WARP_SEQ.load(Ordering::Acquire)),
        };
        let mut event = KBDLLHOOKSTRUCT {
            vkCode: u32::from(VK_ESCAPE),
            ..Default::default()
        };
        for flags in [0, 0, LLKHF_UP | LLKHF_INJECTED, 0, LLKHF_UP, 0] {
            event.flags = flags;
            watch.on_key(&event);
        }
        let taps = std::iter::from_fn(|| rx.try_recv().ok())
            .filter(|event| {
                matches!(event, Ok(InputEvent {
                source: InputSource::Physical, kind: InputKind::Key { key, pressed: true }, ..
            }) if key == "Escape")
            })
            .count();
        assert_eq!(taps, 2);
    }

    #[test]
    fn warp_resets_cursor_and_only_suppresses_small_echo() {
        let (tx, mut rx) = broadcast::channel(8);
        let watch = Watch {
            tx,
            cursor: Cell::new(POINT { x: 100, y: 100 }),
            escape_down: Cell::new(false),
            last_warp_seq: Cell::new(LAST_WARP_SEQ.load(Ordering::Acquire)),
        };
        record_warp(2500, 500);
        // Tiny echo right after warp (dx=2, dy=1 -> hypot ~2.2 <= 18.0) is suppressed,
        // and cursor resets to the warped position rather than emitting dx=2402.
        let small = MSLLHOOKSTRUCT {
            pt: POINT { x: 2502, y: 501 },
            ..Default::default()
        };
        watch.on_mouse(WM_MOUSEMOVE, &small);
        assert!(rx.try_recv().is_err());

        // Deliberate physical hand grab (dx=40, dy=0 -> hypot 40.0 > 18.0) triggers immediately.
        let grab = MSLLHOOKSTRUCT {
            pt: POINT { x: 2542, y: 501 },
            ..Default::default()
        };
        watch.on_mouse(WM_MOUSEMOVE, &grab);
        assert!(matches!(
            rx.try_recv(),
            Ok(Ok(InputEvent {
                source: InputSource::Physical,
                kind: InputKind::Motion { dx, dy },
                ..
            })) if (dx - 40.0).abs() < f64::EPSILON && dy.abs() < f64::EPSILON
        ));
    }

    #[test]
    fn xbutton_side_buttons_trigger_takeover_while_preserving_xbutton1_ptt() {
        let (tx, mut rx) = broadcast::channel(8);
        let watch = Watch {
            tx,
            cursor: Cell::default(),
            escape_down: Cell::new(false),
            last_warp_seq: Cell::new(LAST_WARP_SEQ.load(Ordering::Acquire)),
        };
        // Physical XBUTTON1 is Opal push-to-talk and must not trigger takeover.
        let ptt = MSLLHOOKSTRUCT {
            mouseData: u32::from(XBUTTON1) << 16,
            ..Default::default()
        };
        watch.on_mouse(WM_XBUTTONDOWN, &ptt);
        assert!(rx.try_recv().is_err());

        // Physical XBUTTON2 triggers takeover cleanly.
        let xb2 = MSLLHOOKSTRUCT {
            mouseData: 2u32 << 16,
            ..Default::default()
        };
        watch.on_mouse(WM_XBUTTONDOWN, &xb2);
        assert!(matches!(
            rx.try_recv(),
            Ok(Ok(InputEvent {
                source: InputSource::Physical,
                kind: InputKind::Button {
                    button: MouseButton::Middle,
                    pressed: true,
                    ..
                },
                ..
            }))
        ));
    }

    #[test]
    fn message_loop_failure_and_shutdown_monitor_behave_safely() {
        use std::sync::{Arc, atomic::AtomicBool, mpsc::channel};
        use std::time::Duration;

        assert_eq!(pumped(1), Pumped::Message);
        assert_eq!(pumped(0), Pumped::Quit);
        assert_eq!(pumped(-1), Pumped::Failed);
        assert!(!loop_lost(Pumped::Message, false));
        assert!(!loop_lost(Pumped::Quit, true));
        assert!(loop_lost(Pumped::Quit, false));
        assert!(loop_lost(Pumped::Failed, false));
        assert!(loop_lost(Pumped::Failed, true));

        let events = hooks_lost(Instant::now());
        assert_eq!(events.len(), 2);
        for ev in &events {
            assert!(matches!(
                ev,
                InputEvent {
                    source: InputSource::Physical,
                    kind: InputKind::Key { key, pressed: true },
                    ..
                } if key == "Escape"
            ));
        }

        // Shutdown succeeds cleanly even if PostThreadMessage(WM_QUIT) fails.
        let stopping = Arc::new(AtomicBool::new(false));
        let worker_stop = Arc::clone(&stopping);
        let (tick_tx, tick_rx) = channel();
        let handle = std::thread::spawn(move || {
            tick_rx.recv_timeout(Duration::from_secs(2)).unwrap();
            assert!(worker_stop.load(Ordering::SeqCst));
        });
        let lost = AtomicBool::new(true);
        assert!(shutdown_monitor(Some(handle), &stopping, &lost, || {
            tick_tx.send(()).unwrap();
            false
        }));
        assert!(!lost.load(Ordering::SeqCst));
    }
}
