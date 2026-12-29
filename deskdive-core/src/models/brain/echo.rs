//! Playback is queued faster than real time. Keep only a time range and
//! mean-square level per chunk, never a recording of the output.
use std::{collections::VecDeque, time::Duration};
use tokio::time::Instant;

const ECHO_TAIL: Duration = Duration::from_millis(150);
const BARGE_ECHO_TAIL: Duration = Duration::from_millis(420);
const BARGE_CALIBRATION_MS: u64 = 450;
const BARGE_REARM_COOLDOWN: Duration = Duration::from_millis(900);
const VOICE_HOLD: Duration = Duration::from_millis(400);
const SILENCE_POWER: f64 = 64.0 * 64.0;
const MAX_CHUNKS: usize = 1024;

#[derive(Clone, Debug)]
pub(super) struct BargeInTrigger {
    pub pre_roll: Vec<Vec<i16>>,
    pub mic_rms: f64,
    pub speaker_rms: f64,
    pub echo_gain: f64,
    pub echo_peak_rms: f64,
    pub threshold: f64,
    pub open_speakers: bool,
}

#[derive(Default)]
pub(super) struct EchoGate {
    playback: VecDeque<Chunk>,
    barge_playback: VecDeque<Chunk>,
    tail_end: Option<Instant>,
    first_audible_at: Option<Instant>,
    voice_until: Option<Instant>,
    barge_cooldown_until: Option<Instant>,
    open_speakers_hint: bool,
    echo_rms_ema: f64,
    echo_peak_rms: f64,
    echo_gain: f64,
    barge_streak: usize,
    barge_pre_roll: VecDeque<Vec<i16>>,
}

struct Chunk {
    start: Instant,
    end: Instant,
    power: f64,
}

fn power(pcm: &[i16]) -> f64 {
    pcm.iter().map(|&s| f64::from(s).powi(2)).sum::<f64>() / pcm.len().max(1) as f64
}

impl EchoGate {
    pub fn set_open_speakers_hint(&mut self, open_speakers: bool) {
        self.open_speakers_hint = open_speakers;
    }

    pub fn speaker(&mut self, pcm: &[i16]) {
        let now = Instant::now();
        self.expire(now);
        let duration = Duration::from_secs_f64(pcm.len() as f64 / 24_000.0);
        let start = self.tail_end.map_or(now, |end| end.max(now));
        let end = start + duration;
        self.tail_end = Some(end);
        let chunk_power = power(pcm);
        if chunk_power < SILENCE_POWER {
            return;
        }
        if self.first_audible_at.is_none() {
            self.first_audible_at = Some(start);
        }
        let chunk = Chunk {
            start,
            end,
            power: chunk_power,
        };
        if self.playback.len() >= MAX_CHUNKS
            && let Some(last) = self.playback.back_mut()
        {
            last.end = end;
            last.power = last.power.max(chunk_power);
        } else {
            self.playback.push_back(Chunk {
                start: chunk.start,
                end: chunk.end,
                power: chunk.power,
            });
        }
        if self.barge_playback.len() >= MAX_CHUNKS
            && let Some(last) = self.barge_playback.back_mut()
        {
            last.end = end;
            last.power = last.power.max(chunk_power);
        } else {
            self.barge_playback.push_back(chunk);
        }
    }

    fn expire(&mut self, now: Instant) {
        while self
            .playback
            .front()
            .is_some_and(|c| now >= c.end + ECHO_TAIL)
        {
            self.playback.pop_front();
        }
        while self
            .barge_playback
            .front()
            .is_some_and(|c| now >= c.end + BARGE_ECHO_TAIL)
        {
            self.barge_playback.pop_front();
        }
        if self.barge_playback.is_empty() && self.first_audible_at.take().is_some() {
            self.barge_streak = 0;
            // Reset per-utterance echo peak/EMA once playback fully stops, while persisting
            // the smoothed `echo_gain` estimate across turns so subsequent replies immediately
            // know whether open speakers or headphones are active.
            self.echo_peak_rms = 0.0;
            self.echo_rms_ema = 0.0;
        }
    }

