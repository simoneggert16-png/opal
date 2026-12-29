import React, { useEffect, useRef, useState } from 'react';
import { OpalMark } from './OpalMark';

interface NotFoundPageProps {
  posterUrls: string[];
  onGoHome: () => void;
  onGoWorkflows: () => void;
  onOpenDownload: () => void;
}

const CARD_POSTER_INDICES = [0, 2, 4, 5, 7, 10] as const;

/**
 * Interactive 404 Page ("Coordinate out of bounds"):
 * - Live Dynamic Island tracking real-time normalized Win32 pointer coordinates [0.000, 0.000]
 * - Magnetic floating 3D Opal cards that orbit & repel smoothly from the cursor at 60 FPS
 * - Instant command rescue bar back to Overview, 9 Workflows & Film, or Verified 1-Line Install
 */
export const NotFoundPage: React.FC<NotFoundPageProps> = ({
  posterUrls,
  onGoHome,
  onGoWorkflows,
  onOpenDownload,
}) => {
  const stageRef = useRef<HTMLDivElement>(null);
  const cardRefs = useRef<(HTMLDivElement | null)[]>([]);
  const coordRef = useRef<HTMLSpanElement>(null);
  const [pingCount, setPingCount] = useState(0);

  useEffect(() => {
    const reducedMotion = window.matchMedia?.('(prefers-reduced-motion: reduce)').matches;
    const ptr = { x: 0.5, y: 0.5, tx: 0.5, ty: 0.5 };
    const onMove = (e: PointerEvent) => {
      ptr.tx = e.clientX / Math.max(1, window.innerWidth);
      ptr.ty = e.clientY / Math.max(1, window.innerHeight);
      if (reducedMotion && coordRef.current) {
        coordRef.current.textContent = `X: ${ptr.tx.toFixed(3)} · Y: ${ptr.ty.toFixed(3)}`;
      }
    };
    window.addEventListener('pointermove', onMove, { passive: true });

    const anchors = [
      { bx: -38, by: -24, rot: -11, s: 0.96 },
      { bx: 37, by: -26, rot: 9, s: 0.94 },
      { bx: -41, by: 23, rot: 8, s: 0.92 },
      { bx: 39, by: 24, rot: -9, s: 0.98 },
      { bx: -18, by: -33, rot: -5, s: 0.84 },
      { bx: 19, by: 33, rot: 6, s: 0.86 },
    ];

    if (reducedMotion) {
      anchors.forEach((a, idx) => {
        const el = cardRefs.current[idx];
        if (!el) return;
        el.style.transform = `translate3d(${a.bx}vw, ${a.by}vh, 0) rotate(${a.rot}deg) scale(${a.s})`;
      });
      return () => {
        window.removeEventListener('pointermove', onMove);
      };
    }

    let raf = 0;
    const start = performance.now();
    const tick = (now: number) => {
      if (document.hidden) {
        raf = 0;
        return;
      }
      raf = requestAnimationFrame(tick);
      const t = (now - start) * 0.001;
      ptr.x += (ptr.tx - ptr.x) * 0.09;
      ptr.y += (ptr.ty - ptr.y) * 0.09;

      if (coordRef.current) {
        coordRef.current.textContent = `X: ${ptr.x.toFixed(3)} · Y: ${ptr.y.toFixed(3)}`;
      }

      const dx = (ptr.x - 0.5) * 2;
      const dy = (ptr.y - 0.5) * 2;

      anchors.forEach((a, idx) => {
        const el = cardRefs.current[idx];
        if (!el) return;
        const floatX = Math.sin(t * 0.75 + idx * 1.1) * 1.6 - dx * (4.5 + idx * 0.7);
        const floatY = Math.cos(t * 0.65 + idx * 0.9) * 1.8 - dy * (4.0 + idx * 0.6);
        const tilt = a.rot + dx * 6.5 + Math.sin(t * 0.6 + idx) * 2.2;
        el.style.transform = `translate3d(${(a.bx + floatX).toFixed(2)}vw, ${(a.by + floatY).toFixed(2)}vh, 0) rotate(${tilt.toFixed(2)}deg) scale(${a.s})`;
      });
    };

    const onVisibility = () => {
      if (!document.hidden && raf === 0) {
        raf = requestAnimationFrame(tick);
      } else if (document.hidden && raf !== 0) {
        cancelAnimationFrame(raf);
        raf = 0;
      }
    };
    document.addEventListener('visibilitychange', onVisibility);
    raf = requestAnimationFrame(tick);

    return () => {
      if (raf !== 0) cancelAnimationFrame(raf);
      document.removeEventListener('visibilitychange', onVisibility);
      window.removeEventListener('pointermove', onMove);
    };
  }, []);

  const cards = CARD_POSTER_INDICES.map((idx) =>
    posterUrls.length > 0 ? posterUrls[idx % posterUrls.length] : ''
  );

  return (
    <section
      ref={stageRef}
      onClick={() => setPingCount((c) => c + 1)}
      className="relative w-full min-h-[100svh] pt-[100px] pb-16 px-6 flex flex-col items-center justify-center overflow-hidden bg-[#f5f5f7] select-none"
    >
      {/* Subtle architectural crosshair grid */}
      <div
        aria-hidden="true"
        className="pointer-events-none absolute inset-0 opacity-45"
        style={{
          backgroundImage:
            'linear-gradient(to right, rgba(29,29,31,0.05) 1px, transparent 1px), linear-gradient(to bottom, rgba(29,29,31,0.05) 1px, transparent 1px)',
          backgroundSize: '64px 64px',
        }}
      />

      {/* Floating Magnetic 3D Opal Cards around the 404 Monolith */}
      <div className="pointer-events-none absolute inset-0 flex items-center justify-center">
        {cards.map((url, idx) => (
          <div
            key={idx}
            ref={(node) => {
              cardRefs.current[idx] = node;
            }}
            className="hidden md:block absolute w-[156px] lg:w-[184px] aspect-[3/4] rounded-[16px] overflow-hidden bg-[#111216] shadow-[0_26px_60px_rgba(0,0,0,0.16)] border border-black/10 will-change-transform"
          >
            {url && <img src={url} alt="" className="w-full h-full object-cover" />}
          </div>
        ))}
      </div>

      {/* Live Smoked-Obsidian Dynamic Island Telemetry Pill */}
      <div
        onClick={(e) => e.stopPropagation()}
        className="relative z-20 mb-8 px-5 py-2.5 rounded-full bg-[#0b0c10] text-white shadow-[0_18px_45px_rgba(0,0,0,0.22)] border border-white/15 flex items-center gap-3.5"
      >
        <OpalMark size={22} inverted />
        <span className="text-[13px] font-medium tracking-tight">
          Opal · Route outside virtual desktop
        </span>
        <span className="w-px h-3.5 bg-white/20" />
        <span
          ref={coordRef}
          className="tabular text-[12px] font-mono text-white/75 hidden sm:inline"
        >
          X: 0.500 · Y: 0.500
        </span>
      </div>

      {/* Monumental 404 Typography */}
      <div
        onClick={(e) => e.stopPropagation()}
        className="relative z-20 text-center max-w-[780px] mx-auto"
      >
        <div className="text-[clamp(7.5rem,20vw,16.5rem)] font-normal leading-[0.84] tracking-[-0.06em] tabular text-[#1d1d1f]">
          404
        </div>

        <h1 className="mt-4 text-[clamp(2.0rem,3.8vw,3.3rem)] font-normal leading-[1.04] tracking-[-0.038em] text-[#1d1d1f]">
          Even at 0.0 px drift, this URL isn’t{' '}
          <span className="inline-flex items-baseline">
            <span>(</span>
            <span>here</span>
            <span>)</span>
          </span>
        </h1>

        <p className="mt-4 text-[14.5px] font-medium text-[#6e6e73] max-w-[500px] mx-auto leading-relaxed">
          Move your cursor to deflect the floating desktop cards — or tell Opal where to jump next.
          {pingCount > 0 && (
            <span className="ml-1.5 text-[#1d1d1f] tabular">
              · Ping #{pingCount} acknowledged (10.7 ms)
            </span>
          )}
        </p>

        {/* Interactive Rescue Command Pill Bar */}
        <div className="mt-9 inline-flex flex-wrap items-center justify-center gap-3 p-2 rounded-full bg-white shadow-[0_12px_38px_rgba(0,0,0,0.08)] border border-black/[0.06]">
          <button
            type="button"
            onClick={onGoHome}
            className="inline-flex items-center gap-2 px-5 py-3 rounded-full bg-[#1d1d1f] text-white text-[13.5px] font-medium hover:bg-black transition-colors cursor-pointer"
          >
            <span>Return to Overview</span>
            <span aria-hidden="true">→</span>
          </button>

          <button
            type="button"
            onClick={onGoWorkflows}
            className="inline-flex items-center gap-2 px-5 py-3 rounded-full bg-[#f5f5f7] text-[#1d1d1f] text-[13.5px] font-medium hover:bg-[#e5e5ea] transition-colors cursor-pointer"
          >
            <span>Explore 9 Workflows &amp; Film</span>
          </button>

          <button
            type="button"
            onClick={onOpenDownload}
            className="inline-flex items-center gap-2 px-5 py-3 rounded-full bg-white text-[#1d1d1f] text-[13.5px] font-medium border border-[#e5e5ea] hover:border-[#1d1d1f] transition-colors cursor-pointer"
          >
            <span>Install Opal ($0.00)</span>
          </button>
        </div>
      </div>
    </section>
  );
};
