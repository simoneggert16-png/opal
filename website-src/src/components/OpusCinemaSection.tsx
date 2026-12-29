import React, { useEffect, useRef, useState } from 'react';
import { OPAL_INTERACTIVE_DEMOS, OpalAudience, OpalInteractiveDemo } from '../data/opalFilms';
import { claimMedia, releaseMedia } from '../mediaBus';
import { OpalMark } from './OpalMark';

interface OpusCinemaSectionProps {
  onOpenAllWorkflows: () => void;
}

const PILLARS: Array<'All' | OpalAudience> = [
  'All',
  'Whisper Flow',
  'Live Spotlight',
  'Auto-Fill & Forms',
  'Hands for Agents',
  'Virtual Screen',
];

type StageMode = 'interactive' | 'film';
type DemoPhase = 'prompt' | 'action';

const PROMPT_MEDIA_ID = 'opus-cinema-prompt';
const FILM_MEDIA_ID = 'opus-cinema-film';

/**
 * Film-Grade Interactive Demo Stage in pure Black & White + subtle Sky-Blue (#38BDF8).
 * Every interactive demo strictly plays the SPOKEN DEMO PROMPT FIRST (synced to real Charon audio
 * when unmuted, or ffprobe-verified duration when muted/autoplay-blocked), and ONLY AFTER the
 * spoken prompt completes does the real 1:1 Windows 11 action reveal — with zero duplicate islands.
 */
