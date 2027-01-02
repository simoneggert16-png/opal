//! Bounded UI Automation reader and action runner on a dedicated MTA worker thread.
//! Pure classification, password-scrubbing, offscreen-pruning, and action-planning
//! helpers are separated from the COM implementation so every invariant is unit-tested.

use crate::desktop::{DesktopError, Rect, SemanticNode, SemanticOp, semantic_patterns};

pub(crate) const MAX_NODES: usize = 3000;
pub(crate) const MAX_SEEN: usize = 60_000;
pub(crate) const MAX_DEPTH: usize = 40;
pub(crate) const MAX_VALUE_CHARS: usize = 200;
pub(crate) const MAX_DOC_READBACK_BYTES: usize = 65_536;

#[allow(dead_code)]
pub(crate) mod control {
    pub const BUTTON: i32 = 50000;
    pub const CHECK_BOX: i32 = 50002;
    pub const COMBO_BOX: i32 = 50003;
    pub const EDIT: i32 = 50004;
    pub const HYPERLINK: i32 = 50005;
    pub const IMAGE: i32 = 50006;
    pub const LIST_ITEM: i32 = 50007;
    pub const MENU_ITEM: i32 = 50011;
    pub const RADIO_BUTTON: i32 = 50013;
    pub const SLIDER: i32 = 50015;
    pub const SPINNER: i32 = 50016;
    pub const TAB_ITEM: i32 = 50019;
    pub const TEXT: i32 = 50020;
    pub const TREE_ITEM: i32 = 50024;
    pub const DATA_ITEM: i32 = 50029;
    pub const DOCUMENT: i32 = 50030;
    pub const SPLIT_BUTTON: i32 = 50031;
    pub const WINDOW: i32 = 50032;
    pub const PANE: i32 = 50033;
}

pub(crate) fn role(control_type: i32) -> &'static str {
    use control::*;
    match control_type {
        BUTTON | SPLIT_BUTTON => "button",
        EDIT => "field",
        DOCUMENT => "document",
        HYPERLINK => "link",
        TAB_ITEM => "tab",
        MENU_ITEM => "menuitem",
        DATA_ITEM => "cell",
        LIST_ITEM | TREE_ITEM => "row",
        CHECK_BOX => "checkbox",
        RADIO_BUTTON => "radio",
        COMBO_BOX => "combobox",
        SLIDER | SPINNER => "slider",
        TEXT => "text",
        IMAGE => "image",
        WINDOW => "window",
        _ => "group",
    }
}

#[allow(dead_code)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum EntryReason {
    Unsupported,
    AccessDenied,
    NoValue,
    QueryFailed,
    Timeout,
    FocusChanged,
    Excluded,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ButtonPasswordClearance {
    Clear,
    Protected,
    Incomplete,
}

/// UIA returns `NotSupported` (`EntryReason::Unsupported`) for `IsPassword` on
/// non-edit controls such as top-level windows, panes, and buttons when
/// `ignoreDefaultValue` is true. Only a confirmed `true` blocks, and only
/// genuine query/access failures mark traversal incomplete.
pub(crate) fn classify_button_password(result: Result<bool, EntryReason>) -> ButtonPasswordClearance {
    match result {
        Ok(false) | Err(EntryReason::Unsupported) => ButtonPasswordClearance::Clear,
        Ok(true) => ButtonPasswordClearance::Protected,
        Err(_) => ButtonPasswordClearance::Incomplete,
    }
}

/// A button that does not implement `InvokePattern` (for example a toggle or
/// dropdown button) can return `NotSupported` when `ignoreDefaultValue` is
/// true. Treat that as `Some(false)` instead of aborting traversal.
pub(crate) fn classify_button_invokable(result: Result<bool, EntryReason>) -> Option<bool> {
    match result {
        Ok(available) => Some(available),
        Err(EntryReason::Unsupported) => Some(false),
        Err(_) => None,
    }
}

pub(crate) fn reads_value(control_type: i32, is_password: bool, under_password: bool) -> bool {
    !is_password && !under_password && matches!(control_type, control::EDIT | control::COMBO_BOX)
}

pub(crate) fn clip_value(v: &str) -> String {
    v.chars().take(MAX_VALUE_CHARS).collect()
}

pub(crate) fn truncate_utf8_bytes(s: &str, max_bytes: usize) -> String {
    if s.len() <= max_bytes {
        return s.to_owned();
    }
    let mut end = max_bytes;
    while end > 0 && !s.is_char_boundary(end) {
        end -= 1;
    }
    s[..end].to_owned()
}

fn non_empty(s: &str) -> Option<String> {
    (!s.trim().is_empty()).then(|| s.to_owned())
}