    fn speaker_power(&mut self, now: Instant) -> f64 {
        self.expire(now);
        self.playback
            .iter()
            .take_while(|chunk| chunk.start <= now)
            .map(|c| c.power)
            .fold(0.0, f64::max)
    }

    /// Peak speaker RMS across the full Windows WASAPI + room reverb latency window.
    fn recent_speaker_rms(&mut self, now: Instant) -> f64 {
        self.expire(now);
        let lookahead = now + Duration::from_millis(60);
        let active = self
            .barge_playback
            .iter()
            .take_while(|chunk| chunk.start <= lookahead)
            .map(|c| c.power)
            .fold(0.0, f64::max);
        if active >= SILENCE_POWER {
            return active.sqrt();
        }
        // Bridge brief inter-sentence silence gaps while `barge_playback` still has
        // upcoming queued chunks after playback has started.
        if self.first_audible_at.is_some_and(|started| now >= started)
            && let Some(next) = self.barge_playback.front()
        {
            return next.power.sqrt();
        }
        active.sqrt()
    }

    pub fn microphone(&mut self, pcm: &[i16]) -> bool {
        let now = Instant::now();
        let speaker = self.speaker_power(now);
        if speaker < SILENCE_POWER {
            return true;
        }
        // Require a distinct near-end signal (1.5x speaker RMS) during playback.
        // The server must still signal speech before we emit a barge-in.
        if power(pcm) > speaker * 2.25 {
            self.voice_until = Some(now + VOICE_HOLD);
            return true;
        }
        false
    }

    pub fn is_playing(&mut self) -> bool {
        let now = Instant::now();
        self.recent_speaker_rms(now) >= SILENCE_POWER.sqrt()
    }

