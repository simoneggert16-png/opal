import React, { useCallback, useEffect, useRef, useState } from 'react';
import Lenis from 'lenis';
import { OpalMark } from './components/OpalMark';
import { PremotioStoryCanvas } from './components/PremotioStoryCanvas';
import { StudioToDistortSection } from './components/StudioToDistortSection';
import { OpusCinemaSection } from './components/OpusCinemaSection';
import { EveryDeviceSection } from './components/EveryDeviceSection';
import { McpStudioSection } from './components/McpStudioSection';
import { FinalOrbitCta } from './components/FinalOrbitCta';
import { NotFoundPage } from './components/NotFoundPage';
import {
  ArchitecturePage,
  OpalRoute,
  PricingPage,
  SetupAndCreditsPage,
  WorkflowsPage,
} from './components/SubPages';
import { getDownloadUrls, OPAL_APPLICATIONS, OpalArch } from './data/opalFilms';
import { claimMedia, releaseMedia, stopAllMedia } from './mediaBus';
import { getPosterDataUrls } from './posterTextures';

interface LibraryShowcaseItem {
  label: string;
  eyebrow: string;
  headline: string;
  desc: string;
  spokenPrompt: string;
  promptAudio: string;
  metric: string;
  image: string;
  isPortrait?: boolean;
}

/**
 * 1:1 STRICTLY SCROLL-SYNCED CATEGORIES (ZERO MISMATCH!)
 * Mapped inside the full-opacity Act 3 plateau [0.44, 0.78] so every category click
 * lands cleanly inside full visibility with active pointer events.
 */
const LIBRARY_SHOWCASE: LibraryShowcaseItem[] = [
  {
    label: 'Whisper Flow',
    eyebrow: 'BUILT-IN OFFLINE SPEECH ENGINE · FREE WISPR FLOW ALTERNATIVE',
    headline: 'Speak into any Windows app for $0.',
    desc: 'Built-in local faster-whisper engine with Smart AI Cleanup, Swiss German → High German, custom dictionary, snippets, and opt-in voice text editing.',
    spokenPrompt: 'Hey Opal, dictate this follow-up email in clean English and strip out my filler words.',
    promptAudio: '/audio/prompt_whisper.mp3',
    metric: '100% Offline · Ctrl+Shift+D',
    image: '/opal/v4/v4_02_flow_studio.jpg',
  },
  {
    label: 'Live Spotlight',
    eyebrow: 'NATIVE HIGHLIGHT_ON_SCREEN · ZERO HALLUCINATION',
    headline: 'Shows the exact button live on your screen.',
    desc: 'Ask where to click in Excel, Blender, Photoshop, or any browser — Opal draws a pulsing monochrome Spotlight Box directly over the control in < 2 ms.',
    spokenPrompt: 'Hey Opal, show me on screen where I can post an update and highlight the exact button.',
    promptAudio: '/audio/prompt_coach.mp3',
    metric: '< 2 ms Overlay · Click-Through',
    image: '/opal/v4/v4_10_excel_live.jpg',
  },
  {
    label: 'Auto-Fill',
    eyebrow: 'LOCAL PDF RECEIPTS -> MULTI-FIELD PORTALS',
    headline: 'Fills 28 fields and pauses before Submit.',
    desc: 'Reads local PDFs and invoices side-by-side, enters every reimbursement or tax field with 0.0 px drift, and waits safely for your final confirmation.',
    spokenPrompt: 'Fill out this expense reimbursement from my Zurich receipt and pause right before submit.',
    promptAudio: '/audio/prompt_receipt.mp3',
    metric: '0.0 px Drift · Safety Gate',
    image: '/opal/v4/v4_04_ledger_receipt.jpg',
  },
  {
    label: 'Virtual Screen',
    eyebrow: 'WIN32 CREATEDESKTOPW · ISOLATED 1920×1080 DISPLAY',
    headline: 'Keep your mouse & monitor 100% free.',
    desc: 'Toggle Virtual Screen right in the Dynamic Island. Opal executes background workflows at 10× batch speed while you work undisturbed — Peek Live or Bring Here anytime.',
    spokenPrompt: 'Move this background task to your Virtual Screen so I can keep using my mouse and monitor.',
    promptAudio: '/audio/prompt_vscreen.mp3',
    metric: '0 Cursor Steal · 10× Batch',
    image: '/opal/v4/v4_04_ledger_receipt.jpg',
  },
  {
    label: 'File & Sheets',
    eyebrow: 'REAL WINDOWS 11 EXPLORER & EXCEL AUTOMATION',
    headline: 'Sorts folders & builds charts locally.',
    desc: 'Drags scattered invoice PDFs into your Invoices/ folder inside real File Explorer and enters locale-safe formulas + charts in Excel — zero cloud uploads.',
    spokenPrompt: 'Clean up my messy Downloads folder and move every invoice PDF straight into Finance.',
    promptAudio: '/audio/prompt_explorer.mp3',
    metric: '0 Cloud Uploads · Native Win32',
    image: '/opal/v4/v4_05_explorer_sort.jpg',
  },
  {
    label: 'Agent Hands',
    eyebrow: 'CLAUDE CODE · CODEX · ANTIGRAVITY · CURSOR',
    headline: 'Physical Windows 11 hands via local MCP.',
    desc: 'Local Rust deskdive mcp exposes 7 scene-fenced Win32 tools over stdio so coding agents can inspect builds, click native apps, and visually verify UIs at $0.',
    spokenPrompt: 'Delegate headlessly to local coding agents with zero extra terminal windows.',
    promptAudio: '/audio/setup_04.mp3',
    metric: 'Local stdio · CREATE_NO_WINDOW',
    image: '/opal/v4/v4_07_expanded_hud.jpg',
  },
  {
    label: '$0 & Security',
    eyebrow: 'ANY MOUSE · CUSTOM HOTKEYS · DPAPI · X64 / ARM64 / X86',
    headline: '23.9 MB RAM. Bombproof local security.',
    desc: 'Auto-detects any mouse button (Logitech, Razer, Corsair, generic), rebinds all hotkeys live, encrypts API keys via Windows DPAPI, opens 0 ports, and runs natively on x64, ARM64 & x86.',
    spokenPrompt: 'Click Detect Button and press any side button on any mouse — live, with zero restart.',
    promptAudio: '/audio/setup_03.mp3',
    metric: '23.9 MB RAM · 0 Open Ports',
    image: '/opal/v4/flow_studio_controls.png',
    isPortrait: true,
  },
];

const START_HEADLINE_LINES = ['Speak it,', 'highlight it,', 'or let Opal do it'];
const INSTALL_PS1 = 'irm https://opalbridge.ch/install.ps1 | iex';

const ACT3_START = 0.44;
const ACT3_SPAN = 0.34; // plateau [0.44, 0.78] where libraryOpacity === 1.0

const ROUTE_TITLES: Record<OpalRoute, string> = {
  overview: 'Opal — Native Windows 11 Dynamic Island, Software Coach & AI Hands',
  workflows: 'Demos & Offline Whisper Flow — Opal for Windows 11',
  architecture: 'Architecture & DPAPI Security — Opal for Windows 11',
  pricing: '100% Free & Open Source — Opal for Windows 11',
  docs: 'Verified Setup & MCP Config — Opal for Windows 11',
  notfound: '404 — Route Outside Virtual Desktop · Opal',
};

const APP_PREVIEW_MEDIA_ID = 'app-spoken-preview';

function clamp01(v: number) {
  return Math.max(0, Math.min(1, v));
}

function smoothstep(a: number, b: number, x: number) {
  const t = clamp01((x - a) / (b - a));
  return t * t * (3 - 2 * t);
}

function pathToRoute(pathname: string): OpalRoute {
  const clean = pathname.replace(/\/+$/, '').toLowerCase();
  if (clean === '' || clean === '/' || clean === '/index.html') return 'overview';
  if (clean === '/workflows' || clean === '/demos') return 'workflows';
  if (clean === '/architecture') return 'architecture';
  if (clean === '/pricing') return 'pricing';
  if (clean === '/docs' || clean === '/setup') return 'docs';
  return 'notfound';
}

function routeToPath(route: OpalRoute): string {
  if (route === 'overview') return '/';
  if (route === 'notfound') return '/404';
  return `/${route}`;
}

const RollLink: React.FC<{
  href: string;
  children: string;
  className?: string;
  active?: boolean;
  target?: string;
  rel?: string;
  onClick?: (e: React.MouseEvent<HTMLAnchorElement>) => void;
}> = ({ href, children, className = '', active = false, target, rel, onClick }) => (
  <a
    href={href}
    target={target}
    rel={rel}
    onClick={onClick}
    className={`pm-roll-link ${
      active ? 'text-[#1d1d1f] font-semibold' : 'text-[#6e6e73] hover:text-[#1d1d1f]'
    } ${className}`}
  >
    <span>
      <span>{children}</span>
      <span aria-hidden="true">{children}</span>
    </span>
  </a>
);

interface StoryRunwaySectionProps {
  lenisRef: React.MutableRefObject<Lenis | null>;
  playingControlKey: string | null;
  onPlaySpokenPreview: (controlKey: string, src: string) => void;
  onOpenDownload: () => void;
}

