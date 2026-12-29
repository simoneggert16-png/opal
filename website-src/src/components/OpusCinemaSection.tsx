import React, { useEffect, useRef, useState } from 'react';
import { OPAL_INTERACTIVE_DEMOS, OpalAudience, OpalInteractiveDemo } from '../data/opalFilms';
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

/**
 * Film-Grade Interactive Demo Stage in pure Black & White + subtle Sky-Blue (#38BDF8).
 * Every interactive demo strictly plays the SPOKEN DEMO PROMPT FIRST inside the real monochrome
 * Opal Dynamic Island (with Charon voiceover audio), and ONLY AFTER the spoken prompt finishes
 * does the real 1:1 Windows 11 main action animate in.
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
  const [cursorMoved, setCursorMoved] = useState(false);
  const [visibleSteps, setVisibleSteps] = useState(0);
  const [runNonce, setRunNonce] = useState(0);

  const audioRef = useRef<HTMLAudioElement | null>(null);
  const userInteractedRef = useRef(false);

  const filtered =
    pillar === 'All'
      ? OPAL_INTERACTIVE_DEMOS
      : OPAL_INTERACTIVE_DEMOS.filter((d) => d.category === pillar);

  const demo: OpalInteractiveDemo =
    OPAL_INTERACTIVE_DEMOS.find((d) => d.id === selectedId) ||
    filtered[0] ||
    OPAL_INTERACTIVE_DEMOS[0];

  // Phase 1 (Spoken Prompt First) -> Phase 2 (Real Windows 11 Main Action)
  useEffect(() => {
    if (stageMode !== 'interactive') {
      if (audioRef.current) audioRef.current.pause();
      return;
    }

    setPhase('prompt');
    setPromptProgress(0);
    setCursorMoved(false);
    setVisibleSteps(0);

    let cancelled = false;
    const duration = demo.promptDurationMs;
    const startMs = performance.now();

    // Play real Charon spoken prompt audio if enabled and user has interacted
    if (audioEnabled && userInteractedRef.current) {
      try {
        if (!audioRef.current) audioRef.current = new Audio();
        const a = audioRef.current;
        a.pause();
        a.src = demo.promptAudio;
        a.currentTime = 0;
        a.play().catch(() => {});
      } catch {
        /* ignore autoplay guard */
      }
    } else if (audioRef.current) {
      audioRef.current.pause();
    }

    let raf = 0;
    const tick = (now: number) => {
      if (cancelled) return;
      const pct = Math.min(1, (now - startMs) / duration);
      setPromptProgress(pct);
      if (pct < 1) {
        raf = requestAnimationFrame(tick);
      } else {
        setPhase('action');
      }
    };
    raf = requestAnimationFrame(tick);

    return () => {
      cancelled = true;
      cancelAnimationFrame(raf);
    };
  }, [demo.id, stageMode, runNonce, audioEnabled]);

  // Animate Obsidian Cursor + Execution Steps once Phase 2 ('action') begins
  useEffect(() => {
    if (stageMode !== 'interactive' || phase !== 'action') return;
    const t1 = window.setTimeout(() => setCursorMoved(true), 220);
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
      if (audioRef.current) {
        audioRef.current.pause();
        audioRef.current = null;
      }
    };
  }, []);

  const selectDemo = (id: string) => {
    userInteractedRef.current = true;
    setStageMode('interactive');
    setSelectedId(id);
    setRunNonce((n) => n + 1);
  };

  const replayPromptFirst = () => {
    userInteractedRef.current = true;
    setAudioEnabled(true);
    setStageMode('interactive');
    setRunNonce((n) => n + 1);
  };

  const words = demo.spokenPrompt.split(' ');
  const revealedWords = Math.max(1, Math.ceil(promptProgress * words.length));

  return (
    <section
      id="films"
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

          <div className="inline-flex items-center p-1.5 rounded-full bg-white border border-black/[0.06] shadow-[0_6px_24px_rgba(0,0,0,0.05)] w-fit">
            <button
              type="button"
              onClick={() => {
                userInteractedRef.current = true;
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
              onClick={() => setStageMode('film')}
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
                  Opal Official Film — Local Whisper Flow, Ledger Auto-Fill, Explorer, Excel & Agents
                </span>
              </div>
              <span className="px-3 py-1 rounded-full bg-[#38bdf8]/15 border border-[#38bdf8]/35 text-[#7dd3fc] text-[11.5px] font-mono">
                1080p · Charon + Lyria Score
              </span>
            </div>
            <div className="aspect-video w-full bg-black">
              <video
                src="/opal/v4/opal_official_film.mp4"
                poster="/opal/v4/v4_02_flow_studio.jpg"
                controls
                playsInline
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
              <div className="flex flex-wrap items-center p-1.5 rounded-2xl bg-white border border-black/[0.05] shadow-[0_4px_20px_rgba(0,0,0,0.03)] mb-3 gap-1">
                {PILLARS.map((cat) => (
                  <button
                    key={cat}
                    type="button"
                    onClick={() => {
                      userInteractedRef.current = true;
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
                              active ? 'text-[#7dd3fc]' : 'text-[#8e8e93]'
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
                            active ? 'text-white/65' : 'text-[#6e6e73]'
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
                {/* Real 1:1 Windows 11 Scene */}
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
                  <div className="absolute inset-0 z-30 flex flex-col items-center justify-center p-6 text-center">
                    <div className="inline-flex items-center gap-2.5 px-4 py-2 rounded-full bg-[#090a0f]/95 border border-white/20 shadow-2xl mb-5">
                      <span className="w-2 h-2 rounded-full bg-[#38bdf8] animate-pulse" />
                      <span className="text-[12px] font-medium text-white tracking-tight">
                        Step 1 of 2 · Spoken User Prompt (Charon)
                      </span>
                      <div className="flex items-end gap-[2.5px] h-3.5 ml-1">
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

                    <div className="max-w-[540px] rounded-[22px] bg-[#090a0f]/88 border border-white/16 px-7 py-6 backdrop-blur-xl shadow-2xl">
                      <p className="text-[clamp(1.2rem,2.1vw,1.65rem)] font-normal leading-[1.32] tracking-[-0.02em] text-white">
                        “{words.slice(0, revealedWords).join(' ')}”
                      </p>
                      <div className="mt-5 h-1 w-full rounded-full bg-white/15 overflow-hidden">
                        <div
                          className="h-full bg-[#38bdf8] rounded-full transition-all duration-75"
                          style={{ width: `${Math.round(promptProgress * 100)}%` }}
                        />
                      </div>
                      <div className="mt-2.5 flex items-center justify-between gap-6 text-[11px] font-mono text-white/60">
                        <span>OPAL DYNAMIC ISLAND</span>
                        <span className="text-[#7dd3fc]">MAIN DEMO NEXT →</span>
                      </div>
                    </div>
                  </div>
                )}

                {/* PHASE 2 OVERLAY: REAL WINDOWS 11 ACTION (Spotlight Box + Compact Obsidian Cursor) */}
                {phase === 'action' && (
                  <>
                    {/* Top Monochrome Dynamic Island Active Status */}
                    <div className="absolute top-3 left-1/2 -translate-x-1/2 z-20 px-4 py-1.5 rounded-full bg-[#090a0f]/94 border border-white/20 shadow-xl flex items-center gap-2.5 backdrop-blur-md">
                      <span className="w-2 h-2 rounded-full bg-[#38bdf8]" />
                      <span className="text-[11.5px] font-medium text-white">
                        {demo.islandActionLabel}
                      </span>
                    </div>

                    {/* Monochrome Liquid Glass Spotlight Box */}
                    {demo.spotlight && (
                      <div
                        className="pointer-events-none absolute z-20 rounded-[12px] border-2 border-white/90 bg-[#38bdf8]/10 shadow-[0_0_24px_rgba(56,189,248,0.28)] transition-all duration-500"
                        style={{
                          left: `${demo.spotlight.x}%`,
                          top: `${demo.spotlight.y}%`,
                          width: `${demo.spotlight.w}%`,
                          height: `${demo.spotlight.h}%`,
                          opacity: cursorMoved ? 1 : 0,
                        }}
                      >
                        <div className="absolute -top-8 left-0 px-2.5 py-1 rounded-full bg-[#090a0f]/95 border border-white/20 text-white text-[10.5px] font-medium whitespace-nowrap shadow-xl flex items-center gap-1.5">
                          <span className="w-1.5 h-1.5 rounded-full bg-[#38bdf8]" />
                          <span>{demo.spotlight.label}</span>
                        </div>
                      </div>
                    )}

                    {/* Compact Rounded Obsidian Cursor */}
                    <div
                      className="pointer-events-none absolute z-30 transition-all duration-700 ease-[cubic-bezier(0.22,1,0.36,1)]"
                      style={{
                        left: `${cursorMoved ? demo.cursorEnd.x : demo.cursorStart.x}%`,
                        top: `${cursorMoved ? demo.cursorEnd.y : demo.cursorStart.y}%`,
                      }}
                    >
                      <svg
                        width="22"
                        height="22"
                        viewBox="0 0 24 24"
                        className="drop-shadow-[0_3px_8px_rgba(0,0,0,0.65)]"
                      >
                        <path
                          d="M4.2 3.2 C4.2 2.4 5.1 2.0 5.7 2.5 L18.2 12.1 C18.9 12.6 18.5 13.7 17.6 13.8 L12.3 14.3 L9.4 18.9 C8.9 19.6 7.8 19.3 7.7 18.4 L4.2 3.2 Z"
                          fill="#090a0f"
                          stroke="#ffffff"
                          strokeWidth="1.7"
                          strokeLinejoin="round"
                        />
                      </svg>
                      <div className="ml-4 -mt-1 inline-flex items-center gap-1.5 px-2.5 py-1 rounded-full bg-[#090a0f]/94 border border-white/22 text-white text-[10px] font-medium whitespace-nowrap shadow-lg">
                        <span className="w-1.5 h-1.5 rounded-full bg-white" />
                        <span>{demo.cursorTag}</span>
                      </div>
                    </div>
                  </>
                )}
              </div>

              {/* Playback Controls + Phase Indicator + Live Execution Log */}
              <div className="rounded-[20px] bg-white border border-black/[0.06] p-5">
                <div className="flex flex-wrap items-center justify-between gap-3 pb-4 border-b border-black/[0.06]">
                  <div className="flex items-center gap-2">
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
                        onClick={() => setPhase('action')}
                        className="px-3.5 py-2 rounded-full bg-[#f5f5f7] text-[#1d1d1f] text-[12px] font-medium hover:bg-[#e5e5ea] transition-colors cursor-pointer"
                      >
                        Skip to Action →
                      </button>
                    )}
                  </div>

                  <button
                    type="button"
                    onClick={() => {
                      userInteractedRef.current = true;
                      const next = !audioEnabled;
                      setAudioEnabled(next);
                      if (!next && audioRef.current) audioRef.current.pause();
                    }}
                    className="px-3.5 py-1.5 rounded-full bg-[#f5f5f7] text-[#1d1d1f] text-[12px] font-medium border border-black/[0.06] hover:border-black/25 cursor-pointer"
                  >
                    {audioEnabled ? 'Charon Voice: On' : 'Charon Voice: Muted'}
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
                        style={{ opacity: done ? 1 : 0.35 }}
                      >
                        <span
                          className={`w-5 h-5 rounded-full flex items-center justify-center text-[10.5px] font-mono shrink-0 ${
                            done
                              ? 'bg-[#1d1d1f] text-white'
                              : 'bg-[#f0f0f2] text-[#8e8e93]'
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
                  <span>Explore all workflows & Launch Film</span>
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