    /// Self-calibrating speaker-coupled double-talk barge-in detector:
    /// - Measures real acoustic coupling (`echo_gain = mic_rms / speaker_rms`) across the first
    ///   450 ms of playback (covering Windows WASAPI buffer latency + room reverb).
    /// - On headsets/AirPods (`echo_gain < 0.10`): stays ultra-responsive (~100 ms, low floor).
    /// - On built-in laptop/desktop speakers (`echo_gain >= 0.10`): tracks speaker amplitude
    ///   dynamically so Gemini's own loud syllables NEVER self-interrupt, while deliberate
    ///   near-field user speech ("Stopp!", "Warte!") cleanly breaks through (~160 ms).
    pub fn detect_barge_in(
        &mut self,
        pcm: &[i16],
        noise_floor_rms: f64,
    ) -> Option<BargeInTrigger> {
        let now = Instant::now();
        let speaker_rms = self.recent_speaker_rms(now);
        let playing = speaker_rms >= SILENCE_POWER.sqrt();
        let floor = noise_floor_rms.clamp(60.0, 450.0);

        if self.barge_pre_roll.len() >= 10 {
            self.barge_pre_roll.pop_front();
        }
        self.barge_pre_roll.push_back(pcm.to_vec());

        // Prevent rapid self-trigger feedback loops after a barge-in.
        if self
            .barge_cooldown_until
            .is_some_and(|until| now < until)
        {
            self.barge_streak = 0;
            return None;
        }

        // While waiting for Gemini to start speaking (no speaker audio yet), require clear
        // sustained human speech rather than ambient noise so pending replies are never aborted.
        if !playing {
            let idle_thresh = (floor * 4.5).max(850.0);
            for sub in pcm.chunks(320) {
                let rms = power(sub).sqrt();
                if rms >= idle_thresh {
                    self.barge_streak += 1;
                    if self.barge_streak >= 8 {
                        self.barge_streak = 0;
                        self.barge_cooldown_until = Some(now + BARGE_REARM_COOLDOWN);
                        return Some(BargeInTrigger {
                            pre_roll: self.barge_pre_roll.drain(..).collect(),
                            mic_rms: rms,
                            speaker_rms: 0.0,
                            echo_gain: self.echo_gain,
                            echo_peak_rms: self.echo_peak_rms,
                            threshold: idle_thresh,
                            open_speakers: self.open_speakers_hint || self.echo_gain >= 0.10,
                        });
                    }
                } else {
                    self.barge_streak = 0;
                }
            }
            return None;
        }

        // Calibration warmup: during the first 450 ms of audible playback, NEVER self-interrupt;
        // measure the room's true speaker-to-mic acoustic coupling (`echo_gain` + `echo_peak_rms`)
        // using capped EMA so early user speech cannot latch `echo_gain = 2.0`.
        let in_warmup = self.first_audible_at.is_none_or(|started| {
            now.saturating_duration_since(started) < Duration::from_millis(BARGE_CALIBRATION_MS)
        });

        for sub in pcm.chunks(320) {
            let rms = power(sub).sqrt();

            // Always track bounded acoustic coupling during warmup, and also whenever
            // the mic signal is below the current double-talk threshold.
            let sample_gain = (rms / speaker_rms.max(250.0)).clamp(0.0, 0.85);
            if in_warmup {
                self.barge_streak = 0;
                let warmup_gain = sample_gain.min(0.75);
                if self.echo_gain == 0.0 {
                    self.echo_gain = warmup_gain.min(0.55);
                } else {
                    self.echo_gain = (0.78 * self.echo_gain + 0.22 * warmup_gain).min(0.75);
                }
                let capped_rms = rms.min(speaker_rms * 0.75);
                if self.echo_peak_rms == 0.0 {
                    self.echo_peak_rms = capped_rms;
                } else {
                    self.echo_peak_rms = 0.75 * self.echo_peak_rms + 0.25 * capped_rms;
                }
                if self.echo_rms_ema == 0.0 {
                    self.echo_rms_ema = capped_rms.clamp(60.0, 4000.0);
                } else {
                    self.echo_rms_ema =
                        (0.82 * self.echo_rms_ema + 0.18 * capped_rms).clamp(60.0, 4000.0);
                }
                continue;
            }

            let open_speakers =
                self.open_speakers_hint || self.echo_gain >= 0.10 || self.echo_peak_rms >= 320.0;
            let (thresh, required_windows) = if open_speakers {
                // Built-in laptop or desktop speakers: scale threshold dynamically with speaker
                // loudness + observed acoustic peak so Gemini's own voice never self-interrupts,
                // while normal desk-volume user speech ("Stopp!", "Warte!") breaks through in ~140 ms.
                let min_gain = if self.open_speakers_hint { 0.28 } else { 0.22 };
                let coupled_echo =
                    (speaker_rms * self.echo_gain.max(min_gain)).max(self.echo_peak_rms);
                let t = (coupled_echo * 1.55)
                    .max(self.echo_rms_ema * 2.05)
                    .max(floor * 4.5)
                    .max(850.0);
                (t, 8usize) // 160 ms sustained near-field speech
            } else {
                // Headphones / AirPods / closed headset: near-zero echo -> snappy ~100 ms barge-in!
                let t = (floor * 3.4)
                    .max(self.echo_peak_rms * 2.3)
                    .max(self.echo_rms_ema * 2.4)
                    .max(480.0);
                (t, 5usize) // 100 ms sustained speech
            };

            if rms >= thresh {
                self.barge_streak += 1;
                if self.barge_streak >= required_windows {
                    let trigger = BargeInTrigger {
                        pre_roll: self.barge_pre_roll.drain(..).collect(),
                        mic_rms: rms,
                        speaker_rms,
                        echo_gain: self.echo_gain,
                        echo_peak_rms: self.echo_peak_rms,
                        threshold: thresh,
                        open_speakers,
                    };
                    self.interrupted();
                    self.voice_until = Some(now + VOICE_HOLD);
                    self.barge_cooldown_until = Some(now + BARGE_REARM_COOLDOWN);
                    return Some(trigger);
                }
            } else {
                // Gentle decay tolerates brief 20ms consonant dips inside interrupting words ("Stopp!", "Warte!").
                self.barge_streak = self.barge_streak.saturating_sub(1);
                // Keep adapting acoustic coupling smoothly throughout the utterance
                // (fast attack for louder speaker syllables, very slow decay).
                if sample_gain > self.echo_gain {
                    self.echo_gain = 0.70 * self.echo_gain + 0.30 * sample_gain;
                } else {
                    self.echo_gain = (self.echo_gain * 0.998).max(0.0);
                }
                if rms > self.echo_peak_rms {
                    self.echo_peak_rms = 0.70 * self.echo_peak_rms + 0.30 * rms;
                } else {
                    self.echo_peak_rms *= 0.997;
                }
                if self.echo_rms_ema == 0.0 {
                    self.echo_rms_ema = rms.clamp(60.0, 4000.0);
                } else {
                    self.echo_rms_ema = (0.90 * self.echo_rms_ema + 0.10 * rms).clamp(60.0, 4000.0);
                }
            }
        }
        None
    }

