//! CoreAudio and WASAPI use the device's native format. Conversion keeps the
//! model interface mono, signed, and independent of the hardware clock.

use std::{
    collections::VecDeque,
    sync::{
        Mutex, OnceLock,
        atomic::{AtomicU64, AtomicUsize, Ordering},
    },
    time::{Duration, Instant as StdInstant},
};

use cpal::{
    Device, FromSample, Sample, SampleFormat, SizedSample, Stream, StreamConfig,
    traits::{DeviceTrait, HostTrait, StreamTrait},
};
use tokio::sync::watch;

use super::{rate::Converter, *};

const CAPTURE_REOPEN_BACKOFF_MS: [u64; 5] = [200, 400, 700, 1100, 1500];
const CAPTURE_STABLE_RESET: Duration = Duration::from_secs(10);

#[derive(Default)]
pub(super) struct CpalAudio {
    output: Mutex<Output>,
}

#[derive(Default)]
struct Output {
    generation: u64,
    player: Option<Player>,
}

#[derive(Clone, Debug)]
struct PlaybackError {
    invalidated: bool,
    message: String,
}

#[derive(Debug)]
enum CaptureEvent {
    Invalidated(String),
    Fatal(AudioError),
}

struct Player {
    stream: Stream,
    tx: mpsc::Sender<Pcm>,
    error: watch::Receiver<Option<PlaybackError>>,
    progress: Arc<Progress>,
}

#[derive(Default)]
struct Progress {
    packets: AtomicUsize,
    drain_ns: AtomicU64,
    wall_drain_ms: AtomicU64,
}

static AUDIO_CLOCK: OnceLock<StdInstant> = OnceLock::new();

fn audio_now_ms() -> u64 {
    AUDIO_CLOCK.get_or_init(StdInstant::now).elapsed().as_millis() as u64
}

fn unavailable(error: impl ToString) -> AudioError {
    AudioError::Unavailable(error.to_string())
}

// Both directions use the device's advertised sample format and layout.
macro_rules! build_stream {
    ($build:ident, $device:expr, $supported:expr, $($arg:expr),+) => {{
        let supported = $supported.map_err(unavailable)?;
        let config = supported.config();
        if config.channels == 0 || config.sample_rate == 0 {
            return Err(unavailable("invalid audio stream format"));
        }
        match supported.sample_format() {
            SampleFormat::F32 => $build::<f32>($device, config, $($arg),+),
            SampleFormat::F64 => $build::<f64>($device, config, $($arg),+),
            SampleFormat::I8 => $build::<i8>($device, config, $($arg),+),
            SampleFormat::I16 => $build::<i16>($device, config, $($arg),+),
            SampleFormat::I24 => $build::<cpal::I24>($device, config, $($arg),+),
            SampleFormat::I32 => $build::<i32>($device, config, $($arg),+),
            SampleFormat::I64 => $build::<i64>($device, config, $($arg),+),
            SampleFormat::U8 => $build::<u8>($device, config, $($arg),+),
            SampleFormat::U16 => $build::<u16>($device, config, $($arg),+),
            SampleFormat::U32 => $build::<u32>($device, config, $($arg),+),
            other => return Err(unavailable(other)),
        }.map_err(unavailable)?
    }};
}

type PlayerHandles = (
    mpsc::Sender<Pcm>,
    Arc<Progress>,
    watch::Receiver<Option<PlaybackError>>,
);

impl CpalAudio {
    async fn ensure_player(&self, generation: u64) -> Result<Option<PlayerHandles>, AudioError> {
        let dead = {
            let mut output = self.output.lock().unwrap_or_else(|e| e.into_inner());
            if generation != output.generation {
                return Ok(None);
            }
            if let Some(player) = output.player.as_ref()
                && player.error.borrow().is_none()
            {
                return Ok(Some((
                    player.tx.clone(),
                    player.progress.clone(),
                    player.error.clone(),
                )));
            }
            output.player.take()
        };
        if let Some(dead) = dead {
            let _ = tokio::task::spawn_blocking(move || drop(dead)).await;
        }
        let opened = tokio::task::spawn_blocking(Player::open)
            .await
            .map_err(unavailable)??;
        let (handles, to_drop) = {
            let mut output = self.output.lock().unwrap_or_else(|e| e.into_inner());
            if generation != output.generation {
                (None, Some(opened))
            } else if output
                .player
                .as_ref()
                .is_some_and(|existing| existing.error.borrow().is_none())
            {
                let existing = output.player.as_ref().unwrap();
                (
                    Some((
                        existing.tx.clone(),
                        existing.progress.clone(),
                        existing.error.clone(),
                    )),
                    Some(opened),
                )
            } else {
                let prev_dead = output.player.replace(opened);
                let player = output.player.as_ref().unwrap();
                (
                    Some((
                        player.tx.clone(),
                        player.progress.clone(),
                        player.error.clone(),
                    )),
                    prev_dead,
                )
            }
        };
        if let Some(discard) = to_drop {
            let _ = tokio::task::spawn_blocking(move || drop(discard)).await;
        }
        Ok(handles)
    }
}

