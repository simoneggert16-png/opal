import React, { useEffect, useRef, useState } from 'react';
import { OpalMark } from './OpalMark';
import { DistortShaderStage } from './DistortShaderStage';

interface StudioToDistortSectionProps {
  posterUrls: string[];
}

const SWATCHES = [
  { id: 'obsidian', color: '#0d0e12', label: 'Smoked Obsidian' },
  { id: 'daylight', color: '#ede9e3', label: 'Daylight Studio' },
  { id: 'slate', color: '#1b2838', label: 'Midnight Slate' },
  { id: 'charcoal', color: '#202024', label: 'Graphite' },
];

const STEPS = [
  {
    num: '01',
    title: 'Run Opal-Setup.exe',
    desc: 'One self-contained Windows 11 download. No terminal, no Python env, no config file.',
  },
  {
    num: '02',
    title: 'Pick $0 Free or Voice',
    desc: 'Select $0.00 Free Local Mode (Ollama / MCP) or paste a Google AI Studio key in the 30-second popup.',
  },
  {
    num: '03',
    title: 'Tap your thumb button',
    desc: 'Press your rear mouse side button (XBUTTON1) to speak, interrupt mid-sentence, or control Spotify.',
  },
  {
    num: '04',
    title: 'Take over in 10.7 ms',
    desc: 'Move your mouse 12 px anytime and Opal hands hardware control straight back to you.',
  },
];

function clamp01(v: number) {
  return Math.max(0, Math.min(1, v));
}

function smoothstep(a: number, b: number, x: number) {
  const t = clamp01((x - a) / (b - a));
  return t * t * (3 - 2 * t);
}