    pub fn echo_rms_ema(&self) -> f64 {
        self.echo_rms_ema
    }

    pub fn allows_activity(&mut self) -> bool {
        let now = Instant::now();
        self.speaker_power(now) < SILENCE_POWER || self.voice_until.is_some_and(|end| now < end)
    }

    pub fn interrupted(&mut self) {
        self.playback.clear();
        self.barge_playback.clear();
        self.tail_end = None;
        self.first_audible_at = None;
        self.voice_until = None;
        self.barge_streak = 0;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test(start_paused = true)]
    async fn queued_playback_and_tail_expire_independently_of_input_rate() {
        let mut gate = EchoGate::default();
        gate.speaker(&[0; 2400]);
        gate.speaker(&[1024; 4800]);
        assert!(gate.microphone(&[512; 320]));
        tokio::time::advance(Duration::from_millis(110)).await;
        assert!(!gate.microphone(&[512; 320]));
        tokio::time::advance(Duration::from_millis(330)).await;
        assert!(!gate.allows_activity());
        tokio::time::advance(Duration::from_millis(11)).await;
        assert!(gate.microphone(&[512; 320]));
        assert!(gate.allows_activity());
    }

    #[tokio::test(start_paused = true)]
    async fn speaker_playback_queue_stays_bounded() {
        let mut gate = EchoGate::default();
        for _ in 0..(MAX_CHUNKS + 40) {
            gate.speaker(&[1024; 480]);
        }
        assert!(gate.playback.len() <= MAX_CHUNKS);
        assert!(!gate.allows_activity());
        assert!(!gate.microphone(&[512; 320]));
    }

    #[tokio::test(start_paused = true)]
    async fn silent_tail_after_many_audible_chunks_does_not_extend_echo_suppression() {
        let mut gate = EchoGate::default();
        for _ in 0..128 {
            gate.speaker(&[1024; 480]);
        }
        for _ in 0..256 {
            gate.speaker(&[0; 480]);
        }
        assert_eq!(gate.playback.len(), 128);
        tokio::time::advance(Duration::from_millis(2_700)).await;
        assert!(!gate.allows_activity());
        tokio::time::advance(Duration::from_millis(20)).await;
        assert!(gate.allows_activity());
        assert!(gate.microphone(&[512; 320]));
    }

    #[tokio::test(start_paused = true)]
    async fn audible_chunks_after_long_silent_prefix_keep_exact_timing() {
        let mut gate = EchoGate::default();
        for _ in 0..128 {
            gate.speaker(&[0; 480]);
        }
        for _ in 0..40 {
            gate.speaker(&[1024; 480]);
        }
        tokio::time::advance(Duration::from_millis(20)).await;
        assert!(gate.allows_activity());
        tokio::time::advance(Duration::from_millis(2_550)).await;
        assert!(!gate.allows_activity());
        assert!(!gate.microphone(&[512; 320]));
    }