impl AudioBackend for CpalAudio {
    fn capture_16k(&self) -> BoxStream<'static, Result<Pcm, AudioError>> {
        let (tx, rx) = mpsc::channel(QUEUE_DEPTH);
        tokio::spawn(async move {
            let mut reopen_attempt = 0usize;
            let mut recovering = false;
            loop {
                let (failed, mut errors) = mpsc::channel(1);
                let tx_clone = tx.clone();
                let open_result = tokio::task::spawn_blocking(move || microphone(tx_clone, failed))
                    .await
                    .map_err(unavailable)
                    .and_then(|res| res);
                let stream = match open_result {
                    Ok(stream) => {
                        if tx.is_closed() {
                            let _ = tokio::task::spawn_blocking(move || drop(stream)).await;
                            return;
                        }
                        stream
                    }
                    Err(error) => {
                        if recovering && reopen_attempt < CAPTURE_REOPEN_BACKOFF_MS.len() {
                            let delay =
                                Duration::from_millis(CAPTURE_REOPEN_BACKOFF_MS[reopen_attempt]);
                            reopen_attempt += 1;
                            tracing::warn!(
                                "Audio capture reopen failed ({error}); retrying in {}ms (attempt {}/{})",
                                delay.as_millis(),
                                reopen_attempt,
                                CAPTURE_REOPEN_BACKOFF_MS.len()
                            );
                            tokio::select! {
                                _ = tx.closed() => return,
                                _ = tokio::time::sleep(delay) => continue,
                            }
                        }
                        let _ = tx.send(Err(error)).await;
                        return;
                    }
                };

                let opened_at = StdInstant::now();
                let event = tokio::select! {
                    _ = tx.closed() => {
                        let _ = tokio::task::spawn_blocking(move || drop(stream)).await;
                        return;
                    }
                    event = errors.recv() => event,
                };
                let _ = tokio::task::spawn_blocking(move || drop(stream)).await;

                match event {
                    Some(CaptureEvent::Invalidated(message)) => {
                        if opened_at.elapsed() >= CAPTURE_STABLE_RESET {
                            reopen_attempt = 0;
                        }
                        if reopen_attempt >= CAPTURE_REOPEN_BACKOFF_MS.len() {
                            let _ = tx.send(Err(AudioError::Capture(message))).await;
                            return;
                        }
                        let delay =
                            Duration::from_millis(CAPTURE_REOPEN_BACKOFF_MS[reopen_attempt]);
                        reopen_attempt += 1;
                        recovering = true;
                        tracing::warn!(
                            "Audio capture stream invalidated ({message}); reopening in {}ms (attempt {}/{})",
                            delay.as_millis(),
                            reopen_attempt,
                            CAPTURE_REOPEN_BACKOFF_MS.len()
                        );
                        tokio::select! {
                            _ = tx.closed() => return,
                            _ = tokio::time::sleep(delay) => continue,
                        }
                    }
                    Some(CaptureEvent::Fatal(error)) => {
                        let _ = tx.send(Err(error)).await;
                        return;
                    }
                    None => return,
                }
            }
        });
        capture_stream(rx)
    }

    fn play_24k(&self, pcm: Pcm) -> BoxFuture<'_, Result<(), AudioError>> {
        let generation = self
            .output
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .generation;
        Box::pin(async move {
            if pcm.is_empty() {
                return Ok(());
            }
            let Some((mut tx, mut progress, mut error)) = self.ensure_player(generation).await?
            else {
                return Ok(());
            };
            enum Step {
                Failed(Option<PlaybackError>),
                ReserveClosed,
                Sent,
            }
            let mut retried_invalidated = false;
            let mut offset = 0usize;
            while offset < pcm.len() {
                let end = (offset + 480).min(pcm.len());
                let packet = &pcm[offset..end];
                let step = tokio::select! {
                    biased;
                    failure = error.wait_for(Option::is_some) => {
                        match failure {
                            Ok(guard) => Step::Failed(guard.clone()),
                            Err(_) => Step::Failed(None),
                        }
                    }
                    slot = tx.reserve() => {
                        match slot {
                            Ok(slot) => {
                                let chunk_ms = ((packet.len() as u64) * 1000).div_ceil(24_000);
                                let now = audio_now_ms();
                                let prev = progress.wall_drain_ms.load(Ordering::Acquire);
                                let base = prev.max(now);
                                progress.wall_drain_ms.store(base + chunk_ms, Ordering::Release);
                                progress.packets.fetch_add(1, Ordering::Release);
                                slot.send(packet.to_vec());
                                offset = end;
                                Step::Sent
                            }
                            Err(_) => Step::ReserveClosed,
                        }
                    }
                };
                match step {
                    Step::Sent => {}
                    Step::Failed(None) => return Ok(()),
                    Step::Failed(Some(err)) => {
                        if err.invalidated && !retried_invalidated {
                            retried_invalidated = true;
                            tracing::warn!(
                                "Audio playback stream invalidated ({}); reopening on default device",
                                err.message
                            );
                            let Some(next) = self.ensure_player(generation).await? else {
                                return Ok(());
                            };
                            (tx, progress, error) = next;
                            continue;
                        }
                        let dead = {
                            let mut output = self.output.lock().unwrap_or_else(|e| e.into_inner());
                            if output
                                .player
                                .as_ref()
                                .is_some_and(|p| p.error.borrow().is_some())
                            {
                                output.player.take()
                            } else {
                                None
                            }
                        };
                        if let Some(dead) = dead {
                            let _ = tokio::task::spawn_blocking(move || drop(dead)).await;
                        }
                        return Err(AudioError::Playback(err.message));
                    }
                    Step::ReserveClosed => {
                        let stale = self
                            .output
                            .lock()
                            .unwrap_or_else(|e| e.into_inner())
                            .generation
                            != generation;
                        if stale {
                            return Ok(());
                        }
                        if !retried_invalidated {
                            retried_invalidated = true;
                            let Some(next) = self.ensure_player(generation).await? else {
                                return Ok(());
                            };
                            (tx, progress, error) = next;
                            continue;
                        }
                        return Ok(());
                    }
                }
            }
            Ok(())
        })
    }

    fn flush_playback(&self) -> BoxFuture<'_, Result<(), AudioError>> {
        Box::pin(async {
            let dead = {
                let mut output = self.output.lock().unwrap_or_else(|e| e.into_inner());
                output.generation += 1;
                // Destroy the stream, including callback-local samples, device
                // buffers and the receiver awaited by any blocked producers.
                output.player.take()
            };
            if let Some(dead) = dead {
                let _ = tokio::task::spawn_blocking(move || drop(dead)).await;
            }
            Ok(())
        })
    }

    fn is_playing(&self) -> bool {
        self.output
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .player
            .as_ref()
            .is_some_and(|player| {
                player.error.borrow().is_none()
                    && (player.progress.packets.load(Ordering::Acquire) != 0
                        || audio_now_ms()
                            < player
                                .progress
                                .wall_drain_ms
                                .load(Ordering::Acquire)
                                .saturating_add(350)
                        || player.stream.now().as_nanos()
                            < u128::from(player.progress.drain_ns.load(Ordering::Acquire)))
            })
    }
}