export const StudioToDistortSection: React.FC<StudioToDistortSectionProps> = ({
  posterUrls,
}) => {
  const containerRef = useRef<HTMLDivElement>(null);
  const [progress, setProgress] = useState(0);
  const [manualSwatch, setManualSwatch] = useState<number | null>(null);

  const cardRefs = useRef<(HTMLImageElement | null)[]>([]);
  const timeRef = useRef<HTMLSpanElement>(null);
  const visibleRef = useRef(false);
  const multiShotRef = useRef(false);

  const showMultiShots = progress >= 0.56;
  multiShotRef.current = showMultiShots;

  useEffect(() => {
    const el = containerRef.current;
    if (!el) return;
    const io = new IntersectionObserver(
      ([entry]) => {
        visibleRef.current = entry.isIntersecting;
      },
      { rootMargin: '200px 0px' }
    );
    io.observe(el);

    let raf = 0;
    const start = performance.now();
    let lastTimeUpdate = 0;

    const loop = (now: number) => {
      raf = requestAnimationFrame(loop);
      if (!visibleRef.current) return;

      const t = (now - start) * 0.001;
      const isBloom = multiShotRef.current && Math.floor(t / 4.2) % 2 === 1;

      for (let idx = 0; idx < 6; idx++) {
        const img = cardRefs.current[idx];
        if (!img) continue;
        const phase = t * 0.52 + idx * 0.85;
        const spreadX = isBloom
          ? Math.cos(phase) * 28
          : (idx - 2.5) * 13 + Math.sin(phase) * 7;
        const spreadY = isBloom
          ? Math.sin(phase * 1.1) * 30
          : Math.cos(phase * 0.7) * 6 - 4;
        const rot = isBloom
          ? Math.sin(phase) * 16
          : (idx - 2.5) * 6.0 + Math.sin(phase) * 2.8;
        img.style.transform = `translate3d(${spreadX.toFixed(2)}%, ${spreadY.toFixed(2)}%, 0) rotate(${rot.toFixed(2)}deg)`;
      }

      if (now - lastTimeUpdate > 80 && timeRef.current) {
        lastTimeUpdate = now;
        const sec = (t * 0.75) % 14.7;
        timeRef.current.textContent = `${Math.floor(sec)
          .toString()
          .padStart(2, '0')}.${Math.floor((sec % 1) * 100)
          .toString()
          .padStart(2, '0')} ms`;
      }
    };
    raf = requestAnimationFrame(loop);

    return () => {
      cancelAnimationFrame(raf);
      io.disconnect();
    };
  }, []);

  useEffect(() => {
    let scheduled = false;
    const update = () => {
      scheduled = false;
      const el = containerRef.current;
      if (!el) return;
      const rect = el.getBoundingClientRect();
      const total = Math.max(1, el.offsetHeight - window.innerHeight);
      setProgress(clamp01(-rect.top / total));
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

  const studioPhase = clamp01(progress / 0.62);
  const activeStep = Math.min(3, Math.floor(studioPhase * 4));

  const autoSwatchIdx = progress < 0.30 ? 0 : progress < 0.42 ? 2 : 3;
  const swatchIdx = manualSwatch !== null ? manualSwatch : autoSwatchIdx;
  const activeCanvasBg = SWATCHES[swatchIdx].color;
  const isLightCanvas = swatchIdx === 1;

  const editorZoom = 1 + smoothstep(0.16, 0.40, progress) * 0.14;
  const stepsOpacity = 1 - smoothstep(0.545, 0.585, progress);
  const finishBeat = smoothstep(0.61, 0.66, progress) * (1 - smoothstep(0.75, 0.79, progress));
  const finishCharP = smoothstep(0.62, 0.72, progress);
  const editorFadeOut = 1 - smoothstep(0.76, 0.795, progress);
  const distortWipe = smoothstep(0.795, 0.845, progress);
  const distortVisible = distortWipe > 0.005;

  const showIslandPill = progress >= 0.12;
  const pillReveal = smoothstep(0.12, 0.22, progress);

  const totalTicks = 44;
  const activeTickPos = studioPhase * (totalTicks - 1);

  const islandStatusText =
    activeStep === 0
      ? 'Opal Setup · Ready in 30s'
      : activeStep === 1
        ? '$0.00 Free Local Mode · Active'
        : activeStep === 2
          ? 'Sorting 200 files in Downloads...'
          : 'Stopped · You moved the mouse (10.7 ms)';

  return (
    <section
      id="how-it-works"
      ref={containerRef}
      className="relative w-full"
      style={{ height: '380vh' }}
    >
      <div className="sticky top-0 h-[100svh] w-full overflow-hidden bg-[#f5f5f7]">
        {editorFadeOut > 0.01 && (
          <div
            className="absolute inset-0 flex items-center justify-center px-6 md:px-12"
            style={{
              opacity: editorFadeOut,
              pointerEvents: editorFadeOut > 0.5 ? 'auto' : 'none',
            }}
          >
            <div className="w-full max-w-[1340px] flex items-center gap-6 lg:gap-10">
              {/* LEFT: Sleek Native Windows 11 Desktop Window (Zero Tablet Bezel!) */}
              <div
                className="relative flex-1 min-w-0"
                style={{ perspective: '1500px', zIndex: 10 }}
              >
                <div
                  className="relative w-full aspect-[16/10] max-h-[74svh] rounded-[16px] bg-white border border-black/[0.10] flex flex-col overflow-hidden shadow-[0_24px_64px_rgba(0,0,0,0.12)] will-change-transform"
                  style={{
                    transform: `scale(${1 - finishBeat * 0.05})`,
                  }}
                >
                  <div
                    className="w-full h-full bg-white flex flex-col origin-center will-change-transform"
                    style={{
                      transform: `scale(${editorZoom * (1 - finishBeat * 0.14)})`,
                    }}
                  >
                    {/* Native Windows 11 Titlebar with Win32 Caption Controls */}
                    <div className="h-9 px-3 border-b border-[#ececf0] flex items-center justify-between text-[10px] text-[#6e6e73] shrink-0 bg-[#f9f9fb]">
                      <div className="flex items-center gap-2">
                        <OpalMark size={16} />
                        <span className="font-semibold text-[#1d1d1f] tracking-tight">opal</span>
                        <span className="text-[#c7c7cc]">/</span>
                        <span className="text-[#1d1d1f]/75">Windows 11 · PerMonitorV2</span>
                      </div>
                      <div className="hidden sm:flex items-center gap-1 bg-[#f0f0f4] p-0.5 rounded-full">
                        {['$0 Local', 'Voice 24kHz', 'MCP', 'VScreen'].map((r, rIdx) => (
                          <span
                            key={r}
                            className={`px-2 py-0.5 rounded-full text-[9px] font-medium ${
                              rIdx === (activeStep === 1 ? 0 : 1)
                                ? 'bg-white text-[#1d1d1f] shadow-xs'
                                : 'text-[#8e8e93]'
                            }`}
                          >
                            {r}
                          </span>
                        ))}
                        <span className="w-px h-3 bg-[#e5e5ea] mx-1" />
                        <span className="px-1.5 py-0.5 rounded-full bg-white text-[#1d1d1f] text-[9px] font-medium tabular shadow-xs">
                          60 FPS
                        </span>
                      </div>
                      <div className="flex items-center gap-3 text-[#6e6e73]">
                        <span className="px-2 py-0.5 rounded-full bg-[#1d1d1f] text-white text-[9px] font-medium tabular">
                          0.0 px drift
                        </span>
                        <div className="hidden sm:flex items-center gap-2.5 pl-1 text-[11px] leading-none select-none opacity-65" aria-hidden="true">
                          <span>─</span>
                          <span>□</span>
                          <span>×</span>
                        </div>
                      </div>
                    </div>

                    {/* 3-Column Opal Workbench */}
                    <div className="flex-1 min-h-0 flex">
                      {/* Left Everyday Tasks Sidebar */}
                      <div className="hidden md:flex w-[152px] border-r border-[#ececf0] p-2.5 flex-col gap-2 bg-[#fafafa] shrink-0">
                        <div className="flex items-center gap-1 text-[9px] bg-[#ededf0] p-0.5 rounded-md">
                          <span className="flex-1 text-center py-0.5 rounded bg-white text-[#1d1d1f] font-medium">Everyday</span>
                          <span className="flex-1 text-center py-0.5 text-[#8e8e93]">MCP</span>
                          <span className="flex-1 text-center py-0.5 text-[#8e8e93]">$0</span>
                        </div>
                        <div className="flex items-baseline justify-between">
                          <span className="text-[12px] font-medium text-[#1d1d1f]">Workflows</span>
                          <span className="text-[9px] text-[#8e8e93] tabular">10 live</span>
                        </div>
                        <div className="grid grid-cols-2 gap-1.5 mt-0.5">
                          {[
                            { name: 'Teach Mode', sub: 'Live overlay', img: posterUrls[2], active: activeStep === 0 },
                            { name: 'Auto-Fill', sub: '28 fields', img: posterUrls[4], active: activeStep === 1 },
                            { name: 'Downloads', sub: 'Sorted live', img: posterUrls[23], active: activeStep === 2 },
                            { name: '10.7 ms', sub: 'Takeover', img: posterUrls[22], active: activeStep === 3 },
                          ].map((item) => (
                            <div key={item.name} className="flex flex-col gap-0.5">
                              <div
                                className={`aspect-[3/4] rounded-[6px] overflow-hidden bg-black relative border ${
                                  item.active ? 'border-[#1d1d1f]' : 'border-transparent'
                                }`}
                              >
                                {item.img && (
                                  <img
                                    src={item.img}
                                    alt=""
                                    className="w-full h-full object-cover opacity-90"
                                  />
                                )}
                                {item.active && (
                                  <span className="absolute bottom-1 left-1 px-1 py-0.5 rounded bg-black/80 text-white text-[7px]">
                                    ✓ Live
                                  </span>
                                )}
                              </div>
                              <span className="text-[8px] font-medium text-[#1d1d1f] leading-tight">
                                {item.name}
                              </span>
                              <span className="text-[7px] text-[#8e8e93] leading-none">{item.sub}</span>
                            </div>
                          ))}
                        </div>
                      </div>

                      {/* Center Live Windows 11 Desktop Canvas + Top Dynamic Island */}
                      <div className="flex-1 min-w-0 flex flex-col bg-[#e9e9ee]">
                        <div className="flex-1 min-h-0 flex items-center justify-center p-3 md:p-4 overflow-hidden">
                          <div
                            className="relative w-full h-full rounded-[12px] overflow-hidden shadow-md flex items-center justify-center transition-colors duration-500"
                            style={{ backgroundColor: activeCanvasBg }}
                          >
                            {/* Live Smoked-Obsidian Dynamic Island Pill at top center */}
                            <div
                              className="absolute top-3 left-1/2 -translate-x-1/2 z-30 px-3.5 py-1.5 rounded-full bg-[#0b0c10]/95 border border-white/18 shadow-[0_10px_28px_rgba(0,0,0,0.45)] flex items-center gap-2 whitespace-nowrap"
                              style={{
                                opacity: showIslandPill ? 0.4 + pillReveal * 0.6 : 0.9,
                              }}
                            >
                              <span className="w-2 h-2 rounded-full bg-white animate-pulse" />
                              <span className="text-[10px] font-medium text-white tracking-tight">
                                {islandStatusText}
                              </span>
                            </div>

                            {/* 60 FPS GPU-animated fanned Opal workflow cards (disjoint slice 6..11 -> zero repetition!) */}
                            <div className="relative w-full h-full flex items-center justify-center pt-5">
                              {posterUrls.slice(6, 12).map((url, idx) => (
                                <img
                                  key={idx}
                                  ref={(node) => {
                                    cardRefs.current[idx] = node;
                                  }}
                                  src={url}
                                  alt=""
                                  className="absolute w-[34%] aspect-[3/4] object-cover shadow-xl rounded-[6px] will-change-transform"
                                  style={{ zIndex: idx + 1 }}
                                />
                              ))}
                            </div>

                            <div className="absolute inset-x-0 bottom-3 flex justify-center pointer-events-none z-20">
                              <span
                                className="px-3 py-1 rounded-full text-[10px] font-medium tracking-tight backdrop-blur-md"
                                style={{
                                  backgroundColor: isLightCanvas ? 'rgba(29,29,31,0.08)' : 'rgba(255,255,255,0.12)',
                                  color: isLightCanvas ? '#1d1d1f' : '#f5f5f7',
                                }}
                              >
                                Core engine: DeskDive Rust (@lymvista) · .NET 10 WPF
                              </span>
                            </div>
                          </div>
                        </div>

                        {/* Bottom Telemetry Strip */}
                        <div className="bg-white border-t border-[#ececf0] px-3 py-2 shrink-0">
                          <div className="flex items-center justify-between mb-1.5">
                            <div className="text-[9px] text-[#6e6e73] font-medium">XBUTTON1 · Alt+Space</div>
                            <div className="flex items-center gap-2 text-[9px] text-[#1d1d1f]">
                              <span className="w-5 h-5 rounded-full bg-[#1d1d1f] text-white flex items-center justify-center text-[8px]">
                                ●
                              </span>
                              <span ref={timeRef} className="tabular font-medium">
                                10.74 ms
                              </span>
                              <span className="tabular text-[#8e8e93]">/ 147 ms DWM</span>
                            </div>
                            <div className="text-[9px] text-[#1d1d1f] font-medium tabular">$0.00 Local</div>
                          </div>

                          <div className="flex items-center gap-1 h-7 relative">
                            {[
                              { label: 'Teach / Co-Pilot', dur: '3.1s', img: posterUrls[3] },
                              { label: '28-Field Form', dur: '4.0s', img: posterUrls[4] },
                              { label: 'CF_DIB Shot', dur: '147ms', img: posterUrls[17] },
                            ].map((clip) => (
                              <div
                                key={clip.label}
                                className="flex-1 h-full rounded-[6px] border border-[#1d1d1f] bg-[#161618] overflow-hidden flex items-center relative"
                              >
                                {clip.img && (
                                  <img src={clip.img} alt="" className="w-full h-full object-cover opacity-70" />
                                )}
                                <span className="absolute left-1.5 px-1.5 py-0.5 rounded-full bg-white text-[#1d1d1f] text-[7.5px] font-semibold">
                                  {clip.label}
                                </span>
                                <span className="absolute right-1.5 px-1 py-0.5 rounded-full bg-white/90 text-[#1d1d1f] text-[7px] font-medium tabular">
                                  {clip.dur}
                                </span>
                              </div>
                            ))}
                          </div>
                        </div>
                      </div>

                      {/* Right Native Engine Inspector */}
                      <div className="hidden lg:flex w-[172px] border-l border-[#ececf0] p-2.5 flex-col gap-2 bg-white text-[9px] shrink-0">
                        <div>
                          <div className="font-medium text-[#1d1d1f] text-[11px]">
                            Opal HUD <span className="text-[#8e8e93] text-[8px]">.NET 10</span>
                          </div>
                          <div className="text-[8px] text-[#6e6e73]">• Spring k=310, c=28 · 60 Hz</div>
                        </div>
                        <div className="text-[8px] font-medium text-[#8e8e93] tracking-wider uppercase pt-1 border-t border-[#f0f0f2]">
                          Operating Mode
                        </div>
                        <div className="flex items-center justify-between">
                          <span className="text-[#6e6e73]">Cost</span>
                          <div className="flex bg-[#f0f0f2] p-0.5 rounded text-[8px]">
                            <span className="px-1.5 py-0.5 bg-white rounded text-[#1d1d1f] font-medium shadow-2xs">$0 Free</span>
                            <span className="px-1.5 py-0.5 text-[#8e8e93]">BYOK</span>
                          </div>
                        </div>
                        {[
                          { label: 'App launch', val: '< 15 ms', pct: 92 },
                          { label: 'DWM capture', val: '147 ms', pct: 84 },
                          { label: 'Takeover', val: '10.7 ms', pct: 96 },
                          { label: 'DPI drift', val: '0.0 px', pct: 100 },
                          { label: 'Rust binary', val: '17 MB', pct: 78 },
                        ].map((row) => (
                          <div
                            key={row.label}
                            className="relative h-5 rounded-full bg-[#f5f5f7] border border-[#ececf0] px-2 flex items-center justify-between overflow-hidden"
                          >
                            <div className="absolute inset-y-0 left-0 bg-[#e8e8ed]/75" style={{ width: `${row.pct}%` }} />
                            <span className="relative z-10 text-[#6e6e73]">{row.label}</span>
                            <span className="relative z-10 tabular font-medium text-[#1d1d1f]">{row.val}</span>
                          </div>
                        ))}
                        <div className="text-[8px] font-medium text-[#8e8e93] tracking-wider uppercase pt-1 border-t border-[#f0f0f2]">
                          Everyday Guards
                        </div>
                        <div className="flex items-center justify-between">
                          <span className="text-[#6e6e73]">Room Shield</span>
                          <div className="w-6 h-3.5 rounded-full bg-[#1d1d1f] p-0.5 flex justify-end">
                            <div className="w-2.5 h-2.5 rounded-full bg-white" />
                          </div>
                        </div>
                        <div className="flex items-center justify-between">
                          <span className="text-[#6e6e73]">Game Hide</span>
                          <div className="w-6 h-3.5 rounded-full bg-[#1d1d1f] p-0.5 flex justify-end">
                            <div className="w-2.5 h-2.5 rounded-full bg-white" />
                          </div>
                        </div>
                      </div>
                    </div>
                  </div>
                </div>
              </div>

              {/* MIDDLE: Vertical Millimeter Ruler */}
              <div
                className="hidden md:flex flex-col items-start justify-between h-[64svh] w-7 shrink-0"
                style={{ opacity: stepsOpacity }}
                aria-hidden="true"
              >
                {Array.from({ length: totalTicks }).map((_, idx) => {
                  const dist = Math.abs(idx - activeTickPos);
                  const mag = Math.max(0, 1 - dist / 4.5);
                  const w = 7 + mag * 15;
                  const alpha = 0.25 + mag * 0.75;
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

              {/* RIGHT: 4 Numbered Steps (`01`..`04`) -> morphs into editorial statement */}
              <div className="relative w-[300px] lg:w-[360px] shrink-0">
                <div
                  className="flex flex-col gap-7 transition-opacity duration-150"
                  style={{
                    opacity: stepsOpacity,
                    visibility: stepsOpacity < 0.02 ? 'hidden' : 'visible',
                  }}
                >
                  {STEPS.map((step, idx) => {
                    const isActive = activeStep === idx;
                    return (
                      <div
                        key={step.num}
                        className="transition-opacity duration-300"
                        style={{ opacity: isActive ? 1 : 0.42 }}
                      >
                        <span className="inline-flex items-center justify-center px-2.5 py-0.5 rounded-full border border-[#1d1d1f]/35 text-[12px] font-medium tabular text-[#1d1d1f] mb-2.5">
                          {step.num}
                        </span>
                        <h3 className="text-[clamp(1.75rem,2.6vw,2.45rem)] font-normal leading-[1.06] tracking-[-0.03em] text-[#1d1d1f] mb-2">
                          {step.title}
                        </h3>
                        <p className="text-[14px] leading-[1.45] text-[#6e6e73] max-w-[295px]">
                          {step.desc}
                        </p>

                        {idx === 2 && (
                          <div className="flex items-center gap-2.5 mt-4">
                            {SWATCHES.map((sw, sIdx) => {
                              const selected = swatchIdx === sIdx;
                              return (
                                <button
                                  key={sw.id}
                                  type="button"
                                  aria-label={`Set desktop backdrop to ${sw.label}`}
                                  onClick={() => setManualSwatch(sIdx)}
                                  className={`w-8 h-8 rounded-full transition-transform duration-200 cursor-pointer flex items-center justify-center ${
                                    selected
                                      ? 'ring-[1.5px] ring-[#1d1d1f] ring-offset-2 ring-offset-[#f5f5f7] scale-105'
                                      : 'hover:scale-105'
                                  }`}
                                  style={{
                                    backgroundColor: sw.color,
                                    border: sw.id === 'daylight' ? '1px solid rgba(29,29,31,0.14)' : 'none',
                                  }}
                                />
                              );
                            })}
                          </div>
                        )}
                      </div>
                    );
                  })}
                </div>

                {finishBeat > 0.01 && (
                  <div
                    className="pointer-events-none absolute inset-0 flex flex-col justify-between py-6"
                    style={{ opacity: finishBeat }}
                  >
                    <div className="text-[clamp(1.75rem,2.4vw,2.3rem)] font-normal leading-[1.12] tracking-[-0.03em] text-[#1d1d1f]">
                      <span className="inline-flex items-baseline gap-2">
                        <span>→</span>
                        <span>Built for</span>
                      </span>
                      <div className="pl-7" style={{ opacity: smoothstep(0.15, 0.55, finishCharP) }}>
                        everyday
                        <br />
                        chores
                      </div>
                    </div>

                    <div
                      className="text-right text-[clamp(1.75rem,2.4vw,2.3rem)] font-normal leading-[1.12] tracking-[-0.03em] text-[#1d1d1f]"
                      style={{ opacity: smoothstep(0.45, 0.9, finishCharP) }}
                    >
                      open
                      <br />
                      source for
                      <br />
                      <span className="text-[#1d1d1f]">(everyone)</span>
                    </div>
                  </div>
                )}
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