export const OpusCinemaSection: React.FC<OpusCinemaSectionProps> = ({
  onOpenAllWorkflows,
}) => {
  const [stageMode, setStageMode] = useState<StageMode>('interactive');
  const [pillar, setPillar] = useState<'All' | OpalAudience>('All');
  const [selectedId, setSelectedId] = useState<string>(OPAL_INTERACTIVE_DEMOS[0].id);
  const [phase, setPhase] = useState<DemoPhase>('prompt');
  const [promptProgress, setPromptProgress] = useState(0);
  const [audioEnabled, setAudioEnabled] = useState(true);
  const [autoplayBlocked, setAutoplayBlocked] = useState(false);
  const [spotlightVisible, setSpotlightVisible] = useState(false);
  const [visibleSteps, setVisibleSteps] = useState(0);
  const [runNonce, setRunNonce] = useState(0);
  const [hasEnteredView, setHasEnteredView] = useState(false);

  const sectionRef = useRef<HTMLElement>(null);
  const audioRef = useRef<HTMLAudioElement | null>(null);
  const filmVideoRef = useRef<HTMLVideoElement | null>(null);
  const phase1RafRef = useRef<number>(0);
  const phase1CancelledRef = useRef<boolean>(false);
  const audioEnabledRef = useRef<boolean>(audioEnabled);
  audioEnabledRef.current = audioEnabled;

  const filtered =
    pillar === 'All'
      ? OPAL_INTERACTIVE_DEMOS
      : OPAL_INTERACTIVE_DEMOS.filter((d) => d.category === pillar);

  const demo: OpalInteractiveDemo =
    OPAL_INTERACTIVE_DEMOS.find((d) => d.id === selectedId) ||
    filtered[0] ||
    OPAL_INTERACTIVE_DEMOS[0];

  // Gate initial demo playback until section enters viewport (threshold: 0.25)
  useEffect(() => {
    const el = sectionRef.current;
    if (!el) return;
    const io = new IntersectionObserver(
      ([entry]) => {
        if (entry.isIntersecting) {
          setHasEnteredView(true);
          io.disconnect();
        }
      },
      { threshold: 0.25 }
    );
    io.observe(el);
    return () => io.disconnect();
  }, []);

  const stopPromptAudio = () => {
    if (audioRef.current) {
      audioRef.current.onended = null;
      audioRef.current.onerror = null;
      audioRef.current.pause();
    }
    releaseMedia(PROMPT_MEDIA_ID);
  };

  // Phase 1 (Spoken Prompt First) -> Phase 2 (Real Windows 11 Main Action)
  // Note: audioEnabled is read via audioEnabledRef so toggling mute never restarts the demo.
  useEffect(() => {
    if (stageMode !== 'interactive') {
      stopPromptAudio();
      if (phase1RafRef.current) {
        cancelAnimationFrame(phase1RafRef.current);
        phase1RafRef.current = 0;
      }
      return;
    }
    if (!hasEnteredView) return;

    phase1CancelledRef.current = false;
    setPhase('prompt');
    setPromptProgress(0);
    setSpotlightVisible(false);
    setVisibleSteps(0);

    const duration = demo.promptDurationMs;
    const startMs = performance.now();
    let audioDriving = false;

    const finishToAction = () => {
      if (phase1CancelledRef.current) return;
      phase1CancelledRef.current = true;
      if (phase1RafRef.current) {
        cancelAnimationFrame(phase1RafRef.current);
        phase1RafRef.current = 0;
      }
      releaseMedia(PROMPT_MEDIA_ID);
      setPromptProgress(1);
      setPhase('action');
    };

    if (audioEnabledRef.current) {
      try {
        if (!audioRef.current) audioRef.current = new Audio();
        const a = audioRef.current;
        a.pause();
        a.src = demo.promptAudio;
        a.onended = () => {
          audioDriving = false;
          finishToAction();
        };
        a.onerror = () => {
          audioDriving = false;
          releaseMedia(PROMPT_MEDIA_ID);
        };
        claimMedia(PROMPT_MEDIA_ID, () => {
          audioDriving = false;
          a.pause();
        });
        audioDriving = true;
        const playPromise = a.play();
        if (playPromise) {
          playPromise
            .then(() => {
              if (!phase1CancelledRef.current) setAutoplayBlocked(false);
            })
            .catch(() => {
              audioDriving = false;
              releaseMedia(PROMPT_MEDIA_ID);
              if (!phase1CancelledRef.current) setAutoplayBlocked(true);
            });
        }
      } catch {
        audioDriving = false;
        setAutoplayBlocked(true);
      }
    } else {
      stopPromptAudio();
    }

    const tick = (now: number) => {
      if (phase1CancelledRef.current) {
        phase1RafRef.current = 0;
        return;
      }

      const a = audioRef.current;
      if (
        audioDriving &&
        audioEnabledRef.current &&
        a &&
        !a.paused &&
        Number.isFinite(a.duration) &&
        a.duration > 0
      ) {
        const pct = Math.min(1, a.currentTime / a.duration);
        setPromptProgress(pct);
        phase1RafRef.current = requestAnimationFrame(tick);
        return;
      }

      const pct = Math.min(1, (now - startMs) / duration);
      setPromptProgress(pct);
      if (pct < 1) {
        phase1RafRef.current = requestAnimationFrame(tick);
      } else {
        finishToAction();
      }
    };

    phase1RafRef.current = requestAnimationFrame(tick);

    return () => {
      phase1CancelledRef.current = true;
      if (phase1RafRef.current) {
        cancelAnimationFrame(phase1RafRef.current);
        phase1RafRef.current = 0;
      }
      if (audioRef.current) {
        audioRef.current.onended = null;
        audioRef.current.onerror = null;
      }
    };
  }, [demo.id, demo.promptAudio, demo.promptDurationMs, stageMode, runNonce, hasEnteredView]);

  // Animate Spotlight + Execution Steps once Phase 2 ('action') begins
  useEffect(() => {
    if (stageMode !== 'interactive' || phase !== 'action') return;
    const t1 = window.setTimeout(() => setSpotlightVisible(true), 220);
    const t2 = window.setTimeout(() => setVisibleSteps(1), 420);
    const t3 = window.setTimeout(() => setVisibleSteps(2), 1150);
    const t4 = window.setTimeout(() => setVisibleSteps(3), 1850);
    return () => {
      window.clearTimeout(t1);
      window.clearTimeout(t2);
      window.clearTimeout(t3);
      window.clearTimeout(t4);
    };
  }, [phase, stageMode, demo.id, runNonce]);

  useEffect(() => {
    return () => {
      phase1CancelledRef.current = true;
      if (phase1RafRef.current) {
        cancelAnimationFrame(phase1RafRef.current);
        phase1RafRef.current = 0;
      }
      stopPromptAudio();
      audioRef.current = null;
      releaseMedia(FILM_MEDIA_ID);
    };
  }, []);

  const selectDemo = (id: string) => {
    setHasEnteredView(true);
    setStageMode('interactive');
    setSelectedId(id);
    setRunNonce((n) => n + 1);
  };

  const replayPromptFirst = () => {
    setHasEnteredView(true);
    setAudioEnabled(true);
    audioEnabledRef.current = true;
    setAutoplayBlocked(false);
    setStageMode('interactive');
    setRunNonce((n) => n + 1);
  };

  const skipToAction = () => {
    phase1CancelledRef.current = true;
    if (phase1RafRef.current) {
      cancelAnimationFrame(phase1RafRef.current);
      phase1RafRef.current = 0;
    }
    stopPromptAudio();
    setPromptProgress(1);
    setPhase('action');
  };

  const toggleVoice = () => {
    const next = !audioEnabled;
    setAudioEnabled(next);
    audioEnabledRef.current = next;
    if (!next) {
      setAutoplayBlocked(false);
      stopPromptAudio();
    } else if (phase === 'prompt' && stageMode === 'interactive') {
      // Unmuting during Phase 1 resumes/starts audio from current progress without restarting demo
      setAutoplayBlocked(false);
      try {
        if (!audioRef.current) audioRef.current = new Audio();
        const a = audioRef.current;
        if (!a.src || !a.src.endsWith(demo.promptAudio)) {
          a.src = demo.promptAudio;
        }
        claimMedia(PROMPT_MEDIA_ID, () => a.pause());
        a.play().catch(() => {
          releaseMedia(PROMPT_MEDIA_ID);
          setAutoplayBlocked(true);
        });
      } catch {
        setAutoplayBlocked(true);
      }
    }
  };

  const words = demo.spokenPrompt.split(' ');
  const revealedWords = Math.max(1, Math.ceil(promptProgress * words.length));

  return (
    <section
      id="films"
      ref={sectionRef}
      className="relative w-full py-24 md:py-32 px-6 md:px-14 bg-[#f5f5f7] border-t border-black/[0.06]"
    >
      <div className="max-w-[1340px] mx-auto">
        {/* TOP EDITORIAL ROW + MODE SWITCH */}
        <div className="flex flex-col lg:flex-row lg:items-end justify-between gap-8 mb-10">
          <div>
            <div className="text-[12.5px] font-semibold uppercase tracking-[0.08em] text-[#6e6e73] mb-3">
              SPOKEN PROMPT FIRST · REAL 1:1 WINDOWS 11 DEMOS
            </div>
            <h2 className="text-[clamp(3.0rem,5.4vw,4.9rem)] font-normal leading-[0.96] tracking-[-0.045em] text-[#1d1d1f]">
              Hear the prompt.
              <br />
              Watch Opal{' '}
              <span className="inline-flex items-baseline">
                <span>(</span>
                <span>execute</span>
                <span>)</span>
              </span>
            </h2>
          </div>

          <div
            className="inline-flex flex-wrap items-center p-1.5 rounded-full bg-white border border-black/[0.06] shadow-[0_6px_24px_rgba(0,0,0,0.05)] w-fit"
            role="group"
            aria-label="Demo stage mode"
          >
            <button
              type="button"
              aria-pressed={stageMode === 'interactive'}
              onClick={() => {
                setHasEnteredView(true);
                setStageMode('interactive');
                setRunNonce((n) => n + 1);
              }}
              className={`px-4 py-2 rounded-full text-[13px] font-medium transition-all cursor-pointer ${
                stageMode === 'interactive'
                  ? 'bg-[#1d1d1f] text-white'
                  : 'text-[#6e6e73] hover:text-[#1d1d1f]'
              }`}
            >
              Interactive Demos (Prompt → Action)
            </button>
            <button
              type="button"
              aria-pressed={stageMode === 'film'}
              onClick={() => {
                stopPromptAudio();
                setStageMode('film');
              }}
              className={`px-4 py-2 rounded-full text-[13px] font-medium transition-all cursor-pointer ${
                stageMode === 'film'
                  ? 'bg-[#1d1d1f] text-white'
                  : 'text-[#6e6e73] hover:text-[#1d1d1f]'
              }`}
            >
              Official Launch Film (53s · 16:9)
            </button>
          </div>
        </div>

        {stageMode === 'film' ? (
          /* FULL 16:9 OFFICIAL V4 LAUNCH FILM STAGE */
          <div className="rounded-[26px] bg-[#090a0f] border border-black/12 shadow-[0_28px_80px_rgba(0,0,0,0.22)] overflow-hidden">
            <div className="px-6 py-4 border-b border-white/10 flex flex-wrap items-center justify-between gap-4">
              <div className="flex items-center gap-3">
                <OpalMark size={20} inverted />
                <span className="text-[14px] font-medium text-white">
                  Opal Official Film — Local Whisper Flow, Ledger Auto-Fill, Explorer, Excel &amp; Agents
                </span>
              </div>
              <span className="px-3 py-1 rounded-full bg-[#38bdf8]/15 border border-[#38bdf8]/35 text-[#7dd3fc] text-[11.5px] font-mono">
                1080p · Charon + Lyria Score
              </span>
            </div>
            <div className="aspect-video w-full bg-black">
              <video
                ref={filmVideoRef}
                src="/opal/v4/opal_official_film.mp4"
                poster="/opal/v4/v4_02_flow_studio.jpg"
                controls
                playsInline
                onPlay={() =>
                  claimMedia(FILM_MEDIA_ID, () => {
                    filmVideoRef.current?.pause();
                  })
                }
                onPause={() => releaseMedia(FILM_MEDIA_ID)}
                onEnded={() => releaseMedia(FILM_MEDIA_ID)}
                className="w-full h-full object-contain"
              />
            </div>
          </div>
        ) : (
          /* INTERACTIVE TWO-PHASE FILM-GRADE STAGE (SPOKEN PROMPT FIRST -> REAL WINDOWS 11 ACTION) */
          <div className="grid grid-cols-1 lg:grid-cols-12 gap-8 items-start">
            {/* LEFT 5 COLS: Category Filter, Demo Picker & Editorial Details */}
            <div className="lg:col-span-5 flex flex-col">
              {/* Category Pills */}
              <div
                className="flex flex-wrap items-center p-1.5 rounded-2xl bg-white border border-black/[0.05] shadow-[0_4px_20px_rgba(0,0,0,0.03)] mb-3 gap-1"
                role="group"
                aria-label="Filter interactive demos"
              >
                {PILLARS.map((cat) => (
                  <button
                    key={cat}
                    type="button"
                    aria-pressed={pillar === cat}
                    onClick={() => {
                      setHasEnteredView(true);
                      setPillar(cat);
                      const next =
                        cat === 'All'
                          ? OPAL_INTERACTIVE_DEMOS
                          : OPAL_INTERACTIVE_DEMOS.filter((d) => d.category === cat);
                      if (next[0]) selectDemo(next[0].id);
                    }}
                    className={`px-3 py-1.5 rounded-full text-[12px] font-medium transition-all cursor-pointer ${
                      pillar === cat
                        ? 'bg-[#1d1d1f] text-white'
                        : 'text-[#6e6e73] hover:text-[#1d1d1f]'
                    }`}
                  >
                    {cat}
                  </button>
                ))}
              </div>

              {/* Demo Selector List */}
              <div className="space-y-2 mb-6">
                {filtered.map((item) => {
                  const active = item.id === demo.id;
                  return (
                    <button
                      key={item.id}
                      type="button"
                      aria-pressed={active}
                      onClick={() => selectDemo(item.id)}
                      className={`w-full text-left rounded-[16px] px-4 py-3.5 transition-all cursor-pointer border flex items-center justify-between gap-3 ${
                        active
                          ? 'bg-[#090a0f] text-white border-[#090a0f] shadow-[0_12px_30px_rgba(0,0,0,0.14)]'
                          : 'bg-white text-[#1d1d1f] border-black/[0.05] hover:border-black/20'
                      }`}
                    >
                      <div className="min-w-0">
                        <div className="flex items-center gap-2 mb-0.5">
                          <span
                            className={`text-[11px] font-mono ${
                              active ? 'text-[#7dd3fc]' : 'text-[#6e6e73]'
                            }`}
                          >
                            {item.num}
                          </span>
                          <span className="text-[14px] font-medium truncate">
                            {item.shortLabel.replace(/^\d+\s+/, '')}
                          </span>
                        </div>
                        <div
                          className={`text-[12px] truncate ${
                            active ? 'text-white/70' : 'text-[#6e6e73]'
                          }`}
                        >
                          “{item.spokenPrompt}”
                        </div>
                      </div>
                      <span
                        className={`text-[11px] font-mono shrink-0 px-2.5 py-1 rounded-full ${
                          active
                            ? 'bg-white/12 text-white'
                            : 'bg-[#f5f5f7] text-[#515154]'
                        }`}
                      >
                        {item.timeSaved}
                      </span>
                    </button>
                  );
                })}
              </div>

              {/* Active Demo Description */}
              <div className="rounded-[20px] bg-white border border-black/[0.05] p-6">
                <div className="flex items-center justify-between gap-2 mb-2">
                  <span className="text-[11.5px] font-mono uppercase text-[#6e6e73]">
                    {demo.apps}
                  </span>
                  <span className="px-2.5 py-0.5 rounded-full bg-[#f5f5f7] text-[11px] font-semibold text-[#1d1d1f] tabular">
                    {demo.metric}
                  </span>
                </div>
                <h3 className="text-[22px] font-normal leading-[1.15] tracking-[-0.025em] text-[#1d1d1f] mb-2.5">
                  {demo.title}
                </h3>
                <p className="text-[13.5px] leading-[1.5] text-[#515154] mb-3">
                  {demo.summary}
                </p>
                <p className="text-[12.5px] leading-[1.48] text-[#6e6e73] pt-3 border-t border-black/[0.06]">
                  {demo.whyNonObvious}
                </p>
              </div>
            </div>

            {/* RIGHT 7 COLS: REAL 16:10 FILM-GRADE WINDOWS 11 STAGE */}
            <div className="lg:col-span-7 flex flex-col gap-4">
              <div className="relative w-full aspect-[16/10] rounded-[24px] bg-[#090a0f] border border-black/15 shadow-[0_28px_72px_rgba(0,0,0,0.20)] overflow-hidden select-none">
                {/* Real 1:1 Windows 11 Scene (already contains genuine Opal Dynamic Island + Obsidian Cursor) */}
                <img
                  src={demo.image}
                  alt={demo.title}
                  className="w-full h-full object-cover transition-all duration-700"
                  style={{
                    filter: phase === 'prompt' ? 'brightness(0.28) blur(5px)' : 'brightness(1) blur(0px)',
                    transform: phase === 'prompt' ? 'scale(1.03)' : 'scale(1)',
                  }}
                />

                {/* PHASE 1 OVERLAY: SPOKEN USER PROMPT FIRST (Monochrome Dynamic Island + Waveform + Transcript) */}
                {phase === 'prompt' && (
                  <div className="absolute inset-0 z-30 flex flex-col items-center justify-center p-5 sm:p-6 text-center">
                    <div className="inline-flex items-center gap-2.5 px-4 py-2 rounded-full bg-[#090a0f]/95 border border-white/20 shadow-2xl mb-4 sm:mb-5">
                      <span className="w-2 h-2 rounded-full bg-[#38bdf8] animate-pulse" />
                      <span className="text-[12px] font-medium text-white tracking-tight">
                        Step 1 of 2 · Spoken User Prompt
                        {audioEnabled && !autoplayBlocked ? ' (Charon)' : ' (Visual Preview)'}
                      </span>
                      <div className="flex items-end gap-[2.5px] h-3.5 ml-1" aria-hidden="true">
                        {[0.45, 0.9, 0.65, 1.0, 0.55].map((h, i) => (
                          <span
                            key={i}
                            className="w-[2.5px] rounded-full bg-white transition-all duration-150"
                            style={{
                              height: `${Math.round((0.35 + Math.abs(Math.sin(promptProgress * 18 + i)) * h) * 14)}px`,
                            }}
                          />
                        ))}
                      </div>
                    </div>

                    <div className="max-w-[540px] rounded-[22px] bg-[#090a0f]/88 border border-white/16 px-6 sm:px-7 py-5 sm:py-6 backdrop-blur-xl shadow-2xl">
                      <p className="text-[clamp(1.1rem,2.1vw,1.65rem)] font-normal leading-[1.32] tracking-[-0.02em] text-white">
                        “{words.slice(0, revealedWords).join(' ')}”
                      </p>
                      <div className="mt-5 h-1 w-full rounded-full bg-white/15 overflow-hidden">
                        <div
                          className="h-full bg-[#38bdf8] rounded-full transition-all duration-75"
                          style={{ width: `${Math.round(promptProgress * 100)}%` }}
                        />
                      </div>
                      <div className="mt-2.5 flex items-center justify-between gap-4 text-[11px] font-mono text-white/65">
                        <span>OPAL DYNAMIC ISLAND</span>
                        <span className="text-[#7dd3fc]">MAIN DEMO NEXT →</span>
                      </div>
                    </div>
                  </div>
                )}

                {/* PHASE 2 OVERLAY: Spotlight Box ONLY (no duplicate HTML island or cursor over baked captures!) */}
                {phase === 'action' && (
                  <>
                    {!demo.hasBakedIsland && (
                      <div className="absolute top-3 left-1/2 -translate-x-1/2 z-20 px-4 py-1.5 rounded-full bg-[#090a0f]/94 border border-white/20 shadow-xl flex items-center gap-2.5 backdrop-blur-md">
                        <span className="w-2 h-2 rounded-full bg-[#38bdf8]" />
                        <span className="text-[11.5px] font-medium text-white">
                          {demo.islandActionLabel}
                        </span>
                      </div>
                    )}

                    {demo.spotlight && (
                      <div
                        className="pointer-events-none absolute z-20 rounded-[12px] border-2 border-white/90 bg-[#38bdf8]/10 shadow-[0_0_24px_rgba(56,189,248,0.28)] transition-all duration-500"
                        style={{
                          left: `${demo.spotlight.x}%`,
                          top: `${demo.spotlight.y}%`,
                          width: `${demo.spotlight.w}%`,
                          height: `${demo.spotlight.h}%`,
                          opacity: spotlightVisible ? 1 : 0,
                        }}
                      >
                        <div className="absolute -top-8 left-0 px-2.5 py-1 rounded-full bg-[#090a0f]/95 border border-white/20 text-white text-[10.5px] font-medium whitespace-nowrap shadow-xl flex items-center gap-1.5">
                          <span className="w-1.5 h-1.5 rounded-full bg-[#38bdf8]" />
                          <span>{demo.spotlight.label}</span>
                        </div>
                      </div>
                    )}
                  </>
                )}
              </div>

              {/* Playback Controls + Phase Indicator + Live Execution Log */}
              <div className="rounded-[20px] bg-white border border-black/[0.06] p-5">
                <div className="flex flex-wrap items-center justify-between gap-3 pb-4 border-b border-black/[0.06]">
                  <div className="flex flex-wrap items-center gap-2">
                    <button
                      type="button"
                      onClick={replayPromptFirst}
                      className="inline-flex items-center gap-2 px-4 py-2 rounded-full bg-[#1d1d1f] text-white text-[12.5px] font-medium hover:bg-black transition-colors cursor-pointer"
                    >
                      <span>▶ Play Spoken Prompt → Demo</span>
                    </button>
                    {phase === 'prompt' && (
                      <button
                        type="button"
                        onClick={skipToAction}
                        className="px-3.5 py-2 rounded-full bg-[#f5f5f7] text-[#1d1d1f] text-[12px] font-medium hover:bg-[#e5e5ea] transition-colors cursor-pointer"
                      >
                        Skip to Action →
                      </button>
                    )}
                  </div>

                  <button
                    type="button"
                    aria-pressed={audioEnabled && !autoplayBlocked}
                    onClick={toggleVoice}
                    className="px-3.5 py-1.5 rounded-full bg-[#f5f5f7] text-[#1d1d1f] text-[12px] font-medium border border-black/[0.06] hover:border-black/25 cursor-pointer"
                  >
                    {!audioEnabled
                      ? 'Charon Voice: Muted'
                      : autoplayBlocked
                        ? 'Voice Blocked (Tap Play)'
                        : 'Charon Voice: On'}
                  </button>
                </div>

                {/* Live Step Telemetry */}
                <div className="mt-4 space-y-2">
                  {demo.steps.map((stepText, idx) => {
                    const done = phase === 'action' && visibleSteps > idx;
                    return (
                      <div
                        key={stepText}
                        className="flex items-center gap-3 text-[13px] transition-opacity duration-300"
                        style={{ opacity: done ? 1 : 0.4 }}
                      >
                        <span
                          className={`w-5 h-5 rounded-full flex items-center justify-center text-[10.5px] font-mono shrink-0 ${
                            done
                              ? 'bg-[#1d1d1f] text-white'
                              : 'bg-[#f0f0f2] text-[#6e6e73]'
                          }`}
                        >
                          {done ? '✓' : idx + 1}
                        </span>
                        <span className="text-[#1d1d1f] font-medium">{stepText}</span>
                      </div>
                    );
                  })}
                </div>
              </div>

              <div className="flex justify-end">
                <button
                  type="button"
                  onClick={onOpenAllWorkflows}
                  className="inline-flex items-center gap-2 px-5 py-2.5 rounded-full bg-white border border-black/[0.08] text-[#1d1d1f] text-[13px] font-medium hover:border-[#1d1d1f] transition-colors cursor-pointer"
                >
                  <span>Explore all workflows &amp; Launch Film</span>
                  <span aria-hidden="true">→</span>
                </button>
              </div>
            </div>
          </div>
        )}
      </div>
    </section>
  );
};