fn microphone(
    tx: mpsc::Sender<Result<Pcm, AudioError>>,
    failed: mpsc::Sender<CaptureEvent>,
) -> Result<Stream, AudioError> {
    let device = cpal::default_host()
        .default_input_device()
        .ok_or_else(|| unavailable(std::io::ErrorKind::NotFound))?;
    let stream = build_stream!(input, &device, device.default_input_config(), tx, failed);
    stream.play().map_err(unavailable)?;
    Ok(stream)
}

fn input<T: SizedSample>(
    device: &Device,
    config: StreamConfig,
    tx: mpsc::Sender<Result<Pcm, AudioError>>,
    failed: mpsc::Sender<CaptureEvent>,
) -> Result<Stream, cpal::Error>
where
    f32: FromSample<T>,
{
    let mut resample = Converter::new(config.sample_rate, 16_000);
    let mut packet = Vec::with_capacity(CAPTURE_SAMPLES);
    let channels = usize::from(config.channels);
    device.build_input_stream(
        config,
        move |data: &[T], _| {
            for frame in data.chunks_exact(channels) {
                let mono =
                    frame.iter().map(|&s| f32::from_sample(s)).sum::<f32>() / channels as f32;
                resample.push(mono, |sample| {
                    packet.push(i16::from_sample(sample));
                    if packet.len() == CAPTURE_SAMPLES {
                        // Never block the hardware callback on a slow consumer.
                        let complete =
                            std::mem::replace(&mut packet, Vec::with_capacity(CAPTURE_SAMPLES));
                        let _ = tx.try_send(Ok(complete));
                    }
                });
            }
        },
        move |error| report_capture_error(error, &failed),
        None,
    )
}

fn report_capture_error(error: cpal::Error, failed: &mpsc::Sender<CaptureEvent>) {
    match error.kind() {
        cpal::ErrorKind::Xrun => {
            tracing::debug!("Ignoring transient audio capture xrun: {error}");
        }
        cpal::ErrorKind::DeviceChanged => {
            tracing::info!("Audio capture route changed cleanly: {error}");
        }
        cpal::ErrorKind::StreamInvalidated => {
            let _ = failed.try_send(CaptureEvent::Invalidated(error.to_string()));
        }
        _ => {
            let _ = failed.try_send(CaptureEvent::Fatal(AudioError::Capture(error.to_string())));
        }
    }
}

