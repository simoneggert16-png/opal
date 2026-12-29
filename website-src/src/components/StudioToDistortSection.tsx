import React, { useEffect, useRef, useState } from 'react';
import { DistortShaderStage } from './DistortShaderStage';
import { OpalMark } from './OpalMark';

interface StudioToDistortSectionProps {
  posterUrls: string[];
}

interface SetupStep {
  num: string;
  title: string;
  desc: string;
  audio: string;
  islandBadge: string;
  caption: string;
}

const SETUP_STEPS: SetupStep[] = [
  {
    num: '01',
    title: 'Download Native Build',
    desc: 'Native Windows x64, ARM64 & x86 builds verified by SHA-256. Runs in 23.9 MB RAM with zero Electron bloat.',
    audio: '/audio/setup_01.mp3',
    islandBadge: 'Opal v2.0 · SHA-256 Verified · 23.9 MB RAM',
    caption: 'Step 1 — Native Windows x64, ARM64 & x86 · Zero Electron',
  },
  {
    num: '02',
    title: 'Pick Local Whisper or Cloud',
    desc: 'Run Opal Flow 100% offline with faster-whisper ($0/mo) — or add your own Gemini key encrypted locally via Windows DPAPI.',
    audio: '/audio/setup_02.mp3',
    islandBadge: 'Opal Flow · faster-whisper Offline ($0)',
    caption: 'Step 2 — Built-in Free Wispr Flow Alternative + DPAPI Vault',
  },
  {
    num: '03',
    title: 'Auto-Detect Any Mouse & Hotkeys',
    desc: 'Click Detect Button and press any side button on any mouse (Logitech, Razer, Corsair, generic) or record custom shortcuts live.',
    audio: '/audio/setup_03.mp3',
    islandBadge: 'Mouse 4 Detected · Ctrl+Shift+D Bound Live',
    caption: 'Step 3 — Universal Any-Mouse Auto-Detector & Live Shortcuts',
  },
  {
    num: '04',
    title: 'Speak, Highlight & Take Over',
    desc: 'Highlight controls live on screen, automate apps on your Virtual Screen, and nudge your mouse to reclaim control in 10.7 ms.',
    audio: '/audio/setup_04.mp3',
    islandBadge: 'Listening · Live Spotlight & 10.7 ms Yield',
    caption: 'Step 4 — Real-Time Spotlight, Obsidian Cursor & 10.7 ms Takeover',
  },
];

function clamp01(v: number) {
  return Math.max(0, Math.min(1, v));
}

function smoothstep(a: number, b: number, x: number) {
  const t = clamp01((x - a) / (b - a));
  return t * t * (3 - 2 * t);
}

/**
 * Scroll-Driven 4-Step Setup Process Walkthrough Motion Graphic with Real Charon Voiceover Narration.
 * Completely replaces the old iPad/color-dot workbench with a clean, monochrome Black & White + subtle sky-blue
 * interactive setup walkthrough synced 1:1 to scroll position & optional narrated audio.
 */