#[allow(dead_code)]
#[derive(Debug, Clone, Default)]
pub(crate) struct RawNode {
    pub node_id: u64,
    pub control_type: i32,
    pub name: String,
    pub help_text: String,
    pub automation_id: String,
    pub bounds: Option<Rect>,
    pub enabled: bool,
    pub is_password: bool,
    pub focused: bool,
    pub offscreen: bool,
    pub value: Option<String>,
    pub toggle_state: Option<bool>,
    pub patterns: u8,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct Budget {
    pub kept: usize,
    pub seen: usize,
}

impl Budget {
    pub(crate) fn spent(&self) -> bool {
        self.kept >= MAX_NODES || self.seen >= MAX_SEEN
    }
}

/// Scrubs password fields (and descendants) so secrets never leave the UIA worker.
pub(crate) fn scrub_node(raw: &RawNode, under_password: bool) -> SemanticNode {
    if raw.is_password || under_password {
        return SemanticNode {
            node_id: raw.node_id,
            role: "password".into(),
            title: None,
            label: None,
            id: None,
            bounds: raw.bounds,
            enabled: raw.enabled,
            secure: true,
            focused: raw.focused,
            value: None,
            toggle_state: None,
            patterns: 0,
        };
    }
    let value = if reads_value(raw.control_type, false, false) {
        raw.value.as_deref().map(clip_value)
    } else {
        None
    };
    SemanticNode {
        node_id: raw.node_id,
        role: role(raw.control_type).into(),
        title: non_empty(&raw.name),
        label: non_empty(&raw.help_text),
        id: non_empty(&raw.automation_id),
        bounds: raw.bounds,
        enabled: raw.enabled,
        secure: false,
        focused: raw.focused,
        value,
        toggle_state: raw.toggle_state,
        patterns: raw.patterns,
    }
}

/// Decides whether a UIA element should be emitted into the bounded semantic table.
/// Root (`depth == 0`), password fields, and focused elements are always kept even
/// when reported offscreen so focus/password checks never miss them.
pub(crate) fn should_keep_node(
    depth: usize,
    offscreen: bool,
    is_password: bool,
    focused: bool,
    bounds: Option<Rect>,
    viewport: Option<Rect>,
) -> bool {
    if depth == 0 || is_password || focused || !offscreen {
        return true;
    }
    let Some(r) = bounds else {
        return false;
    };
    if r.width <= 1 || r.height <= 1 {
        return false;
    }
    match viewport {
        None => true,
        Some(v) => {
            let (cx, cy) = r.center();
            v.contains(cx, cy)
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum UiaAct {
    Invoke,
    Toggle,
    Select,
    Expand,
    Focus,
    DefaultAction,
    SetValue(String),
    ReadText,
    ReadToggle,
}

/// Chooses the UIA pattern for an action without moving the mouse cursor.
/// Respects strict password protection and background focus refusal.
pub(crate) fn plan_act(
    role_str: &str,
    is_password: bool,
    patterns: u8,
    op: &SemanticOp,
    keep_mouse_free: bool,
) -> Result<UiaAct, DesktopError> {
    use semantic_patterns as pat;

    match op {
        SemanticOp::ReadText => {
            if is_password {
                return Err(DesktopError::ProtectedContent(
                    "secure password field text cannot be read".into(),
                ));
            }
            return Ok(UiaAct::ReadText);
        }
        SemanticOp::ReadToggle => {
            if is_password {
                return Err(DesktopError::ProtectedContent(
                    "secure password field cannot be queried".into(),
                ));
            }
            return Ok(UiaAct::ReadToggle);
        }
        _ => {}
    }

    if keep_mouse_free && is_password {
        return Err(DesktopError::BackgroundFocusRefused(
            "password field cannot be focused or acted on in background mode".into(),
        ));
    }

    let is_field = matches!(role_str, "field" | "combobox" | "document");
    if is_password {
        return match op {
            SemanticOp::Focus | SemanticOp::Press => Ok(UiaAct::Focus),
            SemanticOp::Insert(_) => Err(DesktopError::ProtectedContent(
                "secure password field cannot be typed via UIA".into(),
            )),
            SemanticOp::ReadText | SemanticOp::ReadToggle => unreachable!(),
        };
    }

    if keep_mouse_free {
        let wants_focus = match op {
            SemanticOp::Focus => true,
            SemanticOp::Press => {
                is_field
                    && (patterns & (pat::INVOKE | pat::TOGGLE | pat::SELECTION_ITEM | pat::EXPAND_COLLAPSE))
                        == 0
            }
            SemanticOp::Insert(_) => false,
            SemanticOp::ReadText | SemanticOp::ReadToggle => unreachable!(),
        };
        if wants_focus {
            return Err(DesktopError::BackgroundFocusRefused(
                "focusing would steal the foreground window in background mode".into(),
            ));
        }
    }

    match op {
        SemanticOp::Focus => Ok(UiaAct::Focus),
        SemanticOp::Press if patterns & pat::INVOKE != 0 => Ok(UiaAct::Invoke),
        SemanticOp::Press if patterns & pat::TOGGLE != 0 => Ok(UiaAct::Toggle),
        SemanticOp::Press if patterns & pat::SELECTION_ITEM != 0 => Ok(UiaAct::Select),
        SemanticOp::Press if patterns & pat::EXPAND_COLLAPSE != 0 => Ok(UiaAct::Expand),
        SemanticOp::Press if is_field => Ok(UiaAct::Focus),
        SemanticOp::Press if !keep_mouse_free => Ok(UiaAct::Focus),
        SemanticOp::Press if patterns & pat::DEFAULT_ACTION != 0 => Ok(UiaAct::DefaultAction),
        SemanticOp::Press => Err(DesktopError::BackgroundFocusRefused(
            "element has no non-focusing press pattern in background mode".into(),
        )),
        SemanticOp::Insert(text) if patterns & pat::VALUE != 0 => Ok(UiaAct::SetValue(text.clone())),
        SemanticOp::Insert(_) => Err(DesktopError::InvalidInput(
            "element does not support ValuePattern".into(),
        )),
        SemanticOp::ReadText | SemanticOp::ReadToggle => unreachable!(),
    }
}

#[cfg(windows)]
mod native {
    use std::{
        collections::HashMap,
        sync::{OnceLock, mpsc},
        time::Duration,
    };

    use windows::{
        Win32::{
            System::{
                Com::{CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx, CoUninitialize},
                Variant::{VARIANT, VT_BOOL, VT_EMPTY, VT_UNKNOWN},
            },
            UI::{
                Accessibility::{
                    CUIAutomation, IUIAutomation, IUIAutomationElement,
                    IUIAutomationExpandCollapsePattern, IUIAutomationInvokePattern,
                    IUIAutomationLegacyIAccessiblePattern, IUIAutomationSelectionItemPattern,
                    IUIAutomationTextPattern, IUIAutomationTogglePattern,
                    IUIAutomationValuePattern, ToggleState_On, UIA_AutomationIdPropertyId,
                    UIA_ControlTypePropertyId,
                    UIA_ExpandCollapsePatternId,
                    UIA_HelpTextPropertyId, UIA_InvokePatternId,
                    UIA_IsExpandCollapsePatternAvailablePropertyId,
                    UIA_IsInvokePatternAvailablePropertyId,
                    UIA_IsLegacyIAccessiblePatternAvailablePropertyId, UIA_IsOffscreenPropertyId,
                    UIA_IsPasswordPropertyId, UIA_IsSelectionItemPatternAvailablePropertyId,
                    UIA_IsTogglePatternAvailablePropertyId, UIA_IsValuePatternAvailablePropertyId,
                    UIA_LegacyIAccessiblePatternId, UIA_NamePropertyId,
                    UIA_PROPERTY_ID, UIA_ProcessIdPropertyId, UIA_SelectionItemPatternId,
                    UIA_TextPatternId, UIA_TogglePatternId, UIA_ValuePatternId,
                },
                WindowsAndMessaging::GetForegroundWindow,
            },
        },
        core::{BSTR, Interface, IUnknown},
    };

    use super::*;
    use crate::desktop::win32::focus;

    const WORKER_TIMEOUT: Duration = Duration::from_secs(5);
    const PASSWORD_PROBE_TIMEOUT: Duration = Duration::from_millis(500);

    struct CachedElement {
        element: IUIAutomationElement,
        is_password: bool,
        under_password: bool,
        role: String,
        patterns: u8,
        pid: u32,
        start_time: u64,
    }

    enum Request {
        Observe {
            reply: mpsc::SyncSender<Result<Vec<SemanticNode>, DesktopError>>,
        },
        Act {
            node_id: u64,
            op: SemanticOp,
            keep_mouse_free: bool,
            reply: mpsc::SyncSender<Result<Option<String>, DesktopError>>,
        },
        IsFocusedPassword {
            reply: mpsc::SyncSender<bool>,
        },
    }

    struct Worker {
        tx: mpsc::SyncSender<Request>,
    }

    struct Apartment;
    impl Drop for Apartment {
        fn drop(&mut self) {
            unsafe { CoUninitialize() };
        }
    }

    fn worker() -> Result<&'static Worker, DesktopError> {
        static WORKER: OnceLock<Result<Worker, String>> = OnceLock::new();
        let init = WORKER.get_or_init(|| {
            let (tx, rx) = mpsc::sync_channel::<Request>(32);
            let (ready_tx, ready_rx) = mpsc::sync_channel::<Result<(), String>>(1);
            std::thread::Builder::new()
                .name("deskdive-uia".into())
                .spawn(move || run_worker(rx, ready_tx))
                .map_err(|e| format!("failed to spawn UIA thread: {e}"))?;
            match ready_rx.recv_timeout(Duration::from_secs(5)) {
                Ok(Ok(())) => Ok(Worker { tx }),
                Ok(Err(e)) => Err(e),
                Err(_) => Err("UIA worker initialization timed out".into()),
            }
        });
        init.as_ref().map_err(|e| DesktopError::Unavailable(e.clone()))
    }

    fn run_worker(rx: mpsc::Receiver<Request>, ready: mpsc::SyncSender<Result<(), String>>) {
        let hr = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
        if hr.is_err() {
            let _ = ready.send(Err(format!("CoInitializeEx failed: {hr:?}")));
            return;
        }
        let _apt = Apartment;
        let uia: IUIAutomation =
            match unsafe { CoCreateInstance(&CUIAutomation, None, CLSCTX_INPROC_SERVER) } {
                Ok(u) => u,
                Err(e) => {
                    let _ = ready.send(Err(format!("CoCreateInstance(CUIAutomation): {e}")));
                    return;
                }
            };
        let _ = ready.send(Ok(()));

        let mut store: HashMap<u64, CachedElement> = HashMap::new();
        let mut next_id: u64 = 1;

        while let Ok(req) = rx.recv() {
            match req {
                Request::Observe { reply } => {
                    let res = observe_impl(&uia, &mut store, &mut next_id);
                    let _ = reply.send(res);
                }
                Request::Act {
                    node_id,
                    op,
                    keep_mouse_free,
                    reply,
                } => {
                    let res = act_impl(&uia, &store, node_id, &op, keep_mouse_free);
                    let _ = reply.send(res);
                }
                Request::IsFocusedPassword { reply } => {
                    let _ = reply.send(is_focused_password_impl(&uia));
                }
            }
        }
    }

    fn is_not_supported(uia: &IUIAutomation, variant: &VARIANT) -> bool {
        let Ok(unsupported) = (unsafe { uia.ReservedNotSupportedValue() }) else {
            return false;
        };
        if variant.vt() != VT_UNKNOWN {
            return false;
        }
        IUnknown::try_from(variant)
            .ok()
            .is_some_and(|u| u.as_raw() == unsupported.as_raw())
    }

    fn checked_boolean(uia: &IUIAutomation, variant: &VARIANT) -> Result<bool, EntryReason> {
        if is_not_supported(uia, variant) {
            return Err(EntryReason::Unsupported);
        }
        let vt = variant.vt();
        if vt == VT_EMPTY {
            return Err(EntryReason::NoValue);
        }
        if vt != VT_BOOL {
            return Err(EntryReason::QueryFailed);
        }
        bool::try_from(variant).map_err(|_| EntryReason::NoValue)
    }

    fn prop_bool(
        uia: &IUIAutomation,
        el: &IUIAutomationElement,
        prop: UIA_PROPERTY_ID,
    ) -> Result<bool, EntryReason> {
        let val = unsafe { el.GetCurrentPropertyValueEx(prop, true) }
            .map_err(|_| EntryReason::QueryFailed)?;
        checked_boolean(uia, &val)
    }

    fn prop_i32(el: &IUIAutomationElement, prop: UIA_PROPERTY_ID) -> Option<i32> {
        let val = unsafe { el.GetCurrentPropertyValue(prop) }.ok()?;
        i32::try_from(&val).ok()
    }

    fn prop_string(
        uia: &IUIAutomation,
        el: &IUIAutomationElement,
        prop: UIA_PROPERTY_ID,
    ) -> String {
        let Ok(val) = (unsafe { el.GetCurrentPropertyValueEx(prop, true) }) else {
            return String::new();
        };
        if is_not_supported(uia, &val) || val.vt() == VT_EMPTY {
            return String::new();
        }
        BSTR::try_from(&val)
            .map(|b| b.to_string())
            .unwrap_or_default()
    }

    fn prop_rect(el: &IUIAutomationElement) -> Option<Rect> {
        let raw = unsafe { el.CurrentBoundingRectangle() }.ok()?;
        let width = u32::try_from(raw.right.saturating_sub(raw.left)).ok()?;
        let height = u32::try_from(raw.bottom.saturating_sub(raw.top)).ok()?;
        (width > 0 && height > 0).then_some(Rect {
            x: raw.left,
            y: raw.top,
            width,
            height,
        })
    }

    fn read_patterns(uia: &IUIAutomation, el: &IUIAutomationElement, is_password: bool) -> u8 {
        if is_password {
            return 0;
        }
        use semantic_patterns as pat;
        let mut flags = 0u8;
        let check = |prop| {
            classify_button_invokable(prop_bool(uia, el, prop)).unwrap_or(false)
        };
        if check(UIA_IsInvokePatternAvailablePropertyId) {
            flags |= pat::INVOKE;
        }
        if check(UIA_IsTogglePatternAvailablePropertyId) {
            flags |= pat::TOGGLE;
        }
        if check(UIA_IsSelectionItemPatternAvailablePropertyId) {
            flags |= pat::SELECTION_ITEM;
        }
        if check(UIA_IsExpandCollapsePatternAvailablePropertyId) {
            flags |= pat::EXPAND_COLLAPSE;
        }
        if check(UIA_IsValuePatternAvailablePropertyId) {
            flags |= pat::VALUE;
        }
        if check(UIA_IsLegacyIAccessiblePatternAvailablePropertyId) {
            flags |= pat::DEFAULT_ACTION;
        }
        flags
    }

    fn read_value_if_allowed(
        el: &IUIAutomationElement,
        control_type: i32,
        is_password: bool,
        under_password: bool,
        patterns: u8,
    ) -> Option<String> {
        if !reads_value(control_type, is_password, under_password)
            || patterns & semantic_patterns::VALUE == 0
        {
            return None;
        }
        let pat: IUIAutomationValuePattern =
            unsafe { el.GetCurrentPatternAs(UIA_ValuePatternId) }.ok()?;
        let val = unsafe { pat.CurrentValue() }.ok()?;
        Some(clip_value(&val.to_string()))
    }

    fn read_toggle_state(el: &IUIAutomationElement, patterns: u8) -> Option<bool> {
        if patterns & semantic_patterns::TOGGLE == 0 {
            return None;
        }
        let pat: IUIAutomationTogglePattern =
            unsafe { el.GetCurrentPatternAs(UIA_TogglePatternId) }.ok()?;
        let state = unsafe { pat.CurrentToggleState() }.ok()?;
        Some(state == ToggleState_On)
    }

    fn observe_impl(
        uia: &IUIAutomation,
        store: &mut HashMap<u64, CachedElement>,
        next_id: &mut u64,
    ) -> Result<Vec<SemanticNode>, DesktopError> {
        let fg = unsafe { GetForegroundWindow() };
        if fg.0.is_null() {
            return Err(DesktopError::Unavailable("no foreground window".into()));
        }
        let root = unsafe { uia.ElementFromHandle(fg) }
            .map_err(|e| DesktopError::Unavailable(format!("ElementFromHandle: {e}")))?;
        let walker = unsafe { uia.ControlViewWalker() }
            .map_err(|e| DesktopError::Backend(format!("ControlViewWalker: {e}")))?;
        let viewport = focus::outer_bounds(fg.0);

        store.clear();
        let mut nodes = Vec::new();
        let mut budget = Budget::default();
        let mut pid_starts: HashMap<u32, u64> = HashMap::new();

        // Explicit iterative DFS stack: (element, depth, under_password)
        let mut stack: Vec<(IUIAutomationElement, usize, bool)> = vec![(root, 0, false)];

        while let Some((el, depth, under_password)) = stack.pop() {
            if budget.spent() {
                break;
            }
            budget.seen += 1;

            let pw_state = classify_button_password(prop_bool(uia, &el, UIA_IsPasswordPropertyId));
            let is_password = pw_state == ButtonPasswordClearance::Protected;
            let focused = unsafe { el.CurrentHasKeyboardFocus() }
                .map(|b| b.as_bool())
                .unwrap_or(false);
            let offscreen = prop_bool(uia, &el, UIA_IsOffscreenPropertyId).unwrap_or(false);
            let bounds = prop_rect(&el);
            let keep = should_keep_node(depth, offscreen, is_password, focused, bounds, viewport);

            if keep {
                budget.kept += 1;
                let control_type = prop_i32(&el, UIA_ControlTypePropertyId).unwrap_or(0);
                let enabled = unsafe { el.CurrentIsEnabled() }
                    .map(|b| b.as_bool())
                    .unwrap_or(false);
                let pid = prop_i32(&el, UIA_ProcessIdPropertyId).unwrap_or(0) as u32;
                let start_time = *pid_starts
                    .entry(pid)
                    .or_insert_with(|| focus::process_start_time(pid).unwrap_or(0));

                let node_id = *next_id;
                *next_id = next_id.wrapping_add(1).max(1);

                let scrub = is_password || under_password;
                let (name, help_text, automation_id, patterns, value, toggle_state) = if scrub {
                    (String::new(), String::new(), String::new(), 0, None, None)
                } else {
                    let patterns = read_patterns(uia, &el, false);
                    let value = read_value_if_allowed(&el, control_type, false, false, patterns);
                    let toggle_state = read_toggle_state(&el, patterns);
                    (
                        prop_string(uia, &el, UIA_NamePropertyId),
                        prop_string(uia, &el, UIA_HelpTextPropertyId),
                        prop_string(uia, &el, UIA_AutomationIdPropertyId),
                        patterns,
                        value,
                        toggle_state,
                    )
                };

                let raw = RawNode {
                    node_id,
                    control_type,
                    name,
                    help_text,
                    automation_id,
                    bounds,
                    enabled,
                    is_password,
                    focused,
                    offscreen,
                    value,
                    toggle_state,
                    patterns,
                };
                let semantic = scrub_node(&raw, under_password);
                store.insert(
                    node_id,
                    CachedElement {
                        element: el.clone(),
                        is_password,
                        under_password,
                        role: semantic.role.clone(),
                        patterns: semantic.patterns,
                        pid,
                        start_time,
                    },
                );
                nodes.push(semantic);
            }

            if depth < MAX_DEPTH && !budget.spent() && !is_password && !under_password {
                let mut children = Vec::new();
                let mut child = unsafe { walker.GetFirstChildElement(&el) }.ok();
                while let Some(c) = child {
                    children.push(c.clone());
                    if children.len() >= MAX_NODES {
                        break;
                    }
                    child = unsafe { walker.GetNextSiblingElement(&c) }.ok();
                }
                for c in children.into_iter().rev() {
                    stack.push((c, depth + 1, under_password || is_password));
                }
            }
        }
        Ok(nodes)
    }

    fn verify_same_process(cached: &CachedElement) -> Result<(), DesktopError> {
        let cur_pid = prop_i32(&cached.element, UIA_ProcessIdPropertyId).unwrap_or(0) as u32;
        if cur_pid != cached.pid {
            return Err(DesktopError::FocusChanged("semantic node process changed".into()));
        }
        if cached.start_time != 0 && focus::process_start_time(cur_pid).unwrap_or(0) != cached.start_time
        {
            return Err(DesktopError::FocusChanged(
                "semantic node process restarted (PID reused)".into(),
            ));
        }
        Ok(())
    }

    fn read_element_text(el: &IUIAutomationElement, patterns: u8) -> Result<Option<String>, DesktopError> {
        if patterns & semantic_patterns::VALUE != 0
            && let Ok(pat) = unsafe { el.GetCurrentPatternAs::<IUIAutomationValuePattern>(UIA_ValuePatternId) }
            && let Ok(val) = unsafe { pat.CurrentValue() }
        {
            return Ok(Some(truncate_utf8_bytes(&val.to_string(), MAX_DOC_READBACK_BYTES)));
        }
        if let Ok(text_pat) = unsafe { el.GetCurrentPatternAs::<IUIAutomationTextPattern>(UIA_TextPatternId) }
            && let Ok(range) = unsafe { text_pat.DocumentRange() }
            && let Ok(val) = unsafe { range.GetText(MAX_DOC_READBACK_BYTES as i32) }
        {
            return Ok(Some(truncate_utf8_bytes(&val.to_string(), MAX_DOC_READBACK_BYTES)));
        }
        Ok(None)
    }

    fn act_impl(
        uia: &IUIAutomation,
        store: &HashMap<u64, CachedElement>,
        node_id: u64,
        op: &SemanticOp,
        keep_mouse_free: bool,
    ) -> Result<Option<String>, DesktopError> {
        let cached = store
            .get(&node_id)
            .ok_or_else(|| DesktopError::StaleObservation(node_id))?;
        verify_same_process(cached)?;

        // Re-verify password state right before acting in case an element switched type.
        let live_pw = classify_button_password(prop_bool(uia, &cached.element, UIA_IsPasswordPropertyId))
            == ButtonPasswordClearance::Protected;
        let is_password = cached.is_password || cached.under_password || live_pw;
        let act = plan_act(&cached.role, is_password, cached.patterns, op, keep_mouse_free)?;

        match act {
            UiaAct::Invoke => {
                let pat: IUIAutomationInvokePattern =
                    unsafe { cached.element.GetCurrentPatternAs(UIA_InvokePatternId) }
                        .map_err(|e| DesktopError::Backend(format!("InvokePattern: {e}")))?;
                unsafe { pat.Invoke() }
                    .map_err(|e| DesktopError::Backend(format!("Invoke: {e}")))?;
                Ok(None)
            }
            UiaAct::Toggle => {
                let pat: IUIAutomationTogglePattern =
                    unsafe { cached.element.GetCurrentPatternAs(UIA_TogglePatternId) }
                        .map_err(|e| DesktopError::Backend(format!("TogglePattern: {e}")))?;
                unsafe { pat.Toggle() }
                    .map_err(|e| DesktopError::Backend(format!("Toggle: {e}")))?;
                let state = unsafe { pat.CurrentToggleState() }
                    .map_err(|e| DesktopError::Backend(format!("CurrentToggleState: {e}")))?;
                Ok(Some(if state == ToggleState_On { "true" } else { "false" }.into()))
            }
            UiaAct::Select => {
                let pat: IUIAutomationSelectionItemPattern =
                    unsafe { cached.element.GetCurrentPatternAs(UIA_SelectionItemPatternId) }
                        .map_err(|e| DesktopError::Backend(format!("SelectionItemPattern: {e}")))?;
                unsafe { pat.Select() }
                    .map_err(|e| DesktopError::Backend(format!("Select: {e}")))?;
                Ok(None)
            }
            UiaAct::Expand => {
                let pat: IUIAutomationExpandCollapsePattern =
                    unsafe { cached.element.GetCurrentPatternAs(UIA_ExpandCollapsePatternId) }
                        .map_err(|e| DesktopError::Backend(format!("ExpandCollapsePattern: {e}")))?;
                unsafe { pat.Expand() }
                    .map_err(|e| DesktopError::Backend(format!("Expand: {e}")))?;
                Ok(None)
            }
            UiaAct::DefaultAction => {
                let pat: IUIAutomationLegacyIAccessiblePattern =
                    unsafe { cached.element.GetCurrentPatternAs(UIA_LegacyIAccessiblePatternId) }
                        .map_err(|e| DesktopError::Backend(format!("LegacyIAccessiblePattern: {e}")))?;
                unsafe { pat.DoDefaultAction() }
                    .map_err(|e| DesktopError::Backend(format!("DoDefaultAction: {e}")))?;
                Ok(None)
            }
            UiaAct::Focus => {
                unsafe { cached.element.SetFocus() }
                    .map_err(|e| DesktopError::Backend(format!("SetFocus: {e}")))?;
                Ok(None)
            }
            UiaAct::SetValue(text) => {
                let pat: IUIAutomationValuePattern =
                    unsafe { cached.element.GetCurrentPatternAs(UIA_ValuePatternId) }
                        .map_err(|e| DesktopError::Backend(format!("ValuePattern: {e}")))?;
                let bstr = BSTR::from(text);
                unsafe { pat.SetValue(&bstr) }
                    .map_err(|e| DesktopError::Backend(format!("SetValue: {e}")))?;
                Ok(None)
            }
            UiaAct::ReadText => read_element_text(&cached.element, cached.patterns),
            UiaAct::ReadToggle => {
                let pat: IUIAutomationTogglePattern =
                    unsafe { cached.element.GetCurrentPatternAs(UIA_TogglePatternId) }
                        .map_err(|e| DesktopError::Backend(format!("TogglePattern: {e}")))?;
                let state = unsafe { pat.CurrentToggleState() }
                    .map_err(|e| DesktopError::Backend(format!("CurrentToggleState: {e}")))?;
                Ok(Some(if state == ToggleState_On { "true" } else { "false" }.into()))
            }
        }
    }

    fn is_focused_password_impl(uia: &IUIAutomation) -> bool {
        let Ok(focused) = (unsafe { uia.GetFocusedElement() }) else {
            return false;
        };
        classify_button_password(prop_bool(uia, &focused, UIA_IsPasswordPropertyId))
            == ButtonPasswordClearance::Protected
    }

    pub(super) fn observe_foreground_semantics() -> Result<Vec<SemanticNode>, DesktopError> {
        let w = worker()?;
        let (reply, rx) = mpsc::sync_channel(1);
        w.tx.try_send(Request::Observe { reply })
            .map_err(|_| DesktopError::Unavailable("UIA worker busy".into()))?;
        rx.recv_timeout(WORKER_TIMEOUT)
            .map_err(|_| DesktopError::Unavailable("UIA observe timed out".into()))?
    }

    pub(super) fn act_semantic(
        node_id: u64,
        op: SemanticOp,
        keep_mouse_free: bool,
    ) -> Result<Option<String>, DesktopError> {
        let w = worker()?;
        let (reply, rx) = mpsc::sync_channel(1);
        w.tx.try_send(Request::Act {
            node_id,
            op,
            keep_mouse_free,
            reply,
        })
        .map_err(|_| DesktopError::Unavailable("UIA worker busy".into()))?;
        rx.recv_timeout(WORKER_TIMEOUT)
            .map_err(|_| DesktopError::Unavailable("UIA act timed out".into()))?
    }

    pub(super) fn is_focused_element_password() -> bool {
        let Ok(w) = worker() else {
            return false;
        };
        let (reply, rx) = mpsc::sync_channel(1);
        if w.tx.try_send(Request::IsFocusedPassword { reply }).is_err() {
            return false;
        }
        rx.recv_timeout(PASSWORD_PROBE_TIMEOUT).unwrap_or(false)
    }
}

#[cfg(windows)]
pub(crate) fn observe_foreground_semantics() -> Result<Vec<SemanticNode>, DesktopError> {
    native::observe_foreground_semantics()
}

#[cfg(windows)]
pub(crate) fn act_semantic(
    node_id: u64,
    op: SemanticOp,
    keep_mouse_free: bool,
) -> Result<Option<String>, DesktopError> {
    native::act_semantic(node_id, op, keep_mouse_free)
}

#[cfg(windows)]
pub(crate) fn is_focused_element_password() -> bool {
    native::is_focused_element_password()
}

#[cfg(test)]
mod tests {
    use super::*;
    use semantic_patterns as pat;

    #[test]
    fn button_traversal_treats_unsupported_password_and_invoke_properties_as_non_fatal() {
        assert_eq!(
            classify_button_password(Ok(false)),
            ButtonPasswordClearance::Clear
        );
        assert_eq!(
            classify_button_password(Err(EntryReason::Unsupported)),
            ButtonPasswordClearance::Clear
        );
        assert_eq!(
            classify_button_password(Ok(true)),
            ButtonPasswordClearance::Protected
        );
        assert_eq!(classify_button_invokable(Ok(true)), Some(true));
        assert_eq!(classify_button_invokable(Ok(false)), Some(false));
        assert_eq!(
            classify_button_invokable(Err(EntryReason::Unsupported)),
            Some(false)
        );
        for reason in [
            EntryReason::AccessDenied,
            EntryReason::NoValue,
            EntryReason::QueryFailed,
            EntryReason::Timeout,
            EntryReason::FocusChanged,
            EntryReason::Excluded,
        ] {
            assert_eq!(
                classify_button_password(Err(reason)),
                ButtonPasswordClearance::Incomplete,
                "{reason:?}"
            );
            assert_eq!(classify_button_invokable(Err(reason)), None, "{reason:?}");
        }
    }

    #[test]
    fn password_scrubbing_strips_all_secret_fields_and_values() {
        let raw = RawNode {
            node_id: 7,
            control_type: control::EDIT,
            name: "Account password".into(),
            help_text: "Secret".into(),
            automation_id: "pw-box".into(),
            bounds: Some(Rect {
                x: 10,
                y: 20,
                width: 200,
                height: 30,
            }),
            enabled: true,
            is_password: true,
            focused: true,
            offscreen: false,
            value: Some("hunter2".into()),
            toggle_state: Some(true),
            patterns: pat::VALUE | pat::DEFAULT_ACTION,
        };
        let scrubbed = scrub_node(&raw, false);
        assert_eq!(scrubbed.role, "password");
        assert!(scrubbed.secure);
        assert_eq!(scrubbed.title, None);
        assert_eq!(scrubbed.label, None);
        assert_eq!(scrubbed.id, None);
        assert_eq!(scrubbed.value, None);
        assert_eq!(scrubbed.toggle_state, None);
        assert_eq!(scrubbed.patterns, 0);

        // Descendant of a password field is also scrubbed even if not marked IsPassword itself.
        let child = RawNode {
            is_password: false,
            control_type: control::TEXT,
            name: "revealed".into(),
            ..raw
        };
        let scrubbed_child = scrub_node(&child, true);
        assert_eq!(scrubbed_child.role, "password");
        assert!(scrubbed_child.secure);
        assert_eq!(scrubbed_child.title, None);
    }

    #[test]
    fn offscreen_pruning_keeps_root_password_focused_and_centered_elements() {
        let viewport = Some(Rect {
            x: 0,
            y: 0,
            width: 1000,
            height: 800,
        });
        let inside = Some(Rect {
            x: 100,
            y: 100,
            width: 100,
            height: 40,
        });
        let outside = Some(Rect {
            x: 2000,
            y: 100,
            width: 100,
            height: 40,
        });
        assert!(should_keep_node(0, true, false, false, outside, viewport));
        assert!(should_keep_node(2, true, true, false, outside, viewport));
        assert!(should_keep_node(2, true, false, true, outside, viewport));
        assert!(should_keep_node(2, true, false, false, inside, viewport));
        assert!(!should_keep_node(2, true, false, false, outside, viewport));
        assert!(!should_keep_node(2, true, false, false, None, viewport));
    }

    #[test]
    fn plan_act_enforces_pattern_priority_password_block_and_background_focus_refusal() {
        assert_eq!(
            plan_act("button", false, pat::INVOKE | pat::TOGGLE, &SemanticOp::Press, false)
                .unwrap(),
            UiaAct::Invoke
        );
        assert_eq!(
            plan_act("checkbox", false, pat::TOGGLE | pat::SELECTION_ITEM, &SemanticOp::Press, true)
                .unwrap(),
            UiaAct::Toggle
        );
        assert_eq!(
            plan_act("row", false, pat::SELECTION_ITEM | pat::EXPAND_COLLAPSE, &SemanticOp::Press, true)
                .unwrap(),
            UiaAct::Select
        );
        assert_eq!(
            plan_act("group", false, pat::EXPAND_COLLAPSE, &SemanticOp::Press, true).unwrap(),
            UiaAct::Expand
        );
        assert_eq!(
            plan_act("button", false, pat::DEFAULT_ACTION, &SemanticOp::Press, false).unwrap(),
            UiaAct::Focus
        );
        assert_eq!(
            plan_act("button", false, pat::DEFAULT_ACTION, &SemanticOp::Press, true).unwrap(),
            UiaAct::DefaultAction
        );
        assert_eq!(
            plan_act("field", false, pat::VALUE, &SemanticOp::Insert("hi".into()), true).unwrap(),
            UiaAct::SetValue("hi".into())
        );

        // Background mode refuses focusing operations.
        assert!(matches!(
            plan_act("button", false, pat::INVOKE, &SemanticOp::Focus, true),
            Err(DesktopError::BackgroundFocusRefused(_))
        ));
        assert!(matches!(
            plan_act("field", false, pat::VALUE, &SemanticOp::Press, true),
            Err(DesktopError::BackgroundFocusRefused(_))
        ));
        assert!(matches!(
            plan_act("password", true, 0, &SemanticOp::Press, true),
            Err(DesktopError::BackgroundFocusRefused(_))
        ));

        // Password fields refuse Insert and ReadText even in foreground mode.
        assert!(matches!(
            plan_act("password", true, pat::VALUE, &SemanticOp::Insert("pw".into()), false),
            Err(DesktopError::ProtectedContent(_))
        ));
        assert!(matches!(
            plan_act("password", true, pat::VALUE, &SemanticOp::ReadText, false),
            Err(DesktopError::ProtectedContent(_))
        ));
        assert!(matches!(
            plan_act("password", true, pat::TOGGLE, &SemanticOp::ReadToggle, false),
            Err(DesktopError::ProtectedContent(_))
        ));
    }

    #[test]
    fn doc_readback_cap_respects_utf8_boundaries() {
        let mut big = "a".repeat(MAX_DOC_READBACK_BYTES - 1);
        big.push('🌊');
        let capped = truncate_utf8_bytes(&big, MAX_DOC_READBACK_BYTES);
        assert!(capped.len() <= MAX_DOC_READBACK_BYTES);
        assert_eq!(capped.len(), MAX_DOC_READBACK_BYTES - 1);
    }
}