fn report_playback_error(error: cpal::Error, failed: &watch::Sender<Option<PlaybackError>>) {
    match error.kind() {
        cpal::ErrorKind::Xrun => {
            tracing::debug!("Ignoring transient audio playback xrun: {error}");
        }
        cpal::ErrorKind::DeviceChanged => {
            tracing::info!("Audio playback route changed cleanly: {error}");
        }
        kind => {
            let invalidated = matches!(kind, cpal::ErrorKind::StreamInvalidated);
            let _ = failed.send(Some(PlaybackError {
                invalidated,
                message: error.to_string(),
            }));
        }
    }
}

impl Player {
    fn open() -> Result<Self, AudioError> {
        let device = cpal::default_host()
            .default_output_device()
            .ok_or_else(|| unavailable(std::io::ErrorKind::NotFound))?;
        let (tx, rx) = mpsc::channel(QUEUE_DEPTH);
        let (failed, error) = watch::channel(None);
        let progress = Arc::new(Progress::default());
        let stream = build_stream!(
            output,
            &device,
            device.default_output_config(),
            rx,
            failed,
            progress.clone()
        );
        stream.play().map_err(unavailable)?;
        Ok(Self {
            stream,
            tx,
            error,
            progress,
        })
    }
}

fn output<T: SizedSample + FromSample<f32>>(
    device: &Device,
    config: StreamConfig,
    mut rx: mpsc::Receiver<Pcm>,
    failed: watch::Sender<Option<PlaybackError>>,
    progress: Arc<Progress>,
) -> Result<Stream, cpal::Error> {
    let mut resample = Converter::new(24_000, config.sample_rate);
    let mut samples = VecDeque::with_capacity(config.sample_rate.div_ceil(50) as usize);
    device.build_output_stream(
        config,
        move |data: &mut [T], info| {
            let mut played = 0;
            let mut completed = 0;
            // CPAL pre-fills the remainder with silence on underrun.
            'frames: for frame in data.chunks_exact_mut(usize::from(config.channels)) {
                while samples.is_empty() {
                    let Ok(packet) = rx.try_recv() else {
                        break 'frames;
                    };
                    for sample in packet {
                        resample.push(f32::from_sample(sample), |s| samples.push_back(s));
                    }
                    if samples.is_empty() {
                        completed += 1;
                    }
                }
                frame.fill(T::from_sample(samples.pop_front().unwrap()));
                played += 1;
                if samples.is_empty() {
                    completed += 1;
                }
            }
            if played > 0 {
                let duration =
                    Duration::from_secs_f64(f64::from(played) / f64::from(config.sample_rate));
                let end = info.timestamp().playback + duration;
                progress
                    .drain_ns
                    .store(end.as_nanos() as u64, Ordering::Release);
            }
            if completed > 0 {
                progress.packets.fetch_sub(completed, Ordering::Release);
            }
        },
        move |error| report_playback_error(error, &failed),
        None,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn capture_ignores_xruns_classifies_invalidation_and_reports_device_loss() {
        let (failed, mut errors) = mpsc::channel(2);

        report_capture_error(cpal::ErrorKind::Xrun.into(), &failed);
        assert_eq!(
            errors.try_recv().unwrap_err(),
            mpsc::error::TryRecvError::Empty
        );

        let inv = cpal::Error::new(cpal::ErrorKind::StreamInvalidated);
        let inv_msg = inv.to_string();
        report_capture_error(inv, &failed);
        assert!(matches!(
            errors.try_recv(),
            Ok(CaptureEvent::Invalidated(msg)) if msg == inv_msg
        ));

        let error = cpal::Error::new(cpal::ErrorKind::DeviceNotAvailable);
        let message = error.to_string();
        report_capture_error(error, &failed);
        assert!(matches!(
            errors.try_recv(),
            Ok(CaptureEvent::Fatal(AudioError::Capture(error))) if error == message
        ));
    }

    #[test]
    fn playback_ignores_xruns_and_classifies_invalidation() {
        let (tx, rx) = watch::channel(None);

        report_playback_error(cpal::ErrorKind::Xrun.into(), &tx);
        assert!(rx.borrow().is_none());

        report_playback_error(cpal::ErrorKind::StreamInvalidated.into(), &tx);
        assert!(rx.borrow().as_ref().is_some_and(|e| e.invalidated));

        report_playback_error(cpal::ErrorKind::DeviceNotAvailable.into(), &tx);
        assert!(rx.borrow().as_ref().is_some_and(|e| !e.invalidated));
    }
}