/**
 * Isolated 660vh sticky choreography runway so 60 FPS scroll progress updates (`storyP`)
 * stay completely localized here and NEVER re-render downstream sections or the footer.
 */
const StoryRunwaySection = React.memo<StoryRunwaySectionProps>(
  ({ lenisRef, playingControlKey, onPlaySpokenPreview, onOpenDownload }) => {
    const storyRunwayRef = useRef<HTMLDivElement>(null);
    const storyProgressRef = useRef(0);
    const [storyP, setStoryP] = useState(0);
    const [activeLibraryIdx, setActiveLibraryIdx] = useState(0);

    useEffect(() => {
      let scheduled = false;
      const updateStory = () => {
        scheduled = false;
        const el = storyRunwayRef.current;
        if (!el) return;
        const rect = el.getBoundingClientRect();
        const scrollable = Math.max(1, el.offsetHeight - window.innerHeight);
        const p = clamp01(-rect.top / scrollable);
        storyProgressRef.current = p;
        setStoryP(p);
        const libIdx = Math.round(
          clamp01((p - ACT3_START) / ACT3_SPAN) * (LIBRARY_SHOWCASE.length - 1)
        );
        setActiveLibraryIdx(libIdx);
      };
      const onScroll = () => {
        if (!scheduled) {
          scheduled = true;
          requestAnimationFrame(updateStory);
        }
      };
      updateStory();
      window.addEventListener('scroll', onScroll, { passive: true });
      window.addEventListener('resize', onScroll);
      return () => {
        window.removeEventListener('scroll', onScroll);
        window.removeEventListener('resize', onScroll);
      };
    }, []);

    const scrollToStoryFraction = (fraction: number) => {
      const el = storyRunwayRef.current;
      if (!el) return;
      const top = el.offsetTop + fraction * (el.offsetHeight - window.innerHeight);
      if (lenisRef.current) {
        lenisRef.current.scrollTo(top, { immediate: false });
      } else {
        window.scrollTo({ top, behavior: 'smooth' });
      }
    };

    const heroOpacity = 1 - smoothstep(0.03, 0.11, storyP);
    const startGoodOpacity =
      smoothstep(0.12, 0.17, storyP) * (1 - smoothstep(0.34, 0.39, storyP));
    const startGoodCharProgress = smoothstep(0.13, 0.25, storyP);
    const libraryOpacity =
      smoothstep(0.39, 0.43, storyP) * (1 - smoothstep(0.79, 0.84, storyP));
    const shortcutOpacity = smoothstep(0.83, 0.88, storyP);
    const shortcutSweep = clamp01((storyP - 0.84) / 0.16);

    const maxLibIdx = LIBRARY_SHOWCASE.length - 1;
    const libFloat = clamp01((storyP - ACT3_START) / ACT3_SPAN) * maxLibIdx;
    const totalLibTicks = 48;
    const activeLibTickPos = (libFloat / maxLibIdx) * (totalLibTicks - 1);
    const activeShowcase = LIBRARY_SHOWCASE[activeLibraryIdx] || LIBRARY_SHOWCASE[0];
    const showcaseControlKey = `showcase:${activeShowcase.label}`;

    return (
      <section
        id="top"
        ref={storyRunwayRef}
        className="relative w-full"
        style={{ height: '660vh' }}
      >
        <div className="sticky top-0 h-[100svh] w-full overflow-hidden bg-[#f5f5f7]">
          {/* Fade & pause 3D WebGL Canvas during Act 3 so zero mismatched cards overlap or waste GPU */}
          <div
            className="absolute inset-0 transition-opacity duration-200"
            style={{ opacity: clamp01(1 - libraryOpacity * 1.35) }}
          >
            <PremotioStoryCanvas
              progressRef={storyProgressRef}
              introActive
              paused={libraryOpacity >= 0.74}
            />
          </div>

          {/* ACT 0: Hero */}
          <div
            aria-hidden={heroOpacity < 0.01}
            className="pointer-events-none absolute inset-0 z-10 text-[#1d1d1f] px-5 sm:px-6 md:px-14 pt-[88px] sm:pt-[92px] pb-6 sm:pb-8 md:pb-10 flex flex-col justify-between"
            style={{
              opacity: heroOpacity,
              visibility: heroOpacity < 0.01 ? 'hidden' : 'visible',
            }}
          >
            <div className="flex flex-col sm:flex-row sm:items-start sm:justify-between gap-3 sm:gap-4">
              <h1 className="text-[clamp(2.45rem,6.8vw,6.4rem)] font-normal leading-[0.94] tracking-[-0.045em]">
                Your Windows
                <br />
                PC
              </h1>

              <div className="sm:text-right text-[clamp(2.45rem,6.8vw,6.4rem)] font-normal leading-[0.94] tracking-[-0.045em]">
                Now make
                <br />
                it{' '}
                <span className="inline-flex items-baseline">
                  <span>(</span>
                  <span className="pm-bracket-marquee">
                    <span className="pm-bracket-track">
                      <span className="pm-bracket-word">work</span>
                      <span className="pm-bracket-word" aria-hidden="true">work</span>
                      <span className="pm-bracket-word" aria-hidden="true">work</span>
                      <span className="pm-bracket-word" aria-hidden="true">work</span>
                    </span>
                  </span>
                  <span>)</span>
                </span>
              </div>
            </div>

            <div className="w-full max-w-[1320px] mx-auto">
              <div className="flex flex-col gap-1.5 md:hidden bg-[#f5f5f7]/88 backdrop-blur-md rounded-2xl p-3.5 border border-black/[0.06]">
                <p className="text-[12.5px] font-medium leading-[1.35]">
                  Built-in offline Whisper Flow dictation ($0 Wispr Flow alternative) + live Spotlight
                </p>
                <p className="text-[12.5px] font-medium leading-[1.35] text-[#515154]">
                  23.9 MB RAM · DPAPI encrypted · Win x64 / ARM64 / x86 · Local MCP
                </p>
              </div>
              <div className="hidden md:block relative h-[132px] w-full">
                <p className="absolute left-[16%] top-0 max-w-[270px] text-[13.5px] font-medium leading-[1.38]">
                  Built-in offline Whisper Flow dictation ($0 Wispr Flow alternative) + live screen Spotlight
                </p>
                <p className="absolute left-[43%] top-[50px] max-w-[260px] text-[13.5px] font-medium leading-[1.38]">
                  Gives Claude Code, Codex &amp; Antigravity physical Windows 11 hands via local MCP
                </p>
                <p className="absolute left-[68%] top-[98px] max-w-[260px] text-[13.5px] font-medium leading-[1.38]">
                  23.9 MB RAM · DPAPI encrypted · Win x64 / ARM64 / x86
                </p>
              </div>
            </div>
          </div>

          {/* ACT 2: Right-50% Headline with < md translucent scrim */}
          <div
            aria-hidden={startGoodOpacity < 0.01}
            className="absolute inset-y-0 right-0 w-full md:w-1/2 z-20 flex items-center px-6 sm:px-8 md:px-16 lg:px-20 bg-[#f5f5f7]/85 backdrop-blur-sm md:bg-transparent md:backdrop-blur-none"
            style={{
              opacity: startGoodOpacity,
              visibility: startGoodOpacity < 0.01 ? 'hidden' : 'visible',
              pointerEvents: startGoodOpacity > 0.4 ? 'auto' : 'none',
            }}
          >
            <div className="max-w-[510px] w-full">
              <h2
                aria-label={START_HEADLINE_LINES.join(' ')}
                className="text-[clamp(2.7rem,5.8vw,5.4rem)] font-normal leading-[0.94] tracking-[-0.045em] text-[#1d1d1f]"
              >
                {(() => {
                  const full = START_HEADLINE_LINES.join('\n');
                  let runningIdx = 0;
                  return START_HEADLINE_LINES.map((line, lIdx) => (
                    <span key={lIdx} className="block" aria-hidden="true">
                      {line.split('').map((ch, cIdx) => {
                        const charFrac = runningIdx / Math.max(1, full.length);
                        runningIdx += 1;
                        const alpha = clamp01((startGoodCharProgress - charFrac * 0.72) / 0.28);
                        return (
                          <span
                            key={cIdx}
                            aria-hidden="true"
                            style={{
                              opacity: alpha,
                              transform: `translateY(${(1 - alpha) * 8}px)`,
                              display: 'inline-block',
                              whiteSpace: ch === ' ' ? 'pre' : 'normal',
                            }}
                          >
                            {ch}
                          </span>
                        );
                      })}
                    </span>
                  ));
                })()}
              </h2>

              <div className="mt-9 grid grid-cols-1 sm:grid-cols-2 gap-6">
                <p
                  className="text-[13.5px] font-medium leading-[1.42] text-[#1d1d1f]"
                  style={{ opacity: smoothstep(0.16, 0.22, storyP) }}
                >
                  Dictate into any Windows app 100% offline with built-in Opal Flow Whisper — or ask Opal to highlight exact buttons live on screen.
                </p>
                <p
                  className="text-[13.5px] font-medium leading-[1.42] text-[#515154] sm:translate-y-7"
                  style={{ opacity: smoothstep(0.18, 0.24, storyP) }}
                >
                  Auto-detect any mouse button, run tasks on an isolated Virtual Screen, and keep secrets locked with Windows DPAPI.
                </p>
              </div>

              <div
                className="mt-11 flex flex-wrap gap-3"
                style={{ opacity: smoothstep(0.20, 0.26, storyP) }}
              >
                <button
                  type="button"
                  onClick={onOpenDownload}
                  className="inline-flex items-center gap-2.5 px-6 py-3.5 rounded-full bg-[#1d1d1f] text-white text-[14px] font-medium hover:bg-black transition-colors cursor-pointer"
                >
                  <span>Install Opal v2.0 (Free)</span>
                  <span aria-hidden="true">→</span>
                </button>
              </div>
            </div>
          </div>

          {/* ACT 3: STRICT 1:1 SCROLL-SYNCED CATEGORY RULER (LEFT) + MATCHING REAL WINDOWS 11 STAGE (RIGHT) */}
          <div
            id="capabilities"
            aria-hidden={libraryOpacity < 0.01}
            className="absolute inset-0 z-20 flex items-center px-5 sm:px-6 md:px-14 pt-16 sm:pt-14 pb-4"
            style={{
              opacity: libraryOpacity,
              visibility: libraryOpacity < 0.01 ? 'hidden' : 'visible',
              pointerEvents: libraryOpacity > 0.4 ? 'auto' : 'none',
            }}
          >
            <div className="max-w-[1340px] mx-auto w-full grid grid-cols-1 lg:grid-cols-12 gap-4 sm:gap-6 lg:gap-10 items-center">
              {/* Mobile/Tablet (< lg): Compact horizontal scrollable pill strip so zero vertical clipping occurs */}
              <div
                className="flex lg:hidden items-center gap-1.5 overflow-x-auto pb-1 -mx-1 px-1"
                role="tablist"
                aria-label="Opal capabilities"
              >
                {LIBRARY_SHOWCASE.map((item, idx) => {
                  const isActive = activeLibraryIdx === idx;
                  return (
                    <button
                      key={item.label}
                      type="button"
                      role="tab"
                      aria-selected={isActive}
                      onClick={() => scrollToStoryFraction(ACT3_START + (idx / maxLibIdx) * ACT3_SPAN)}
                      className={`px-3.5 py-2 rounded-full text-[12.5px] font-medium whitespace-nowrap shrink-0 transition-colors cursor-pointer border ${
                        isActive
                          ? 'bg-[#1d1d1f] text-white border-[#1d1d1f]'
                          : 'bg-white text-[#515154] border-black/10 hover:text-[#1d1d1f]'
                      }`}
                    >
                      {item.label}
                    </button>
                  );
                })}
              </div>

              {/* Desktop (lg+): Millimeter Tick Ruler + 7 Categories */}
              <div className="hidden lg:flex lg:col-span-5 items-center gap-7">
                <div
                  className="flex flex-col items-start justify-between h-[62svh] w-7 shrink-0"
                  aria-hidden="true"
                >
                  {Array.from({ length: totalLibTicks }).map((_, idx) => {
                    const dist = Math.abs(idx - activeLibTickPos);
                    const mag = Math.max(0, 1 - dist / 4.8);
                    const widthPx = 7 + mag * 15;
                    const alpha = 0.20 + mag * 0.80;
                    return (
                      <div
                        key={idx}
                        className="h-[1px]"
                        style={{
                          width: `${widthPx}px`,
                          backgroundColor: `rgba(29,29,31,${alpha.toFixed(2)})`,
                        }}
                      />
                    );
                  })}
                </div>

                <ul className="flex flex-col justify-between gap-1.5">
                  {LIBRARY_SHOWCASE.map((item, idx) => {
                    const isActive = activeLibraryIdx === idx;
                    return (
                      <li key={item.label}>
                        <button
                          type="button"
                          aria-pressed={isActive}
                          onClick={() =>
                            scrollToStoryFraction(ACT3_START + (idx / maxLibIdx) * ACT3_SPAN)
                          }
                          className={`flex items-center gap-3 text-left text-[clamp(2.2rem,4.0vw,3.8rem)] font-normal leading-[1.04] tracking-[-0.04em] transition-all duration-300 cursor-pointer ${
                            isActive
                              ? 'text-[#1d1d1f] translate-x-1'
                              : 'text-[#6e6e73] hover:text-[#1d1d1f]'
                          }`}
                        >
                          <span
                            aria-hidden="true"
                            className="inline-block overflow-hidden transition-all duration-300 text-[#0369a1]"
                            style={{
                              width: isActive ? '0.85em' : '0em',
                              opacity: isActive ? 1 : 0,
                            }}
                          >
                            →
                          </span>
                          <span>{item.label}</span>
                        </button>
                      </li>
                    );
                  })}
                </ul>
              </div>

              {/* Right: 100% Matched Real Windows 11 Visual Showcase Card */}
              <div className="lg:col-span-7">
                <div className="rounded-[24px] bg-[#090a0f] text-white border border-black/15 shadow-[0_28px_72px_rgba(0,0,0,0.18)] overflow-hidden">
                  <div className="px-4 sm:px-5 py-3 sm:py-3.5 border-b border-white/10 flex items-center justify-between gap-3">
                    <div className="flex items-center gap-2.5 min-w-0">
                      <span className="w-2 h-2 rounded-full bg-[#38bdf8] shrink-0" />
                      <span className="text-[10.5px] sm:text-[11px] font-mono uppercase tracking-[0.06em] text-white/75 truncate">
                        {activeShowcase.eyebrow}
                      </span>
                    </div>
                    <span className="px-2.5 py-0.5 rounded-full bg-white/10 text-[10.5px] sm:text-[11px] font-mono text-[#7dd3fc] shrink-0">
                      {activeShowcase.metric}
                    </span>
                  </div>

                  <div className="relative aspect-[16/9] w-full bg-[#06070b] overflow-hidden flex items-center justify-center">
                    <img
                      key={activeShowcase.image}
                      src={activeShowcase.image}
                      alt={activeShowcase.headline}
                      className={`w-full h-full transition-all duration-500 ${
                        activeShowcase.isPortrait ? 'object-contain p-3 bg-[#090a0f]' : 'object-cover'
                      }`}
                    />
                    {/* Spoken Prompt Pill Bar pinned cleanly on bottom */}
                    <div className="absolute bottom-2.5 sm:bottom-3 left-2.5 sm:left-3 right-2.5 sm:right-3 px-3.5 sm:px-4 py-2 sm:py-2.5 rounded-[14px] bg-[#090a0f]/90 border border-white/16 backdrop-blur-md flex items-center justify-between gap-3">
                      <span className="text-[11.5px] sm:text-[12px] text-white/92 truncate">
                        “{activeShowcase.spokenPrompt}”
                      </span>
                      <button
                        type="button"
                        aria-pressed={playingControlKey === showcaseControlKey}
                        onClick={() =>
                          onPlaySpokenPreview(showcaseControlKey, activeShowcase.promptAudio)
                        }
                        className="px-3 py-1 rounded-full bg-white text-[#090a0f] text-[11px] font-semibold hover:bg-white/90 transition-colors cursor-pointer shrink-0"
                      >
                        {playingControlKey === showcaseControlKey ? '■ Stop' : '▶ Hear Prompt'}
                      </button>
                    </div>
                  </div>

                  <div className="p-4 sm:p-5 md:p-6 flex flex-col sm:flex-row sm:items-center justify-between gap-4">
                    <div>
                      <h3 className="text-[19px] sm:text-[22px] font-normal tracking-[-0.025em] text-white">
                        {activeShowcase.headline}
                      </h3>
                      <p className="mt-1 text-[12.5px] sm:text-[13px] leading-[1.48] text-white/70 max-w-[540px]">
                        {activeShowcase.desc}
                      </p>
                    </div>
                  </div>
                </div>
              </div>
            </div>
          </div>

          {/* ACT 4: Sweeping Manifesto */}
          <div
            aria-hidden={shortcutOpacity < 0.01}
            className="pointer-events-none absolute inset-0 pt-16 z-20 flex items-center overflow-hidden text-[#1d1d1f]"
            style={{
              opacity: shortcutOpacity,
              visibility: shortcutOpacity < 0.01 ? 'hidden' : 'visible',
            }}
          >
            <div
              className="whitespace-nowrap text-[clamp(3.6rem,8.0vw,7.8rem)] font-normal leading-none tracking-[-0.045em] will-change-transform"
              style={{
                transform: `translate3d(${42 - shortcutSweep * 112}vw, 0vh, 0)`,
              }}
            >
              Dictate offline. Highlight live. Give every AI agent (hands).
            </div>
          </div>
        </div>
      </section>
    );
  }
);