export const StudioToDistortSection: React.FC<StudioToDistortSectionProps> = () => {
  const containerRef = useRef<HTMLDivElement>(null);
  const audioRef = useRef<HTMLAudioElement | null>(null);
  const lastPlayedStepRef = useRef<number>(-1);

  const [progress, setProgress] = useState(0);
  const [manualStep, setManualStep] = useState<number | null>(null);
  const [voiceoverOn, setVoiceoverOn] = useState(false);
  const [isSpeaking, setIsSpeaking] = useState(false);
  const [archChoice, setArchChoice] = useState<'x64' | 'ARM64' | 'x86'>('x64');

  useEffect(() => {
    let scheduled = false;
    const update = () => {
      scheduled = false;
      const el = containerRef.current;
      if (!el) return;
      const rect = el.getBoundingClientRect();
      const total = Math.max(1, el.offsetHeight - window.innerHeight);
      const p = clamp01(-rect.top / total);
      setProgress(p);
    };
    const onScroll = () => {
      if (!scheduled) {
        scheduled = true;
        requestAnimationFrame(update);
      }
    };
    update();
    window.addEventListener('scroll', onScroll, { passive: true });
    window.addEventListener('resize', onScroll);
    return () => {
      window.removeEventListener('scroll', onScroll);
      window.removeEventListener('resize', onScroll);
    };
  }, []);

  const studioPhase = clamp01(progress / 0.68);
  const scrollStep = Math.min(3, Math.floor(studioPhase * 4));
  const activeStep = manualStep !== null ? manualStep : scrollStep;

  // Reset manual override once user actively scrolls into a different step band
  const prevScrollStepRef = useRef(scrollStep);
  useEffect(() => {
    if (scrollStep !== prevScrollStepRef.current) {
      prevScrollStepRef.current = scrollStep;
      setManualStep(null);
    }
  }, [scrollStep]);

  const playStepAudio = (stepIdx: number) => {
    const src = SETUP_STEPS[stepIdx]?.audio;
    if (!src) return;
    try {
      if (!audioRef.current) {
        audioRef.current = new Audio();
      }
      const a = audioRef.current;
      a.pause();
      a.src = src;
      a.currentTime = 0;
      a.onplay = () => setIsSpeaking(true);
      a.onended = () => setIsSpeaking(false);
      a.onerror = () => setIsSpeaking(false);
      a.play().catch(() => setIsSpeaking(false));
      lastPlayedStepRef.current = stepIdx;
    } catch {
      setIsSpeaking(false);
    }
  };

  useEffect(() => {
    if (!voiceoverOn) {
      if (audioRef.current) {
        audioRef.current.pause();
      }
      setIsSpeaking(false);
      return;
    }
    if (lastPlayedStepRef.current !== activeStep) {
      playStepAudio(activeStep);
    }
  }, [voiceoverOn, activeStep]);

  useEffect(() => {
    return () => {
      if (audioRef.current) {
        audioRef.current.pause();
        audioRef.current = null;
      }
    };
  }, []);

  const editorFadeOut = 1 - smoothstep(0.75, 0.80, progress);
  const distortWipe = smoothstep(0.80, 0.86, progress);
  const distortVisible = distortWipe > 0.005;

  const totalTicks = 40;
  const activeTickPos = (activeStep / 3) * (totalTicks - 1);
  const curStep = SETUP_STEPS[activeStep];

  return (
    <section
      id="how-it-works"
      ref={containerRef}
      className="relative w-full"
      style={{ height: '340vh' }}
    >
      <div className="sticky top-0 h-[100svh] w-full overflow-hidden bg-[#f5f5f7]">
        {editorFadeOut > 0.01 && (
          <div
            className="absolute inset-0 flex items-center justify-center px-6 md:px-12 pt-[74px] pb-6"
            style={{
              opacity: editorFadeOut,
              pointerEvents: editorFadeOut > 0.5 ? 'auto' : 'none',
            }}
          >
            <div className="w-full max-w-[1340px] flex flex-col lg:flex-row items-center gap-6 lg:gap-9">
              {/* LEFT: SCROLL-DRIVEN 16:10 SETUP PROCESS MOTION GRAPHIC STAGE */}
              <div className="relative flex-1 min-w-0 w-full">
                <div className="relative w-full aspect-[16/10] max-h-[72svh] rounded-[22px] bg-[#090a0f] border border-black/12 shadow-[0_28px_72px_rgba(0,0,0,0.16)] overflow-hidden flex flex-col">
                  {/* Top Bar with Monochrome Opal Island + Charon Voiceover Toggle */}
                  <div className="relative z-20 px-4 py-3 border-b border-white/10 flex items-center justify-between gap-3 bg-[#090a0f]/95">
                    <div className="flex items-center gap-2.5 min-w-0">
                      <OpalMark size={18} inverted />
                      <span className="text-[11.5px] font-semibold text-white tracking-tight shrink-0">
                        Setup Walkthrough
                      </span>
                      <span className="text-white/25 hidden sm:inline">/</span>
                      <span className="text-[11px] text-white/65 truncate hidden sm:inline">
                        {curStep.islandBadge}
                      </span>
                    </div>

                    <button
                      type="button"
                      onClick={() => {
                        if (!voiceoverOn) {
                          setVoiceoverOn(true);
                          playStepAudio(activeStep);
                        } else {
                          setVoiceoverOn(false);
                        }
                      }}
                      className={`inline-flex items-center gap-2 px-3.5 py-1.5 rounded-full text-[11.5px] font-medium transition-all cursor-pointer shrink-0 ${
                        voiceoverOn
                          ? 'bg-white text-[#090a0f]'
                          : 'bg-white/10 text-white hover:bg-white/18 border border-white/15'
                      }`}
                    >
                      <span
                        className={`w-1.5 h-1.5 rounded-full ${
                          voiceoverOn ? 'bg-[#38bdf8]' : 'bg-white/60'
                        }`}
                      />
                      <span>
                        {voiceoverOn
                          ? isSpeaking
                            ? 'Voiceover Playing (Charon)'
                            : 'Voiceover Active'
                          : 'Play Setup Voiceover'}
                      </span>
                    </button>
                  </div>

                  {/* Dynamic Visual Motion Stage Synced 1:1 to Active Step 01..04 */}
                  <div className="relative flex-1 min-h-0 overflow-hidden bg-[#06070b]">
                    {/* STEP 01: Native Multi-Arch Download & SHA-256 Verification */}
                    <div
                      className="absolute inset-0 p-6 md:p-8 flex flex-col justify-between transition-all duration-500"
                      style={{
                        opacity: activeStep === 0 ? 1 : 0,
                        transform: `translateY(${activeStep === 0 ? 0 : 18}px)`,
                        pointerEvents: activeStep === 0 ? 'auto' : 'none',
                      }}
                    >
                      <div className="flex items-center justify-between">
                        <span className="px-3 py-1 rounded-full bg-white/8 border border-white/14 text-[11px] font-mono text-white/80">
                          STEP 01 / 04 · VERIFIED WINDOWS INSTALL
                        </span>
                        <span className="px-3 py-1 rounded-full bg-[#38bdf8]/15 border border-[#38bdf8]/35 text-[#7dd3fc] text-[11px] font-mono">
                          23.9 MB RAM · 0 ELECTRON
                        </span>
                      </div>

                      <div className="my-auto max-w-[540px] mx-auto w-full rounded-[18px] bg-[#10121a] border border-white/12 p-6 shadow-2xl">
                        <div className="flex items-center justify-between mb-4">
                          <div className="flex items-center gap-3">
                            <OpalMark size={30} inverted />
                            <div>
                              <div className="text-[15px] font-semibold text-white">Opal Installer v2.0</div>
                              <div className="text-[11.5px] text-white/55">Self-contained .NET 10 + Rust DeskDive Core</div>
                            </div>
                          </div>
                          <span className="text-[11px] font-mono text-[#7dd3fc]">SHA-256 OK</span>
                        </div>

                        {/* Interactive Architecture Selector Pills */}
                        <div className="grid grid-cols-3 gap-2 mb-4">
                          {(['x64', 'ARM64', 'x86'] as const).map((arch) => (
                            <button
                              key={arch}
                              type="button"
                              onClick={() => setArchChoice(arch)}
                              className={`py-2 rounded-[10px] text-[12px] font-mono font-semibold border transition-all cursor-pointer ${
                                archChoice === arch
                                  ? 'bg-white text-[#090a0f] border-white'
                                  : 'bg-white/6 text-white/75 border-white/12 hover:bg-white/12'
                              }`}
                            >
                              Windows {arch}
                            </button>
                          ))}
                        </div>

                        <div className="rounded-[12px] bg-black/60 border border-white/10 px-3.5 py-2.5 font-mono text-[11.5px] text-white/85 flex items-center justify-between">
                          <span className="truncate">irm https://opalbridge.ch/install.ps1 | iex</span>
                          <span className="text-[#7dd3fc] shrink-0 ml-2">5s</span>
                        </div>

                        <div className="mt-4 h-1.5 rounded-full bg-white/10 overflow-hidden">
                          <div className="h-full w-full bg-gradient-to-r from-white via-[#38bdf8] to-white rounded-full" />
                        </div>
                      </div>

                      <div className="flex items-center justify-between text-[11.5px] text-white/55">
                        <span>Zero Python setup · Zero background ports</span>
                        <span className="font-mono text-white/80">Native {archChoice} Ready</span>
                      </div>
                    </div>

                    {/* STEP 02: Real Opal Flow Studio ($0 Local Whisper + DPAPI Encryption) */}
                    <div
                      className="absolute inset-0 transition-all duration-500 flex items-center justify-center p-4"
                      style={{
                        opacity: activeStep === 1 ? 1 : 0,
                        transform: `scale(${activeStep === 1 ? 1 : 0.97})`,
                        pointerEvents: activeStep === 1 ? 'auto' : 'none',
                      }}
                    >
                      <img
                        src="/opal/v4/v4_02_flow_studio.jpg"
                        alt="Opal Flow Studio — Free Offline Local Whisper Setup"
                        className="w-full h-full object-cover rounded-[12px]"
                      />
                      <div className="absolute bottom-4 left-4 right-4 px-4 py-2.5 rounded-[14px] bg-[#090a0f]/88 border border-white/15 backdrop-blur-md flex items-center justify-between gap-3">
                        <div className="flex items-center gap-2.5">
                          <span className="w-2 h-2 rounded-full bg-[#38bdf8]" />
                          <span className="text-[12px] font-medium text-white">
                            Local faster-whisper ($0 Offline) · API keys protected by Windows DPAPI
                          </span>
                        </div>
                        <span className="text-[11px] font-mono text-[#7dd3fc] shrink-0">0 PLAINTEXT</span>
                      </div>
                    </div>

                    {/* STEP 03: Real Controls Tab (Auto-Detect Any Mouse Button + Live Hotkeys) */}
                    <div
                      className="absolute inset-0 transition-all duration-500 flex items-center justify-center p-4 bg-[#090a0f]"
                      style={{
                        opacity: activeStep === 2 ? 1 : 0,
                        transform: `scale(${activeStep === 2 ? 1 : 0.97})`,
                        pointerEvents: activeStep === 2 ? 'auto' : 'none',
                      }}
                    >
                      <img
                        src="/opal/v4/flow_studio_controls.png"
                        alt="Opal Controls Tab — Universal Any-Mouse Auto-Detector and Keyboard Shortcuts"
                        className="h-full w-auto max-w-full object-contain rounded-[14px] shadow-2xl"
                      />
                      <div className="absolute bottom-4 left-4 right-4 px-4 py-2.5 rounded-[14px] bg-[#090a0f]/90 border border-white/15 backdrop-blur-md flex items-center justify-between gap-3">
                        <span className="text-[12px] font-medium text-white">
                          Click Detect Button → press any side button on any mouse (Logitech, Razer, Corsair)
                        </span>
                        <span className="text-[11px] font-mono text-[#7dd3fc] shrink-0">LIVE REBIND</span>
                      </div>
                    </div>

                    {/* STEP 04: Real Windows 11 Execution + Highlight + 10.7 ms Takeover */}
                    <div
                      className="absolute inset-0 transition-all duration-500 flex items-center justify-center p-4"
                      style={{
                        opacity: activeStep === 3 ? 1 : 0,
                        transform: `scale(${activeStep === 3 ? 1 : 0.97})`,
                        pointerEvents: activeStep === 3 ? 'auto' : 'none',
                      }}
                    >
                      <img
                        src="/opal/v4/v4_04_ledger_receipt.jpg"
                        alt="Opal acting natively on Windows 11 with Obsidian Cursor"
                        className="w-full h-full object-cover rounded-[12px]"
                      />
                      <div className="absolute bottom-4 left-4 right-4 px-4 py-2.5 rounded-[14px] bg-[#090a0f]/88 border border-white/15 backdrop-blur-md flex items-center justify-between gap-3">
                        <span className="text-[12px] font-medium text-white">
                          Speak naturally · Live Spotlight guides or clicks · Nudge mouse 12 px to stop
                        </span>
                        <span className="text-[11px] font-mono text-[#7dd3fc] shrink-0">10.7 MS YIELD</span>
                      </div>
                    </div>
                  </div>
                </div>
              </div>

              {/* MIDDLE: Vertical Millimeter Ruler */}
              <div
                className="hidden lg:flex flex-col items-start justify-between h-[62svh] w-7 shrink-0"
                aria-hidden="true"
              >
                {Array.from({ length: totalTicks }).map((_, idx) => {
                  const dist = Math.abs(idx - activeTickPos);
                  const mag = Math.max(0, 1 - dist / 4.5);
                  const w = 7 + mag * 15;
                  const alpha = 0.22 + mag * 0.78;
                  return (
                    <div
                      key={idx}
                      className="h-[1px]"
                      style={{
                        width: `${w}px`,
                        backgroundColor: `rgba(29,29,31,${alpha.toFixed(2)})`,
                      }}
                    />
                  );
                })}
              </div>

              {/* RIGHT: 4 Numbered Interactive Setup Steps (Click to jump + optional narration) */}
              <div className="relative w-full lg:w-[360px] shrink-0">
                <div className="flex flex-col gap-3">
                  {SETUP_STEPS.map((step, idx) => {
                    const isActive = activeStep === idx;
                    return (
                      <button
                        key={step.num}
                        type="button"
                        onClick={() => {
                          setManualStep(idx);
                          if (voiceoverOn) playStepAudio(idx);
                        }}
                        className={`text-left rounded-[16px] px-4 py-3 transition-all duration-300 cursor-pointer border ${
                          isActive
                            ? 'bg-white border-black/[0.08] shadow-[0_8px_28px_rgba(0,0,0,0.05)] opacity-100'
                            : 'bg-transparent border-transparent opacity-50 hover:opacity-85'
                        }`}
                      >
                        <div className="flex items-center justify-between mb-1">
                          <span
                            className={`inline-flex items-center justify-center px-2.5 py-0.5 rounded-full text-[11px] font-medium tabular border ${
                              isActive
                                ? 'bg-[#1d1d1f] text-white border-[#1d1d1f]'
                                : 'border-[#1d1d1f]/30 text-[#1d1d1f]'
                            }`}
                          >
                            {step.num}
                          </span>
                          {isActive && (
                            <span className="text-[11px] font-medium text-[#0284c7]">
                              {voiceoverOn && isSpeaking ? 'Speaking…' : 'Active step'}
                            </span>
                          )}
                        </div>
                        <h3 className="text-[clamp(1.18rem,1.65vw,1.48rem)] font-normal leading-[1.12] tracking-[-0.028em] text-[#1d1d1f] mb-1">
                          {step.title}
                        </h3>
                        <p className="text-[12.5px] leading-[1.42] text-[#6e6e73]">
                          {step.desc}
                        </p>
                      </button>
                    );
                  })}
                </div>
              </div>
            </div>
          </div>
        )}

        {/* FULLSCREEN LIQUID GLASS REFRACTION STAGE */}
        <div
          id="distort"
          className="absolute inset-0 w-full h-full z-40 bg-black"
          style={{
            clipPath: `inset(${((1 - distortWipe) * 50).toFixed(2)}% ${((1 - distortWipe) * 50).toFixed(2)}% round ${Math.round((1 - distortWipe) * 32)}px)`,
            visibility: distortVisible ? 'visible' : 'hidden',
            pointerEvents: distortWipe > 0.6 ? 'auto' : 'none',
          }}
        >
          <DistortShaderStage active={distortVisible} />
        </div>
      </div>
    </section>
  );
};