    #[tokio::test(start_paused = true)]
    async fn headset_barge_in_breaks_quickly_with_near_zero_echo() {
        let mut gate = EchoGate::default();
        gate.speaker(&[4000; 48_000]); // 2s of Gemini speech
        // During 650ms warmup on headphones, mic hears only room floor (~70 RMS)
        for _ in 0..35 {
            assert!(gate.detect_barge_in(&[70; 320], 60.0).is_none());
            tokio::time::advance(Duration::from_millis(20)).await;
        }
        // After warmup, sustained 100ms speech (700 RMS) breaks through cleanly in headset mode!
        let trigger = gate.detect_barge_in(&[700; 1600], 60.0).expect("headset barge-in");
        assert!(!trigger.open_speakers);
        assert!(!trigger.pre_roll.is_empty());
        assert!(!gate.is_playing());
    }

    #[tokio::test(start_paused = true)]
    async fn built_in_laptop_speakers_never_self_interrupt_even_on_loud_syllables() {
        let mut gate = EchoGate::default();
        gate.speaker(&[4000; 72_000]); // 3s of loud Gemini speech
        // Simulate laptop built-in speakers bleeding 1100-1800 RMS into built-in mic array!
        for i in 0..45 {
            let bleed = if i % 4 == 0 { 1600 } else { 1100 };
            assert!(
                gate.detect_barge_in(&[bleed; 320], 60.0).is_none(),
                "must not self-interrupt at step {i}"
            );
            tokio::time::advance(Duration::from_millis(20)).await;
        }
        // Even a sudden louder speaker syllable (2400 RMS when speaker peaks at 6000) never self-interrupts!
        gate.speaker(&[6000; 24_000]);
        for _ in 0..15 {
            assert!(gate.detect_barge_in(&[2400; 320], 60.0).is_none());
            tokio::time::advance(Duration::from_millis(20)).await;
        }
        assert!(gate.is_playing());
        // Deliberate loud close-field user speech ("Stopp!") cleanly breaks through (~200ms)!
        let mut triggered = None;
        for _ in 0..12 {
            if let Some(t) = gate.detect_barge_in(&[8500; 320], 60.0) {
                triggered = Some(t);
                break;
            }
            tokio::time::advance(Duration::from_millis(20)).await;
        }
        let trigger = triggered.expect("deliberate loud voice breaks through speakers");
        assert!(trigger.open_speakers);
        assert!(!gate.is_playing());
    }

    #[tokio::test(start_paused = true)]
    async fn echo_gain_persists_across_turns_and_warmup_speech_never_latches_max_gain() {
        let mut gate = EchoGate::default();
        gate.speaker(&[4000; 24_000]); // 1s turn
        // Brief user speech spike during warmup must stay capped (never 2.0)
        for _ in 0..5 {
            assert!(gate.detect_barge_in(&[12_000; 320], 60.0).is_none());
            tokio::time::advance(Duration::from_millis(20)).await;
        }
        assert!(gate.echo_gain <= 0.75, "warmup gain must remain capped: {}", gate.echo_gain);
        // Let turn finish and expire past 420ms BARGE_ECHO_TAIL
        tokio::time::advance(Duration::from_millis(1600)).await;
        assert!(!gate.is_playing());
        assert!(
            gate.echo_gain >= 0.10,
            "smoothed echo_gain should persist across turns: {}",
            gate.echo_gain
        );
    }

    #[tokio::test(start_paused = true)]
    async fn bridges_inter_sentence_gap_while_barge_playback_has_queued_chunks() {
        let mut gate = EchoGate::default();
        gate.speaker(&[3000; 12_000]); // 500ms sentence 1
        gate.speaker(&[0; 14_400]); // 600ms inter-sentence pause
        gate.speaker(&[3000; 12_000]); // 500ms sentence 2
        // Advance past sentence 1 + BARGE_ECHO_TAIL (420ms), still inside inter-sentence gap
        tokio::time::advance(Duration::from_millis(950)).await;
        assert!(
            gate.is_playing(),
            "must bridge inter-sentence gap while sentence 2 is queued"
        );
    }
}