StoryRunwaySection.displayName = 'StoryRunwaySection';

export function App() {
  const [route, setRoute] = useState<OpalRoute>(() =>
    typeof window !== 'undefined' ? pathToRoute(window.location.pathname) : 'overview'
  );
  const [posterUrls, setPosterUrls] = useState<string[]>([]);
  const [mobileMenuOpen, setMobileMenuOpen] = useState(false);

  const promptAudioRef = useRef<HTMLAudioElement | null>(null);
  const [playingControlKey, setPlayingControlKey] = useState<string | null>(null);

  const [downloadModalOpen, setDownloadModalOpen] = useState(false);
  const [modalMode, setModalMode] = useState<'free' | 'voice'>('free');
  const [modalArch, setModalArch] = useState<OpalArch>('x64');
  const [copiedPs1, setCopiedPs1] = useState(false);
  const [copyPs1Failed, setCopyPs1Failed] = useState(false);
  const copyTimerRef = useRef<number | null>(null);

  const lenisRef = useRef<Lenis | null>(null);

  const stopPromptAudio = useCallback(() => {
    if (promptAudioRef.current) {
      promptAudioRef.current.onended = null;
      promptAudioRef.current.onerror = null;
      promptAudioRef.current.pause();
    }
    releaseMedia(APP_PREVIEW_MEDIA_ID);
    setPlayingControlKey(null);
  }, []);

  const playSpokenPreview = useCallback(
    (controlKey: string, src: string) => {
      try {
        if (!promptAudioRef.current) promptAudioRef.current = new Audio();
        const a = promptAudioRef.current;
        if (playingControlKey === controlKey && !a.paused) {
          stopPromptAudio();
          return;
        }
        a.pause();
        a.src = src;
        a.onended = () => {
          setPlayingControlKey(null);
          releaseMedia(APP_PREVIEW_MEDIA_ID);
        };
        a.onerror = () => {
          setPlayingControlKey(null);
          releaseMedia(APP_PREVIEW_MEDIA_ID);
        };
        claimMedia(APP_PREVIEW_MEDIA_ID, () => {
          a.pause();
          setPlayingControlKey(null);
        });
        setPlayingControlKey(controlKey);
        a.play().catch(() => {
          setPlayingControlKey(null);
          releaseMedia(APP_PREVIEW_MEDIA_ID);
        });
      } catch {
        setPlayingControlKey(null);
        releaseMedia(APP_PREVIEW_MEDIA_ID);
      }
    },
    [playingControlKey, stopPromptAudio]
  );

  // Lazy-load poster data URLs only when NotFoundPage is rendered
  useEffect(() => {
    if (route !== 'notfound' || posterUrls.length > 0) return;
    let active = true;
    getPosterDataUrls().then((urls) => {
      if (active) setPosterUrls(urls);
    });
    return () => {
      active = false;
    };
  }, [route, posterUrls.length]);

  useEffect(() => {
    const onPop = () => {
      stopAllMedia();
      stopPromptAudio();
      setRoute(pathToRoute(window.location.pathname));
    };
    window.addEventListener('popstate', onPop);
    return () => window.removeEventListener('popstate', onPop);
  }, [stopPromptAudio]);

  // Update document title, canonical URL, stop media, reset scroll, and resize Lenis on route changes
  useEffect(() => {
    document.title = ROUTE_TITLES[route];

    const canonicalHref =
      route === 'overview'
        ? 'https://opalbridge.ch/'
        : `https://opalbridge.ch${routeToPath(route)}`;
    let canonical = document.querySelector<HTMLLinkElement>('link[rel="canonical"]');
    if (!canonical) {
      canonical = document.createElement('link');
      canonical.rel = 'canonical';
      document.head.appendChild(canonical);
    }
    canonical.href = canonicalHref;

    stopAllMedia();
    setMobileMenuOpen(false);
    if (lenisRef.current) {
      lenisRef.current.scrollTo(0, { immediate: true });
    }
    window.scrollTo(0, 0);

    const resizeRaf = requestAnimationFrame(() => {
      lenisRef.current?.resize();
    });
    return () => cancelAnimationFrame(resizeRaf);
  }, [route]);

  // Unmount cleanup for audio & copy timers
  useEffect(() => {
    return () => {
      stopPromptAudio();
      promptAudioRef.current = null;
      if (copyTimerRef.current !== null) {
        window.clearTimeout(copyTimerRef.current);
      }
    };
  }, [stopPromptAudio]);

  // Smooth scroll via Lenis (disabled automatically under prefers-reduced-motion: reduce)
  useEffect(() => {
    const prefersReducedMotion = window.matchMedia?.('(prefers-reduced-motion: reduce)').matches;
    if (prefersReducedMotion) return;

    const lenis = new Lenis({
      duration: 1.04,
      easing: (t) => Math.min(1, 1.001 - Math.pow(2, -10 * t)),
      smoothWheel: true,
    });
    lenisRef.current = lenis;
    let raf = 0;
    const loop = (time: number) => {
      lenis.raf(time);
      raf = requestAnimationFrame(loop);
    };
    raf = requestAnimationFrame(loop);
    return () => {
      cancelAnimationFrame(raf);
      lenis.destroy();
      lenisRef.current = null;
    };
  }, []);

  // Modal & mobile menu Escape key handler + body/Lenis scroll lock while modal is open
  useEffect(() => {
    if (!downloadModalOpen && !mobileMenuOpen) return;

    const onKeyDown = (e: KeyboardEvent) => {
      if (e.key === 'Escape') {
        if (downloadModalOpen) setDownloadModalOpen(false);
        if (mobileMenuOpen) setMobileMenuOpen(false);
      }
    };
    window.addEventListener('keydown', onKeyDown);

    if (downloadModalOpen) {
      const prevOverflow = document.body.style.overflow;
      document.body.style.overflow = 'hidden';
      lenisRef.current?.stop();
      return () => {
        window.removeEventListener('keydown', onKeyDown);
        document.body.style.overflow = prevOverflow;
        lenisRef.current?.start();
      };
    }

    return () => {
      window.removeEventListener('keydown', onKeyDown);
    };
  }, [downloadModalOpen, mobileMenuOpen]);

  const navigate = useCallback(
    (next: OpalRoute) => (e?: React.MouseEvent) => {
      if (e) {
        e.preventDefault();
        (e.currentTarget as HTMLElement | null)?.blur?.();
      }
      stopAllMedia();
      stopPromptAudio();
      setMobileMenuOpen(false);
      const path = routeToPath(next);
      if (window.location.pathname !== path) {
        window.history.pushState({}, '', path);
      }
      setRoute(next);
      if (lenisRef.current) {
        lenisRef.current.scrollTo(0, { immediate: true });
      }
      window.scrollTo(0, 0);
    },
    [stopPromptAudio]
  );

  const openDownloadModal = useCallback(() => {
    setMobileMenuOpen(false);
    setDownloadModalOpen(true);
  }, []);

  const handleCopyInstallPs1 = async () => {
    if (copyTimerRef.current !== null) {
      window.clearTimeout(copyTimerRef.current);
      copyTimerRef.current = null;
    }
    try {
      if (!navigator.clipboard?.writeText) {
        throw new Error('Clipboard API unavailable');
      }
      await navigator.clipboard.writeText(INSTALL_PS1);
      setCopyPs1Failed(false);
      setCopiedPs1(true);
      copyTimerRef.current = window.setTimeout(() => {
        setCopiedPs1(false);
        copyTimerRef.current = null;
      }, 2000);
    } catch {
      setCopiedPs1(false);
      setCopyPs1Failed(true);
      copyTimerRef.current = window.setTimeout(() => {
        setCopyPs1Failed(false);
        copyTimerRef.current = null;
      }, 2400);
    }
  };

  const modalDownloads = getDownloadUrls(modalArch);

  const navItems: Array<{ route: OpalRoute; href: string; label: string }> = [
    { route: 'overview', href: '/', label: 'Overview' },
    { route: 'workflows', href: '/workflows', label: 'Demos & Whisper' },
    { route: 'architecture', href: '/architecture', label: 'Architecture' },
    { route: 'pricing', href: '/pricing', label: '100% Free' },
    { route: 'docs', href: '/docs', label: 'Setup & Security' },
  ];

  return (
    <div className="min-h-screen bg-[#f5f5f7] text-[#1d1d1f] selection:bg-[#1d1d1f] selection:text-white">
      {/* Global Right-Edge Millimeter Tick Ruler */}
      <div
        aria-hidden="true"
        className="pointer-events-none fixed right-0 inset-y-4 z-40 w-[14px] hidden md:block opacity-70"
        style={{
          backgroundImage:
            'repeating-linear-gradient(to bottom, rgba(29,29,31,0.34) 0px, rgba(29,29,31,0.34) 1px, transparent 1px, transparent 8px)',
          backgroundPosition: 'right top',
        }}
      />

      {/* ─── FLOATING FROSTED GLASS PILL NAVBAR + MOBILE MENU DRAWER ─── */}
      <header className="fixed top-4 inset-x-0 z-50 px-4 sm:px-5 pointer-events-none">
        <div className="max-w-[1340px] mx-auto">
          <nav
            aria-label="Primary"
            className="pointer-events-auto h-[54px] px-3 pl-3.5 rounded-full border border-black/[0.06] shadow-[0_8px_30px_rgba(0,0,0,0.06)] flex items-center justify-between gap-2"
            style={{
              background: 'rgba(255, 255, 255, 0.84)',
              backdropFilter: 'blur(20px) saturate(160%)',
              WebkitBackdropFilter: 'blur(20px) saturate(160%)',
            }}
          >
            <a
              href="/"
              onClick={navigate('overview')}
              className="flex items-center gap-2.5 text-[#1d1d1f] shrink-0"
            >
              <OpalMark size={26} />
              <span className="text-[16px] font-semibold tracking-[-0.03em]">opal</span>
            </a>

            <div className="hidden md:flex items-center gap-7 text-[14px] font-normal text-[#1d1d1f]">
              {navItems.map((item) => (
                <RollLink
                  key={item.route}
                  href={item.href}
                  active={route === item.route}
                  onClick={navigate(item.route)}
                >
                  {item.label}
                </RollLink>
              ))}
            </div>

            <div className="flex items-center gap-2.5 sm:gap-4">
              <a
                href="https://github.com/simoneggert16-png/opal"
                target="_blank"
                rel="noreferrer"
                className="hidden sm:inline text-[14px] font-normal text-[#1d1d1f] hover:opacity-65 transition-opacity"
              >
                GitHub
              </a>
              <button
                type="button"
                onClick={openDownloadModal}
                className="inline-flex items-center gap-2 px-3.5 sm:px-4 py-2 rounded-full bg-[#1d1d1f] text-white text-[13px] sm:text-[14px] font-medium hover:bg-black transition-colors cursor-pointer"
              >
                <span>Download Opal</span>
                <span aria-hidden="true">→</span>
              </button>
              <button
                type="button"
                aria-expanded={mobileMenuOpen}
                aria-controls="mobile-nav-drawer"
                aria-label="Toggle navigation menu"
                onClick={() => setMobileMenuOpen((open) => !open)}
                className="md:hidden w-9 h-9 rounded-full bg-[#f5f5f7] border border-black/[0.08] text-[#1d1d1f] flex items-center justify-center cursor-pointer"
              >
                {mobileMenuOpen ? (
                  <span aria-hidden="true" className="text-[15px] leading-none">✕</span>
                ) : (
                  <svg width="16" height="16" viewBox="0 0 16 16" fill="none" aria-hidden="true">
                    <path d="M2.5 4.5H13.5M2.5 8H13.5M2.5 11.5H13.5" stroke="currentColor" strokeWidth="1.6" strokeLinecap="round" />
                  </svg>
                )}
              </button>
            </div>
          </nav>

          {/* Mobile Drawer (< md) */}
          {mobileMenuOpen && (
            <div
              id="mobile-nav-drawer"
              className="pointer-events-auto md:hidden mt-2 rounded-[22px] border border-black/[0.08] shadow-[0_18px_48px_rgba(0,0,0,0.12)] p-3 flex flex-col gap-1"
              style={{
                background: 'rgba(255, 255, 255, 0.94)',
                backdropFilter: 'blur(22px) saturate(160%)',
                WebkitBackdropFilter: 'blur(22px) saturate(160%)',
              }}
            >
              {navItems.map((item) => {
                const active = route === item.route;
                return (
                  <a
                    key={item.route}
                    href={item.href}
                    onClick={navigate(item.route)}
                    className={`px-4 py-2.5 rounded-[14px] text-[14.5px] font-medium transition-colors ${
                      active
                        ? 'bg-[#1d1d1f] text-white'
                        : 'text-[#1d1d1f] hover:bg-[#f5f5f7]'
                    }`}
                  >
                    {item.label}
                  </a>
                );
              })}
              <a
                href="https://github.com/simoneggert16-png/opal"
                target="_blank"
                rel="noreferrer"
                className="px-4 py-2.5 rounded-[14px] text-[14.5px] font-medium text-[#515154] hover:bg-[#f5f5f7] border-t border-black/[0.06] mt-1 pt-3"
              >
                GitHub Repository ↗
              </a>
            </div>
          )}
        </div>
      </header>

      {/* ─── MAIN ROUTE CONTENT ─── */}
      <main id="main">
        {route === 'overview' && (
          <>
            {/* ACT 0–4: ISOLATED 660vh STICKY CHOREOGRAPHY RUNWAY */}
            <StoryRunwaySection
              lenisRef={lenisRef}
              playingControlKey={playingControlKey}
              onPlaySpokenPreview={playSpokenPreview}
              onOpenDownload={openDownloadModal}
            />

            {/* ACT 5: SCROLL-DRIVEN 4-STEP SETUP WALKTHROUGH WITH CHARON VOICEOVER -> LIQUID REFRACTION */}
            <StudioToDistortSection />

            {/* DEDICATED OPAL FLOW (FREE LOCAL OFFLINE WHISPER ENGINE) SPOTLIGHT BAND */}
            <section
              id="whisper-flow"
              className="relative w-full py-24 md:py-32 px-6 md:px-14 bg-[#090a0f] text-white"
            >
              <div className="max-w-[1320px] mx-auto grid grid-cols-1 lg:grid-cols-12 gap-10 items-center">
                <div className="lg:col-span-5 space-y-6">
                  <div className="inline-flex items-center gap-2 px-3.5 py-1.5 rounded-full bg-white/8 border border-white/15 text-[11.5px] font-mono text-[#7dd3fc]">
                    <span className="w-1.5 h-1.5 rounded-full bg-[#38bdf8]" />
                    <span>BUILT-IN OPAL FLOW · FREE WISPR FLOW ALTERNATIVE</span>
                  </div>

                  <h2 className="text-[clamp(2.6rem,4.8vw,4.3rem)] font-normal leading-[0.98] tracking-[-0.042em] text-white">
                    Local Whisper dictation in every Windows app.
                    <span className="text-white/60"> $0 forever.</span>
                  </h2>

                  <p className="text-[14.5px] leading-[1.58] text-white/75">
                    No $12/month dictation subscription. Opal bundles{' '}
                    <strong className="text-white font-semibold">Opal Flow</strong> right inside the Dynamic Island:
                    hold or tap any configured mouse button or{' '}
                    <code className="px-1.5 py-0.5 rounded bg-white/10 text-white text-[12.5px]">Ctrl+Shift+D</code> to
                    dictate straight into Gmail, WhatsApp, Slack, Word, or VS Code using local offline{' '}
                    <code className="px-1.5 py-0.5 rounded bg-white/10 text-white text-[12.5px]">faster-whisper</code>.
                  </p>

                  <div className="grid grid-cols-2 gap-3 pt-1">
                    {[
                      { k: '100% Offline Mode', v: 'Local faster-whisper · 0 cloud bytes' },
                      { k: 'Smart AI Cleanup', v: 'Strips filler words & fixes grammar' },
                      { k: 'Swiss DE → High DE / EN', v: 'Built for dialect + clean English' },
                      { k: 'Dictionary & Snippets', v: 'Custom vocab & voice text expanders' },
                    ].map((f) => (
                      <div key={f.k} className="rounded-[14px] bg-white/[0.05] border border-white/10 p-3.5">
                        <div className="text-[13px] font-semibold text-white">{f.k}</div>
                        <div className="text-[11.5px] text-white/65 mt-0.5">{f.v}</div>
                      </div>
                    ))}
                  </div>

                  <div className="flex flex-wrap items-center gap-3 pt-2">
                    <button
                      type="button"
                      aria-pressed={playingControlKey === 'whisper-spotlight'}
                      onClick={() => playSpokenPreview('whisper-spotlight', '/audio/prompt_whisper.mp3')}
                      className="inline-flex items-center gap-2 px-5 py-3 rounded-full bg-white text-[#090a0f] text-[13.5px] font-semibold hover:bg-white/90 transition-colors cursor-pointer"
                    >
                      <span>
                        {playingControlKey === 'whisper-spotlight'
                          ? '■ Stop Sample Prompt'
                          : '▶ Hear Spoken Dictation Prompt'}
                      </span>
                    </button>
                    <button
                      type="button"
                      onClick={openDownloadModal}
                      className="inline-flex items-center gap-2 px-5 py-3 rounded-full bg-white/10 text-white text-[13.5px] font-medium border border-white/15 hover:bg-white/15 transition-colors cursor-pointer"
                    >
                      <span>Download Free →</span>
                    </button>
                  </div>
                </div>

                <div className="lg:col-span-7 space-y-4">
                  <div className="rounded-[22px] overflow-hidden border border-white/14 shadow-[0_24px_70px_rgba(0,0,0,0.45)]">
                    <img
                      src="/opal/v4/v4_02_flow_studio.jpg"
                      alt="Opal Flow Studio running on Windows 11"
                      className="w-full aspect-[16/9] object-cover"
                    />
                  </div>
                  <div className="grid grid-cols-2 gap-4">
                    <div className="rounded-[16px] overflow-hidden border border-white/12 bg-[#11131b]">
                      <img
                        src="/opal/v4/v4_03_gmail_dictation.jpg"
                        alt="Opal Flow dictating live into Chrome Gmail"
                        className="w-full aspect-[16/10] object-cover"
                      />
                    </div>
                    <div className="rounded-[16px] overflow-hidden border border-white/12 bg-[#11131b] flex items-center justify-center p-2">
                      <img
                        src="/opal/v4/flow_studio_controls.png"
                        alt="Opal Universal Mouse Auto-Detector & Security Controls"
                        className="w-full aspect-[16/10] object-contain"
                      />
                    </div>
                  </div>
                </div>
              </div>
            </section>

            {/* FILM-GRADE INTERACTIVE DEMOS (SPOKEN PROMPT FIRST -> REAL WINDOWS 11 ACTION) + OFFICIAL FILM */}
            <OpusCinemaSection onOpenAllWorkflows={navigate('workflows')} />

            {/* REAL-WORLD APPLICATIONS BENTO (ZERO BLURRY WIREFRAMES — 100% REAL V4 FILM SCENES!) */}
            <section className="relative w-full py-24 px-6 md:px-14 bg-white border-t border-black/[0.06]">
              <div className="max-w-[1320px] mx-auto">
                <div className="flex flex-col md:flex-row md:items-end justify-between gap-6 mb-12">
                  <div>
                    <div className="text-[12.5px] font-semibold uppercase tracking-[0.08em] text-[#6e6e73] mb-3">
                      REAL WINDOWS 11 CAPTURES · ZERO WIREFRAME MOCKUPS
                    </div>
                    <h2 className="text-[clamp(2.6rem,4.9vw,4.4rem)] font-normal leading-[0.98] tracking-[-0.045em] text-[#1d1d1f]">
                      Built for everyday work,
                      <br />
                      offline dictation, and agents that{' '}
                      <span className="inline-flex items-baseline">
                        <span>(</span>
                        <span>ship</span>
                        <span>)</span>
                      </span>
                    </h2>
                  </div>
                  <button
                    type="button"
                    onClick={navigate('workflows')}
                    className="inline-flex items-center gap-2.5 px-6 py-3.5 rounded-full bg-[#f5f5f7] text-[#1d1d1f] text-[14px] font-medium border border-black/[0.08] hover:border-[#1d1d1f] transition-colors cursor-pointer shrink-0 w-fit"
                  >
                    <span>View all 9 workflows</span>
                    <span aria-hidden="true">→</span>
                  </button>
                </div>

                <div className="grid grid-cols-1 md:grid-cols-2 lg:grid-cols-3 gap-6">
                  {OPAL_APPLICATIONS.slice(0, 6).map((app) => {
                    const controlKey = `bento:${app.id}`;
                    const isPlaying = playingControlKey === controlKey;
                    return (
                      <div
                        key={app.id}
                        className="group bg-[#f5f5f7] rounded-[22px] overflow-hidden border border-black/[0.05] hover:border-black/20 transition-all flex flex-col justify-between"
                      >
                        <div>
                          <div className="relative aspect-[16/10] w-full bg-[#090a0f] overflow-hidden flex items-center justify-center">
                            <img
                              src={app.image}
                              alt={app.title}
                              loading="lazy"
                              className={`w-full h-full transition-transform duration-500 ${
                                app.isPortrait
                                  ? 'object-contain p-2 bg-[#090a0f]'
                                  : 'object-cover group-hover:scale-[1.02]'
                              }`}
                            />
                            <span className="absolute top-3 left-3 px-2.5 py-1 rounded-full bg-[#090a0f]/86 border border-white/15 text-white text-[11px] font-medium backdrop-blur-md">
                              {app.modeBadge}
                            </span>
                            <span className="absolute top-3 right-3 px-2.5 py-1 rounded-full bg-white/94 text-[#1d1d1f] text-[11px] font-semibold tabular">
                              {app.timeSaved}
                            </span>
                          </div>
                          <div className="p-6">
                            <div className="text-[11.5px] font-medium text-[#6e6e73] mb-1.5">
                              {app.apps}
                            </div>
                            <h3 className="text-[20px] font-normal leading-[1.18] tracking-[-0.025em] text-[#1d1d1f] mb-2">
                              {app.title}
                            </h3>
                            <p className="text-[13.5px] leading-[1.48] text-[#515154] mb-4">
                              {app.desc}
                            </p>
                            <button
                              type="button"
                              aria-pressed={isPlaying}
                              onClick={() => playSpokenPreview(controlKey, app.promptAudio)}
                              className="inline-flex items-center gap-2 px-3.5 py-1.5 rounded-full bg-white border border-black/[0.08] text-[12px] font-medium text-[#1d1d1f] hover:border-[#1d1d1f] cursor-pointer"
                            >
                              <span className="w-1.5 h-1.5 rounded-full bg-[#38bdf8]" />
                              <span>{isPlaying ? 'Stop Spoken Prompt' : 'Hear Spoken Prompt'}</span>
                            </button>
                          </div>
                        </div>
                      </div>
                    );
                  })}
                </div>
              </div>
            </section>

            {/* ACT 7: "Connect your AI agent through → MCP" */}
            <McpStudioSection />

            {/* ACT 8: WINDOWS 11 VIRTUAL SCREEN & BACKGROUND ISOLATION (PURE B&W + SUBTLE BLUE) */}
            <EveryDeviceSection />

            {/* ACT 9.5: MEASURED HARDWARE, RAM, SECURITY & MULTI-ARCH BAND */}
            <section className="relative w-full py-24 md:py-32 px-6 md:px-14 bg-white border-y border-black/[0.06]">
              <div className="max-w-[1320px] mx-auto">
                <div className="grid grid-cols-1 lg:grid-cols-12 gap-10 items-end mb-14">
                  <div className="lg:col-span-7">
                    <div className="text-[12.5px] font-semibold uppercase tracking-[0.08em] text-[#6e6e73] mb-3">
                      MEASURED ON REAL WINDOWS 11 HARDWARE · HARDENED LOCAL SECURITY
                    </div>
                    <h2 className="text-[clamp(2.8rem,5.2vw,4.7rem)] font-normal leading-[0.97] tracking-[-0.045em] text-[#1d1d1f]">
                      23.9 MB RAM.
                      <br />
                      Bombproof local{' '}
                      <span className="inline-flex items-baseline">
                        <span>(</span>
                        <span>security</span>
                        <span>)</span>
                      </span>
                    </h2>
                  </div>
                  <p className="lg:col-span-5 text-[15px] leading-[1.52] text-[#515154]">
                    Pure Rust + .NET 10 native builds across{' '}
                    <strong className="text-[#1d1d1f]">Windows x64, ARM64, and x86</strong>.
                    Zero Electron bloat, zero open TCP/UDP ports, Windows DPAPI encrypted secrets,
                    per-user NTFS ACLs, and universal auto-detection for every mouse &amp; keyboard shortcut.
                  </p>
                </div>

                <div className="grid grid-cols-1 sm:grid-cols-2 lg:grid-cols-4 gap-5">
                  {[
                    {
                      stat: '23.9 MB',
                      label: 'Measured Idle RAM',
                      detail: 'Workstation GC + clipped ambient sampler + working-set trim — 91% leaner than Electron HUDs.',
                    },
                    {
                      stat: '0 Ports',
                      label: 'DPAPI + NTFS Hardened',
                      detail: 'API keys encrypted with Windows DPAPI (CurrentUser), per-user NTFS ACLs, zero listening sockets.',
                    },
                    {
                      stat: 'All Mice',
                      label: 'Auto-Detect & Live Hotkeys',
                      detail: '1-click button detection for Logitech, Razer, Corsair, generic mice & 5 customizable global shortcuts.',
                    },
                    {
                      stat: 'x64·ARM·x86',
                      label: 'Full Windows Compatibility',
                      detail: 'Architecture-safe Win32 P/Invoke compiled natively for Intel, AMD, and Snapdragon X ARM64 PCs.',
                    },
                  ].map((m) => (
                    <div
                      key={m.label}
                      className="rounded-[22px] bg-[#f5f5f7] border border-black/[0.05] p-7 flex flex-col justify-between min-h-[224px]"
                    >
                      <div className="text-[clamp(2.2rem,3.6vw,3.1rem)] font-normal tracking-[-0.04em] leading-none text-[#1d1d1f] tabular">
                        {m.stat}
                      </div>
                      <div className="mt-6">
                        <div className="text-[15px] font-semibold text-[#1d1d1f] mb-1.5">{m.label}</div>
                        <p className="text-[13px] leading-[1.48] text-[#515154]">{m.detail}</p>
                      </div>
                    </div>
                  ))}
                </div>
              </div>
            </section>

            {/* ACT 10: 100% FREE & OPEN-SOURCE — THREE ZERO-DOLLAR WAYS TO RUN OPAL */}
            <section id="pricing" className="relative w-full py-28 md:py-36 px-6 md:px-14 bg-[#f5f5f7]">
              <div className="max-w-[1260px] mx-auto">
                <div className="text-center max-w-[820px] mx-auto">
                  <div className="inline-flex items-center gap-2 px-4 py-1.5 rounded-full bg-white border border-black/[0.06] text-[12.5px] font-semibold text-[#1d1d1f] shadow-xs mb-6">
                    <span className="w-2 h-2 rounded-full bg-[#38bdf8]" />
                    <span>100% FREE · MIT / APACHE-2.0 · NO SUBSCRIPTION</span>
                  </div>
                  <h2 className="text-[clamp(3.0rem,6vw,5.4rem)] font-normal leading-[0.98] tracking-[-0.045em] text-[#1d1d1f]">
                    Completely free.
                    <br />
                    Open source forever.
                  </h2>
                  <p className="mt-6 text-[15px] font-medium leading-[1.5] text-[#515154]">
                    No Wispr Flow subscription. No cloud paywall. No account required.
                    <br />
                    Pick whichever $0.00 backend fits your Windows PC:
                  </p>
                </div>

                <div className="mt-14 grid grid-cols-1 md:grid-cols-3 gap-6">
                  <div className="bg-white rounded-[24px] p-8 md:p-9 flex flex-col justify-between min-h-[500px] border border-black/[0.05]">
                    <div>
                      <div className="text-[13px] font-medium text-[#6e6e73] mb-3">Mode 01 · Local &amp; Offline</div>
                      <h3 className="text-[36px] font-normal leading-[1.06] tracking-[-0.035em] text-[#1d1d1f] mb-8">
                        100% private
                      </h3>
                      <div className="flex items-baseline gap-2.5">
                        <span className="text-[64px] font-normal leading-none tracking-[-0.04em] tabular text-[#1d1d1f]">
                          Free
                        </span>
                        <span className="text-[14px] text-[#6e6e73] tabular">$0 · No key</span>
                      </div>

                      <ul className="mt-8 divide-y divide-[#f0f0f2] border-t border-b border-[#f0f0f2] text-[14px] font-medium text-[#1d1d1f]">
                        <li className="py-3.5">Built-in Opal Flow (offline faster-whisper)</li>
                        <li className="py-3.5">Local Ollama vision execution (Qwen3-VL)</li>
                        <li className="py-3.5">Custom dictionary, snippets &amp; tone rules</li>
                        <li className="py-3.5">Zero bytes leave your Windows PC</li>
                        <li className="py-3.5">Isolated 1920×1080 Virtual Screen</li>
                      </ul>
                    </div>

                    <div className="mt-9">
                      <button
                        type="button"
                        onClick={() => {
                          setModalMode('free');
                          openDownloadModal();
                        }}
                        className="inline-flex items-center gap-2.5 px-6 py-3.5 rounded-full bg-white text-[#1d1d1f] text-[14px] font-medium border border-[#e5e5ea] hover:border-[#1d1d1f] transition-colors cursor-pointer"
                      >
                        <span>Download Free Mode</span>
                        <span aria-hidden="true">→</span>
                      </button>
                    </div>
                  </div>

                  <div className="bg-white rounded-[24px] p-8 md:p-9 flex flex-col justify-between min-h-[500px] border border-black/[0.05]">
                    <div>
                      <div className="text-[13px] font-medium text-[#6e6e73] mb-3">Mode 02 · Hands for AI Agents</div>
                      <h3 className="text-[36px] font-normal leading-[1.06] tracking-[-0.035em] text-[#1d1d1f] mb-8">
                        MCP &amp; CLI bridge
                      </h3>
                      <div className="flex items-baseline gap-2.5">
                        <span className="text-[64px] font-normal leading-none tracking-[-0.04em] tabular text-[#1d1d1f]">
                          Free
                        </span>
                        <span className="text-[14px] text-[#6e6e73] tabular">$0 · Local stdio</span>
                      </div>

                      <ul className="mt-8 divide-y divide-[#f0f0f2] border-t border-b border-[#f0f0f2] text-[14px] font-medium text-[#1d1d1f]">
                        <li className="py-3.5">Local Rust deskdive mcp (with desktop_batch)</li>
                        <li className="py-3.5">Plugs into Antigravity, Claude Code &amp; Codex</li>
                        <li className="py-3.5">Live Spotlight &amp; Obsidian Cursor tracking</li>
                        <li className="py-3.5">0 open ports · strict NTFS ACLs</li>
                        <li className="py-3.5">Native Windows x64, ARM64 &amp; x86</li>
                      </ul>
                    </div>

                    <div className="mt-9">
                      <button
                        type="button"
                        onClick={navigate('docs')}
                        className="inline-flex items-center gap-2.5 px-6 py-3.5 rounded-full bg-white text-[#1d1d1f] text-[14px] font-medium border border-[#e5e5ea] hover:border-[#1d1d1f] transition-colors cursor-pointer"
                      >
                        <span>Copy mcp.json setup</span>
                        <span aria-hidden="true">→</span>
                      </button>
                    </div>
                  </div>

                  <div className="bg-[#090a0f] text-white rounded-[24px] p-8 md:p-9 flex flex-col justify-between min-h-[500px] border border-white/10 shadow-[0_14px_40px_rgba(0,0,0,0.16)]">
                    <div>
                      <div className="text-[13px] font-medium text-[#7dd3fc] mb-3">Mode 03 · 24 kHz Live Voice</div>
                      <h3 className="text-[36px] font-normal leading-[1.06] tracking-[-0.035em] text-white mb-8">
                        Bring your own free key
                      </h3>
                      <div className="flex items-baseline gap-2.5">
                        <span className="text-[64px] font-normal leading-none tracking-[-0.04em] tabular text-white">
                          Free
                        </span>
                        <span className="text-[14px] text-white/70 tabular">AI Studio Free Tier</span>
                      </div>

                      <ul className="mt-8 divide-y divide-white/10 border-t border-b border-white/10 text-[14px] font-medium text-white/90">
                        <li className="py-3.5">24 kHz natural duplex voice &amp; barge-in</li>
                        <li className="py-3.5">Real-time highlight_on_screen Spotlight</li>
                        <li className="py-3.5">Built-in Flow Dictation (Whisper + Cloud)</li>
                        <li className="py-3.5">Auto-detect any mouse button &amp; hotkeys</li>
                        <li className="py-3.5">API keys encrypted locally via Win DPAPI</li>
                      </ul>
                    </div>

                    <div className="mt-9">
                      <button
                        type="button"
                        onClick={() => {
                          setModalMode('voice');
                          openDownloadModal();
                        }}
                        className="inline-flex items-center gap-2.5 px-6 py-3.5 rounded-full bg-white text-[#090a0f] text-[14px] font-semibold hover:bg-white/90 transition-colors cursor-pointer"
                      >
                        <span>Download Opal Free</span>
                        <span aria-hidden="true">→</span>
                      </button>
                    </div>
                  </div>
                </div>

                <p className="mt-8 text-center text-[12.5px] text-[#6e6e73]">
                  Opal itself is always $0.00 under MIT / Apache-2.0. Core Rust engine created by @lymvista (DeskDive).
                </p>
              </div>
            </section>

            {/* ACT 11: FINAL CTA WITH ORBITING 3D RING */}
            <FinalOrbitCta
              onOpenDownload={openDownloadModal}
              onOpenArchitecture={navigate('architecture')}
            />
          </>
        )}

        {route === 'workflows' && <WorkflowsPage onOpenDownload={openDownloadModal} />}
        {route === 'architecture' && <ArchitecturePage />}
        {route === 'pricing' && <PricingPage onOpenDownload={openDownloadModal} />}
        {route === 'docs' && <SetupAndCreditsPage onOpenDownload={openDownloadModal} />}
        {route === 'notfound' && (
          <NotFoundPage
            posterUrls={posterUrls}
            onGoHome={navigate('overview')}
            onGoWorkflows={navigate('workflows')}
            onOpenDownload={openDownloadModal}
          />
        )}
      </main>

      {/* ─── MONUMENTAL PURE-BLACK #000 FOOTER ─── */}
      <footer id="footer" className="w-full bg-black text-[#f5f5f7] pt-16 pb-8 px-6 md:px-14">
        <div className="max-w-[1380px] mx-auto">
          <div className="grid grid-cols-1 md:grid-cols-12 gap-12 pb-20">
            <div className="md:col-span-6">
              <h2 className="text-[clamp(2.4rem,4vw,3.6rem)] font-normal leading-[1.04] tracking-[-0.035em] text-white">
                Hands free
                <br />
                on Windows 11
              </h2>
              <p className="mt-4 text-[14px] text-[#98989d] max-w-[440px] leading-relaxed">
                Core pure-Rust computer-use &amp; MCP engine powered by{' '}
                <a
                  href="https://github.com/lymvista/DeskDive"
                  target="_blank"
                  rel="noreferrer"
                  className="text-white underline underline-offset-4 hover:opacity-80"
                >
                  DeskDive by @lymvista
                </a>
                .
              </p>
            </div>

            <div className="md:col-span-2 text-[14px] space-y-2.5">
              <div className="text-[#98989d] mb-3">Pages</div>
              <div className="flex flex-col gap-2">
                <RollLink href="/" onClick={navigate('overview')} className="text-white/90 hover:text-white">
                  Overview
                </RollLink>
                <RollLink href="/workflows" onClick={navigate('workflows')} className="text-white/90 hover:text-white">
                  Demos &amp; Whisper
                </RollLink>
                <RollLink href="/architecture" onClick={navigate('architecture')} className="text-white/90 hover:text-white">
                  Architecture
                </RollLink>
                <RollLink href="/pricing" onClick={navigate('pricing')} className="text-white/90 hover:text-white">
                  100% Free
                </RollLink>
                <RollLink href="/docs" onClick={navigate('docs')} className="text-white/90 hover:text-white">
                  Setup &amp; Security
                </RollLink>
                <RollLink href="/404" onClick={navigate('notfound')} className="text-white/80 hover:text-white">
                  404 Playground
                </RollLink>
              </div>
            </div>

            <div className="md:col-span-2 text-[14px] space-y-2.5">
              <div className="text-[#98989d] mb-3">Open Source</div>
              <div className="flex flex-col gap-2">
                <RollLink
                  href="https://github.com/simoneggert16-png/opal"
                  target="_blank"
                  rel="noreferrer"
                  className="text-white/90 hover:text-white"
                >
                  Opal Repository
                </RollLink>
                <RollLink
                  href="https://github.com/lymvista/DeskDive"
                  target="_blank"
                  rel="noreferrer"
                  className="text-white/90 hover:text-white"
                >
                  @lymvista / DeskDive
                </RollLink>
                <RollLink href="/sitemap.xml" target="_blank" rel="noreferrer" className="text-white/90 hover:text-white">
                  Sitemap.xml
                </RollLink>
              </div>
            </div>

            <div className="md:col-span-2 text-[14px] space-y-2.5">
              <div className="text-[#98989d] mb-3">Specs &amp; Security</div>
              <div className="flex flex-col gap-2 text-white/85">
                <span>opalbridge.ch</span>
                <span>MIT OR Apache-2.0</span>
                <span>Win x64 · ARM64 · x86</span>
                <span>23.9 MB Idle RAM</span>
                <span>DPAPI · 0 Open Ports</span>
              </div>
            </div>
          </div>

          <div className="flex items-center justify-between gap-6 md:gap-10 py-6">
            <OpalMark
              inverted
              className="w-[clamp(96px,20vw,260px)] h-[clamp(96px,20vw,260px)]"
            />
            <span
              className="font-semibold text-white tracking-[-0.055em] leading-[0.82] select-none"
              style={{ fontSize: 'clamp(5.2rem, 22vw, 19.5rem)' }}
            >
              opal
            </span>
          </div>

          <div className="pt-8 flex flex-col sm:flex-row items-start sm:items-center justify-between gap-3 text-[13px] text-[#98989d]">
            <span>© 2026 Opal Bridge (opalbridge.ch) · Built by Simon Eggert · Open Source (MIT / Apache-2.0)</span>
            <span>
              Core Rust engine:{' '}
              <a
                href="https://github.com/lymvista/DeskDive"
                target="_blank"
                rel="noreferrer"
                className="text-white underline underline-offset-4 hover:opacity-80"
              >
                DeskDive by @lymvista
              </a>
            </span>
          </div>
        </div>
      </footer>

      {/* ─── VERIFIED ZERO-SMARTSCREEN MULTI-ARCH DOWNLOAD MODAL ─── */}
      {downloadModalOpen && (
        <div
          className="fixed inset-0 z-[90] bg-black/50 backdrop-blur-md flex items-center justify-center p-4 sm:p-6"
          onClick={() => setDownloadModalOpen(false)}
        >
          <div
            role="dialog"
            aria-modal="true"
            aria-labelledby="download-modal-title"
            className="w-full max-w-[540px] rounded-[24px] bg-white p-6 sm:p-8 shadow-2xl border border-black/10 max-h-[92svh] overflow-y-auto"
            onClick={(e) => e.stopPropagation()}
          >
            <div className="flex items-center justify-between mb-5">
              <div className="flex items-center gap-2.5">
                <OpalMark size={28} />
                <span className="text-[18px] font-semibold tracking-tight">opal v2.0</span>
                <span className="px-2.5 py-0.5 rounded-full bg-[#f5f5f7] text-[11px] font-mono text-[#0369a1]">
                  23.9 MB RAM · DPAPI
                </span>
              </div>
              <button
                type="button"
                onClick={() => setDownloadModalOpen(false)}
                className="w-8 h-8 rounded-full bg-[#f5f5f7] text-[#1d1d1f] flex items-center justify-center hover:bg-[#e5e5ea] cursor-pointer"
                aria-label="Close download modal"
              >
                ✕
              </button>
            </div>

            <h3
              id="download-modal-title"
              className="text-[24px] sm:text-[26px] font-normal tracking-[-0.03em] leading-tight text-[#1d1d1f]"
            >
              Verified Windows install (x64 · ARM64 · x86)
            </h3>
            <p className="mt-2 text-[13.5px] text-[#6e6e73] leading-relaxed">
              Includes local offline Whisper Flow, Live Spotlight, Any-Mouse Auto-Detector, and DPAPI encryption:
            </p>

            {/* Architecture Picker */}
            <div className="mt-4 grid grid-cols-3 gap-2" role="group" aria-label="Windows architecture">
              {(['x64', 'ARM64', 'x86'] as const).map((arch) => (
                <button
                  key={arch}
                  type="button"
                  aria-pressed={modalArch === arch}
                  onClick={() => setModalArch(arch)}
                  className={`py-2 rounded-[12px] text-[12px] font-mono font-semibold border transition-all cursor-pointer ${
                    modalArch === arch
                      ? 'bg-[#090a0f] text-white border-[#090a0f]'
                      : 'bg-[#f5f5f7] text-[#1d1d1f] border-black/[0.06] hover:border-black/25'
                  }`}
                >
                  Windows {arch}
                </button>
              ))}
            </div>

            {/* Primary Zero-SmartScreen 1-Line Verified Command */}
            <div className="mt-4 rounded-[16px] bg-[#090a0f] text-[#f5f5f7] p-3.5 flex items-center justify-between gap-3">
              <code className="text-[12.5px] truncate">{INSTALL_PS1}</code>
              <button
                type="button"
                onClick={() => void handleCopyInstallPs1()}
                className="px-3.5 py-1.5 rounded-full bg-white text-[#090a0f] text-[12px] font-semibold shrink-0 cursor-pointer hover:bg-white/90"
              >
                {copiedPs1 ? 'Copied ✓' : copyPs1Failed ? 'Copy failed' : 'Copy'}
              </button>
            </div>

            {/* Mode Preview inside Modal */}
            <div className="mt-4 grid grid-cols-2 gap-2.5" role="group" aria-label="Opal operating mode">
              <button
                type="button"
                aria-pressed={modalMode === 'free'}
                onClick={() => setModalMode('free')}
                className={`text-left p-3 rounded-[15px] border transition-all cursor-pointer ${
                  modalMode === 'free'
                    ? 'border-[#1d1d1f] bg-[#f5f5f7]'
                    : 'border-[#e5e5ea] bg-white hover:border-[#1d1d1f]/40'
                }`}
              >
                <div className="text-[12px] font-semibold text-[#1d1d1f] tabular">$0.00 Offline Whisper</div>
                <div className="text-[11.5px] text-[#6e6e73] mt-0.5">faster-whisper + Ollama + MCP</div>
              </button>
              <button
                type="button"
                aria-pressed={modalMode === 'voice'}
                onClick={() => setModalMode('voice')}
                className={`text-left p-3 rounded-[15px] border transition-all cursor-pointer ${
                  modalMode === 'voice'
                    ? 'border-[#1d1d1f] bg-[#f5f5f7]'
                    : 'border-[#e5e5ea] bg-white hover:border-[#1d1d1f]/40'
                }`}
              >
                <div className="text-[12px] font-semibold text-[#1d1d1f]">24 kHz Live Voice</div>
                <div className="text-[11.5px] text-[#6e6e73] mt-0.5">DPAPI Encrypted BYOK</div>
              </button>
            </div>

            <div className="mt-3 rounded-[13px] bg-[#f5f5f7] px-3.5 py-2.5 text-[12px] text-[#1d1d1f]">
              {modalMode === 'free'
                ? `Selected: Windows ${modalArch} · 100% Free Local Whisper Flow & MCP (0 bytes uploaded).`
                : `Selected: Windows ${modalArch} · Gemini 4 Live voice + highlight_on_screen Spotlight + DPAPI vault.`}
            </div>

            <div className="mt-5 grid grid-cols-1 sm:grid-cols-2 gap-2.5">
              <a
                href={modalDownloads.exeUrl}
                className="py-3 px-4 rounded-full bg-[#1d1d1f] text-white text-[13px] font-medium hover:bg-black transition-colors text-center"
              >
                {modalDownloads.exeName} ↓
              </a>
              <a
                href={modalDownloads.zipUrl}
                className="py-3 px-4 rounded-full bg-[#f5f5f7] text-[#1d1d1f] text-[13px] font-medium hover:bg-[#e5e5ea] transition-colors text-center"
              >
                {modalDownloads.zipName} ↓
              </a>
            </div>

            <div className="mt-3 text-center">
              <a
                href={modalDownloads.releasesUrl}
                target="_blank"
                rel="noreferrer"
                className="text-[12px] font-medium text-[#0369a1] hover:underline underline-offset-4"
              >
                All builds &amp; SHA-256 checksums on GitHub Releases ↗
              </a>
            </div>
          </div>
        </div>
      )}
    </div>
  );
}
