import React, { useEffect, useRef, useState } from 'react';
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
import { OPAL_APPLICATIONS } from './data/opalFilms';
import { getPosterDataUrls } from './posterTextures';

const LIBRARY_MODES = [
  'Learn Apps',
  'Auto-Fill',
  'Agent Arms',
  'Virtual Screen',
  'Bills → CSV',
  '147 ms Shot',
  '$0 Offline',
] as const;

const START_HEADLINE_LINES = ['Learn it,', 'or let Opal', 'do it'];

const INSTALL_PS1 = 'irm https://opalbridge.ch/install.ps1 | iex';
const EXE_DOWNLOAD_URL =
  typeof window !== 'undefined' && window.location.hostname === 'localhost'
    ? '/downloads/Opal-Setup.exe'
    : 'https://github.com/simoneggert16-png/opal/releases/latest/download/Opal-Setup.exe';
const ZIP_DOWNLOAD_URL =
  typeof window !== 'undefined' && window.location.hostname === 'localhost'
    ? '/downloads/Opal-Portable-Win64.zip'
    : 'https://github.com/simoneggert16-png/opal/releases/latest/download/Opal-Portable-Win64.zip';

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

export function App() {
  const [route, setRoute] = useState<OpalRoute>(() =>
    typeof window !== 'undefined' ? pathToRoute(window.location.pathname) : 'overview'
  );
  const [posterUrls, setPosterUrls] = useState<string[]>([]);
  const [loadPct, setLoadPct] = useState(0);
  const [loaded, setLoaded] = useState(false);

  const storyRunwayRef = useRef<HTMLDivElement>(null);
  const storyProgressRef = useRef(0);
  const libraryIndexRef = useRef(0);
  const [storyP, setStoryP] = useState(0);
  const [activeLibraryIdx, setActiveLibraryIdx] = useState(0);

  const [downloadModalOpen, setDownloadModalOpen] = useState(false);
  const [modalMode, setModalMode] = useState<'free' | 'voice'>('free');
  const [copiedPs1, setCopiedPs1] = useState(false);

  const lenisRef = useRef<Lenis | null>(null);

  useEffect(() => {
    getPosterDataUrls().then((urls) => setPosterUrls(urls));
  }, []);

  useEffect(() => {
    const onPop = () => setRoute(pathToRoute(window.location.pathname));
    window.addEventListener('popstate', onPop);
    return () => window.removeEventListener('popstate', onPop);
  }, []);

  const navigate = (next: OpalRoute) => (e?: React.MouseEvent) => {
    if (e) {
      e.preventDefault();
      (e.currentTarget as HTMLElement | null)?.blur?.();
    }
    const path = routeToPath(next);
    if (window.location.pathname !== path) {
      window.history.pushState({}, '', path);
    }
    storyProgressRef.current = 0;
    setStoryP(0);
    setActiveLibraryIdx(0);
    setRoute(next);
    if (lenisRef.current) {
      lenisRef.current.scrollTo(0, { immediate: true });
    }
    window.scrollTo(0, 0);
  };

  useEffect(() => {
    let raf = 0;
    const start = performance.now();
    const duration = 820;
    const tick = (now: number) => {
      const t = clamp01((now - start) / duration);
      const eased = 1 - Math.pow(1 - t, 3);
      setLoadPct(Math.round(eased * 100));
      if (t < 1) {
        raf = requestAnimationFrame(tick);
      } else {
        window.setTimeout(() => setLoaded(true), 90);
      }
    };
    raf = requestAnimationFrame(tick);
    return () => cancelAnimationFrame(raf);
  }, []);

  useEffect(() => {
    const lenis = new Lenis({
      duration: 1.08,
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

  useEffect(() => {
    if (route !== 'overview') return;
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
      const libIdx = Math.round(clamp01((p - 0.40) / 0.39) * 6);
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
  }, [route]);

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
    smoothstep(0.40, 0.44, storyP) * (1 - smoothstep(0.79, 0.84, storyP));
  const shortcutOpacity = smoothstep(0.83, 0.88, storyP);
  const shortcutSweep = clamp01((storyP - 0.84) / 0.16);

  const libFloat = clamp01((storyP - 0.40) / 0.39) * 6;
  const totalLibTicks = 52;
  const activeLibTickPos = (libFloat / 6) * (totalLibTicks - 1);

  return (
    <div className="min-h-screen bg-[#f5f5f7] text-[#1d1d1f] selection:bg-[#1d1d1f] selection:text-white">
      {/* ─── PRELOADER ─── */}
      {!loaded && (
        <div
          className="fixed inset-0 z-[100] bg-[#f5f5f7] flex flex-col items-center justify-center gap-3.5 transition-opacity duration-500"
          style={{ opacity: loadPct >= 100 ? 0 : 1 }}
        >
          <OpalMark size={64} />
          <span className="tabular text-[14px] font-medium text-[#1d1d1f]">
            {loadPct}
          </span>
        </div>
      )}

      {/* Global Right-Edge Millimeter Tick Ruler */}
      <div
        aria-hidden="true"
        className="pointer-events-none fixed right-0 inset-y-4 z-40 w-[14px] hidden md:block opacity-75"
        style={{
          backgroundImage:
            'repeating-linear-gradient(to bottom, rgba(29,29,31,0.34) 0px, rgba(29,29,31,0.34) 1px, transparent 1px, transparent 8px)',
          backgroundPosition: 'right top',
        }}
      />

      {/* ─── FLOATING FROSTED GLASS PILL NAVBAR ─── */}
      <header className="fixed top-4 inset-x-0 z-50 px-5 pointer-events-none">
        <nav
          aria-label="Primary"
          className="pointer-events-auto max-w-[1340px] mx-auto h-[54px] px-3 pl-3.5 rounded-full border border-black/[0.06] shadow-[0_8px_30px_rgba(0,0,0,0.06)] flex items-center justify-between"
          style={{
            background: 'rgba(255, 255, 255, 0.78)',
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
            <span className="text-[16px] font-semibold tracking-[-0.03em]">
              opal
            </span>
          </a>

          <div className="hidden md:flex items-center gap-7 text-[14px] font-normal text-[#1d1d1f]">
            <RollLink href="/" active={route === 'overview'} onClick={navigate('overview')}>
              Overview
            </RollLink>
            <RollLink
              href="/workflows"
              active={route === 'workflows'}
              onClick={navigate('workflows')}
            >
              16 Demos & Apps
            </RollLink>
            <RollLink
              href="/architecture"
              active={route === 'architecture'}
              onClick={navigate('architecture')}
            >
              Architecture
            </RollLink>
            <RollLink
              href="/pricing"
              active={route === 'pricing'}
              onClick={navigate('pricing')}
            >
              100% Free
            </RollLink>
            <RollLink
              href="/docs"
              active={route === 'docs'}
              onClick={navigate('docs')}
            >
              Setup & Credits
            </RollLink>
          </div>

          <div className="flex items-center gap-4">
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
              onClick={() => setDownloadModalOpen(true)}
              className="inline-flex items-center gap-2 px-4 py-2 rounded-full bg-[#1d1d1f] text-white text-[14px] font-medium hover:bg-black transition-colors cursor-pointer"
            >
              <span>Download Opal</span>
              <span aria-hidden="true">→</span>
            </button>
          </div>
        </nav>
      </header>

      {/* ─── ROUTE SWITCHER ─── */}
      {route === 'overview' && (
        <>
          {/* ACT 0–4: BALANCED 720vh STICKY 36-CARD WEBGL2 STORY RUNWAY (SMOOTH PACING, ZERO DEAD VOID) */}
          <section
            id="top"
            ref={storyRunwayRef}
            className="relative w-full"
            style={{ height: '720vh' }}
          >
            <div className="sticky top-0 h-[100svh] w-full overflow-hidden bg-[#f5f5f7]">
              <PremotioStoryCanvas
                progressRef={storyProgressRef}
                libraryIndexRef={libraryIndexRef}
                introActive={loaded}
              />

              {/* ACT 0: Hero */}
              <div
                className="pointer-events-none absolute inset-0 z-10 text-[#1d1d1f] px-6 md:px-14 pt-[92px] pb-10 flex flex-col justify-between transition-opacity duration-700"
                style={{ opacity: loaded ? heroOpacity : 0 }}
              >
                <div className="flex items-start justify-between gap-4">
                  <h1 className="text-[clamp(3.3rem,6.8vw,6.4rem)] font-normal leading-[0.94] tracking-[-0.045em]">
                    Your Windows
                    <br />
                    PC
                  </h1>

                  <div className="text-right text-[clamp(3.3rem,6.8vw,6.4rem)] font-normal leading-[0.94] tracking-[-0.045em]">
                    Now make
                    <br />
                    it{' '}
                    <span className="inline-flex items-baseline">
                      <span>(</span>
                      <span className="pm-bracket-marquee">
                        <span className="pm-bracket-track">
                          <span className="pm-bracket-word">work</span>
                          <span className="pm-bracket-word">work</span>
                          <span className="pm-bracket-word">work</span>
                          <span className="pm-bracket-word">work</span>
                        </span>
                      </span>
                      <span>)</span>
                    </span>
                  </div>
                </div>

                <div className="relative h-[130px] w-full max-w-[1320px] mx-auto">
                  <p className="absolute left-[22%] top-0 max-w-[260px] text-[13.5px] font-medium leading-[1.35]">
                    Teaches unfamiliar software live on your screen — or clicks, fills forms, and sorts folders for you
                  </p>
                  <p className="absolute left-[43%] top-[52px] max-w-[250px] text-[13.5px] font-medium leading-[1.35]">
                    Gives Claude Code, Codex & Antigravity physical Windows 11 hands via local MCP
                  </p>
                  <p className="absolute left-[62%] top-[98px] max-w-[250px] text-[13.5px] font-medium leading-[1.35]">
                    $0.00 free modes · MIT / Apache-2.0
                  </p>
                </div>
              </div>

              {/* ACT 2: Right-50% "Learn it, or let Opal do it" */}
              <div
                className="absolute inset-y-0 right-0 w-full md:w-1/2 z-20 flex items-center px-8 md:px-16 lg:px-20"
                style={{
                  opacity: startGoodOpacity,
                  pointerEvents: startGoodOpacity > 0.4 ? 'auto' : 'none',
                }}
              >
                <div className="max-w-[500px] w-full">
                  <h2 className="text-[clamp(3.6rem,6.2vw,5.8rem)] font-normal leading-[0.94] tracking-[-0.045em] text-[#1d1d1f]">
                    {(() => {
                      const full = START_HEADLINE_LINES.join('\n');
                      let runningIdx = 0;
                      return START_HEADLINE_LINES.map((line, lIdx) => (
                        <span key={lIdx} className="block">
                          {line.split('').map((ch, cIdx) => {
                            const charFrac = runningIdx / Math.max(1, full.length);
                            runningIdx += 1;
                            const alpha = clamp01((startGoodCharProgress - charFrac * 0.72) / 0.28);
                            return (
                              <span
                                key={cIdx}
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

                  <div className="mt-10 grid grid-cols-1 sm:grid-cols-2 gap-6">
                    <p
                      className="text-[13.5px] font-medium leading-[1.4] text-[#1d1d1f]"
                      style={{ opacity: smoothstep(0.16, 0.22, storyP) }}
                    >
                      Stuck in Blender, Photoshop, or Excel? Opal highlights the exact controls live on screen — or executes the steps itself.
                    </p>
                    <p
                      className="text-[13.5px] font-medium leading-[1.4] text-[#1d1d1f] sm:translate-y-8"
                      style={{ opacity: smoothstep(0.18, 0.24, storyP) }}
                    >
                      Auto-fill 28-field tax & expense forms from local receipts, pausing safely before Submit.
                    </p>
                  </div>

                  <div
                    className="mt-12 flex flex-wrap gap-3"
                    style={{ opacity: smoothstep(0.20, 0.26, storyP) }}
                  >
                    <button
                      type="button"
                      onClick={() => setDownloadModalOpen(true)}
                      className="inline-flex items-center gap-2.5 px-6 py-3.5 rounded-full bg-[#1d1d1f] text-white text-[14px] font-medium hover:bg-black transition-colors cursor-pointer"
                    >
                      <span>Install Opal (Verified)</span>
                      <span aria-hidden="true">→</span>
                    </button>
                  </div>
                </div>
              </div>

              {/* ACT 3: Left Dock-Magnified Millimeter Ruler + 7 Use-Case Modes */}
              <div
                id="capabilities"
                className="absolute inset-y-0 left-0 w-full md:w-[48%] z-20 flex items-center pl-6 md:pl-14 pr-6"
                style={{
                  opacity: libraryOpacity,
                  pointerEvents: libraryOpacity > 0.4 ? 'auto' : 'none',
                }}
              >
                <div className="flex items-center gap-6 md:gap-8">
                  <div
                    className="hidden sm:flex flex-col items-start justify-between h-[64svh] w-7 shrink-0"
                    aria-hidden="true"
                  >
                    {Array.from({ length: totalLibTicks }).map((_, idx) => {
                      const dist = Math.abs(idx - activeLibTickPos);
                      const mag = Math.max(0, 1 - dist / 4.8);
                      const widthPx = 7 + mag * 15;
                      const alpha = 0.22 + mag * 0.78;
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

                  <ul className="flex flex-col justify-between gap-1">
                    {LIBRARY_MODES.map((label, idx) => {
                      const isActive = activeLibraryIdx === idx;
                      return (
                        <li key={label}>
                          <button
                            type="button"
                            onClick={() => scrollToStoryFraction(0.40 + (idx / 6) * 0.39)}
                            className={`flex items-center gap-3.5 text-left text-[clamp(2.9rem,5.2vw,4.7rem)] font-normal leading-[1.02] tracking-[-0.042em] transition-all duration-300 cursor-pointer ${
                              isActive
                                ? 'text-[#1d1d1f] translate-x-1'
                                : 'text-[#98989d] hover:text-[#6e6e73]'
                            }`}
                          >
                            <span
                              aria-hidden="true"
                              className="inline-block overflow-hidden transition-all duration-300"
                              style={{
                                width: isActive ? '0.9em' : '0em',
                                opacity: isActive ? 1 : 0,
                              }}
                            >
                              →
                            </span>
                            <span>{label}</span>
                          </button>
                        </li>
                      );
                    })}
                  </ul>
                </div>
              </div>

              {/* ACT 4: Sweeping Manifesto */}
              <div
                className="pointer-events-none absolute inset-0 pt-16 z-20 flex items-center overflow-hidden text-[#1d1d1f]"
                style={{ opacity: shortcutOpacity }}
              >
                <div
                  className="whitespace-nowrap text-[clamp(4.2rem,8.0vw,7.8rem)] font-normal leading-none tracking-[-0.045em] will-change-transform"
                  style={{
                    transform: `translate3d(${42 - shortcutSweep * 112}vw, 0vh, 0)`,
                  }}
                >
                  Teach me. Fill it. Give every AI agent (hands).
                </div>
              </div>
            </div>
          </section>

          {/* ACT 5 & 6: 4-STEP OPAL STUDIO -> LIQUID GLASS REFRACTION STAGE */}
          <StudioToDistortSection posterUrls={posterUrls} />

          {/* DIVERSE USE-CASE APPLICATIONS BENTO (6 Distinct Visual Screenshots on Overview!) */}
          <section className="relative w-full py-28 px-6 md:px-14 bg-[#f5f5f7]">
            <div className="max-w-[1320px] mx-auto">
              <div className="flex flex-col md:flex-row md:items-end justify-between gap-6 mb-14">
                <div>
                  <div className="text-[13px] font-medium text-[#6e6e73] mb-3">
                    BEYOND CHATBOTS · EVERYDAY & AGENT WORKFLOWS
                  </div>
                  <h2 className="text-[clamp(3.0rem,5.4vw,4.9rem)] font-normal leading-[0.97] tracking-[-0.045em] text-[#1d1d1f]">
                    Built for software you don’t know,
                    <br />
                    forms you hate, and agents that{' '}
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
                  className="inline-flex items-center gap-2.5 px-6 py-3.5 rounded-full bg-white text-[#1d1d1f] text-[14px] font-medium border border-[#e5e5ea] hover:border-[#1d1d1f] transition-colors cursor-pointer shrink-0"
                >
                  <span>View all 24 applications</span>
                  <span aria-hidden="true">→</span>
                </button>
              </div>

              <div className="grid grid-cols-1 md:grid-cols-2 lg:grid-cols-3 gap-6">
                {[
                  OPAL_APPLICATIONS[0],
                  OPAL_APPLICATIONS[3],
                  OPAL_APPLICATIONS[6],
                  OPAL_APPLICATIONS[7],
                  OPAL_APPLICATIONS[5],
                  OPAL_APPLICATIONS[9],
                ].map((app) => (
                  <div
                    key={app.id}
                    onClick={navigate('workflows')}
                    className="group bg-white rounded-[24px] overflow-hidden border border-black/[0.04] shadow-[0_4px_22px_rgba(0,0,0,0.025)] hover:shadow-[0_14px_38px_rgba(0,0,0,0.07)] transition-all cursor-pointer flex flex-col justify-between"
                  >
                    <div>
                      <div className="relative aspect-[16/10] w-full bg-[#0c0d11] overflow-hidden">
                        <img
                          src={app.image}
                          alt={app.title}
                          loading="lazy"
                          className="w-full h-full object-cover group-hover:scale-[1.02] transition-transform duration-500"
                        />
                        <span className="absolute top-3 left-3 px-2.5 py-1 rounded-full bg-black/78 text-white text-[11px] font-medium backdrop-blur-md">
                          {app.modeBadge}
                        </span>
                        <span className="absolute top-3 right-3 px-2.5 py-1 rounded-full bg-white/92 text-[#1d1d1f] text-[11px] font-semibold tabular">
                          {app.timeSaved}
                        </span>
                      </div>
                      <div className="p-6">
                        <div className="text-[11.5px] font-medium text-[#8e8e93] mb-1.5">
                          {app.apps}
                        </div>
                        <h3 className="text-[21px] font-normal leading-[1.15] tracking-[-0.025em] text-[#1d1d1f] mb-2">
                          {app.title}
                        </h3>
                        <p className="text-[13.5px] leading-[1.48] text-[#6e6e73]">
                          {app.desc}
                        </p>
                      </div>
                    </div>
                  </div>
                ))}
              </div>
            </div>
          </section>

          {/* ACT 7: "Connect your AI agent through → MCP" */}
          <McpStudioSection posterUrls={posterUrls} />

          {/* ACT 8: WINDOWS 11 VIRTUAL SCREEN & BACKGROUND ISOLATION */}
          <EveryDeviceSection />

          {/* ACT 9: 16-FILM OPUS 60-FPS LIVE CINEMA PLAYER */}
          <OpusCinemaSection onOpenAllWorkflows={navigate('workflows')} />

          {/* ACT 9.5: REAL-WORLD TIME SAVED & HARDWARE ENGINEERING BAND */}
          <section className="relative w-full py-24 md:py-32 px-6 md:px-14 bg-white border-y border-black/[0.05]">
            <div className="max-w-[1320px] mx-auto">
              <div className="grid grid-cols-1 lg:grid-cols-12 gap-10 items-end mb-14">
                <div className="lg:col-span-7">
                  <div className="text-[12.5px] font-semibold uppercase tracking-[0.08em] text-[#6e6e73] mb-3">
                    MEASURED ON REAL WINDOWS 11 HARDWARE
                  </div>
                  <h2 className="text-[clamp(2.9rem,5.2vw,4.7rem)] font-normal leading-[0.97] tracking-[-0.045em] text-[#1d1d1f]">
                    Built for speed, privacy,
                    <br />
                    and zero wasted{' '}
                    <span className="inline-flex items-baseline">
                      <span>(</span>
                      <span>hours</span>
                      <span>)</span>
                    </span>
                  </h2>
                </div>
                <p className="lg:col-span-5 text-[15px] leading-[1.52] text-[#515154]">
                  No Electron bloat, no cloud screenshot servers, and no fragile browser extensions.
                  Every number below is measured on a mixed-DPI dual-monitor Windows 11 workstation
                  running pure Rust + .NET 10.
                </p>
              </div>

              <div className="grid grid-cols-1 sm:grid-cols-2 lg:grid-cols-4 gap-5">
                {[
                  {
                    stat: '0.0 px',
                    label: 'Mixed-DPI Cursor Drift',
                    detail: 'PerMonitorV2 coordinate math across 100% ultrawide + 200% HiDPI laptop displays.',
                  },
                  {
                    stat: '10.7 ms',
                    label: 'Hardware Mouse Yield',
                    detail: 'Nudge your physical mouse 12 px or tap Esc twice — WH_MOUSE_LL halts Opal instantly.',
                  },
                  {
                    stat: '147 ms',
                    label: 'HUD-Free DWM Capture',
                    detail: 'WDA_EXCLUDEFROMCAPTURE hides the Dynamic Island from every screenshot automatically.',
                  },
                  {
                    stat: '42 min',
                    label: 'Daily Admin Compressed',
                    detail: 'Forms, invoice tables, folder sorting, and legacy Win32 entry finished in under a minute.',
                  },
                ].map((m) => (
                  <div
                    key={m.label}
                    className="rounded-[22px] bg-[#f5f5f7] border border-black/[0.04] p-7 flex flex-col justify-between min-h-[220px]"
                  >
                    <div className="text-[clamp(2.6rem,4vw,3.4rem)] font-normal tracking-[-0.04em] leading-none text-[#1d1d1f] tabular">
                      {m.stat}
                    </div>
                    <div className="mt-6">
                      <div className="text-[15px] font-semibold text-[#1d1d1f] mb-1.5">{m.label}</div>
                      <p className="text-[13px] leading-[1.48] text-[#6e6e73]">{m.detail}</p>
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
                  <span className="w-2 h-2 rounded-full bg-[#30d158]" />
                  <span>100% FREE · MIT / APACHE-2.0 · NO SUBSCRIPTION</span>
                </div>
                <h2 className="text-[clamp(3.2rem,6vw,5.4rem)] font-normal leading-[0.98] tracking-[-0.045em] text-[#1d1d1f]">
                  Completely free.
                  <br />
                  Open source forever.
                </h2>
                <p className="mt-6 text-[15px] font-medium leading-[1.5] text-[#515154]">
                  Opal has no Pro tier, no paywall, and no account sign-up.
                  <br />
                  Pick whichever $0.00 backend fits your Windows 11 setup:
                </p>
              </div>

              <div className="mt-14 grid grid-cols-1 md:grid-cols-3 gap-6">
                <div className="bg-white rounded-[24px] p-8 md:p-9 flex flex-col justify-between min-h-[500px] shadow-[0_4px_20px_rgba(0,0,0,0.025)]">
                  <div>
                    <div className="text-[13px] font-medium text-[#6e6e73] mb-3">Mode 01 · Local & Offline</div>
                    <h3 className="text-[36px] font-normal leading-[1.06] tracking-[-0.035em] text-[#1d1d1f] mb-8">
                      100% private
                    </h3>
                    <div className="flex items-baseline gap-2.5">
                      <span className="text-[64px] font-normal leading-none tracking-[-0.04em] tabular text-[#1d1d1f]">
                        Free
                      </span>
                      <span className="text-[14px] text-[#8e8e93] tabular">$0 · No key</span>
                    </div>

                    <ul className="mt-8 divide-y divide-[#f0f0f2] border-t border-b border-[#f0f0f2] text-[14px] font-medium text-[#1d1d1f]">
                      <li className="py-3.5">Select Free Local Mode in 30s popup</li>
                      <li className="py-3.5">Runs on local Ollama (Qwen3-VL)</li>
                      <li className="py-3.5">Offline local Whisper speech input</li>
                      <li className="py-3.5">Zero bytes leave your Windows PC</li>
                      <li className="py-3.5">Software coach, forms & Virtual Screen</li>
                    </ul>
                  </div>

                  <div className="mt-9">
                    <button
                      type="button"
                      onClick={() => {
                        setModalMode('free');
                        setDownloadModalOpen(true);
                      }}
                      className="inline-flex items-center gap-2.5 px-6 py-3.5 rounded-full bg-white text-[#1d1d1f] text-[14px] font-medium border border-[#e5e5ea] hover:border-[#1d1d1f] transition-colors cursor-pointer"
                    >
                      <span>Download Free Mode</span>
                      <span aria-hidden="true">→</span>
                    </button>
                  </div>
                </div>

                <div className="bg-white rounded-[24px] p-8 md:p-9 flex flex-col justify-between min-h-[500px] shadow-[0_4px_20px_rgba(0,0,0,0.025)]">
                  <div>
                    <div className="text-[13px] font-medium text-[#6e6e73] mb-3">Mode 02 · Hands for AI Agents</div>
                    <h3 className="text-[36px] font-normal leading-[1.06] tracking-[-0.035em] text-[#1d1d1f] mb-8">
                      MCP & CLI bridge
                    </h3>
                    <div className="flex items-baseline gap-2.5">
                      <span className="text-[64px] font-normal leading-none tracking-[-0.04em] tabular text-[#1d1d1f]">
                        Free
                      </span>
                      <span className="text-[14px] text-[#8e8e93] tabular">$0 · Local stdio</span>
                    </div>

                    <ul className="mt-8 divide-y divide-[#f0f0f2] border-t border-b border-[#f0f0f2] text-[14px] font-medium text-[#1d1d1f]">
                      <li className="py-3.5">Local Rust deskdive mcp (with desktop_batch)</li>
                      <li className="py-3.5">Plugs into Antigravity, Claude Code & Codex</li>
                      <li className="py-3.5">Live step progress ring in Dynamic Island</li>
                      <li className="py-3.5">Isolated 1920×1080 Virtual Screen mode</li>
                      <li className="py-3.5">Operates legacy Win32 apps without APIs</li>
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

                <div className="bg-white rounded-[24px] p-8 md:p-9 flex flex-col justify-between min-h-[500px] border border-[#1d1d1f] shadow-[0_8px_30px_rgba(0,0,0,0.04)]">
                  <div>
                    <div className="text-[13px] font-medium text-[#6e6e73] mb-3">Mode 03 · 24 kHz Live Voice</div>
                    <h3 className="text-[36px] font-normal leading-[1.06] tracking-[-0.035em] text-[#1d1d1f] mb-8">
                      Bring your own free key
                    </h3>
                    <div className="flex items-baseline gap-2.5">
                      <span className="text-[64px] font-normal leading-none tracking-[-0.04em] tabular text-[#1d1d1f]">
                        Free
                      </span>
                      <span className="text-[14px] text-[#8e8e93] tabular">AI Studio Free Tier</span>
                    </div>

                    <ul className="mt-8 divide-y divide-[#f0f0f2] border-t border-b border-[#f0f0f2] text-[14px] font-medium text-[#1d1d1f]">
                      <li className="py-3.5">24 kHz natural duplex voice & barge-in</li>
                      <li className="py-3.5">Built-in Flow Dictation into any app (Ctrl+Shift+D)</li>
                      <li className="py-3.5">Customizable Dynamic Island (Minimal · Blank · Battery · Clock · Hide)</li>
                      <li className="py-3.5">37 ms dual-clipboard region capture (PNG + DIB)</li>
                      <li className="py-3.5">102 FPS zero-shader Liquid Glass · key stays local</li>
                    </ul>
                  </div>

                  <div className="mt-9">
                    <button
                      type="button"
                      onClick={() => {
                        setModalMode('voice');
                        setDownloadModalOpen(true);
                      }}
                      className="inline-flex items-center gap-2.5 px-6 py-3.5 rounded-full bg-[#1d1d1f] text-white text-[14px] font-medium hover:bg-black transition-colors cursor-pointer"
                    >
                      <span>Download Opal Free</span>
                      <span aria-hidden="true">→</span>
                    </button>
                  </div>
                </div>
              </div>

              <p className="mt-8 text-center text-[12.5px] text-[#8e8e93]">
                Opal itself is always $0.00 under MIT / Apache-2.0. You only ever pay Google directly if you exceed Google AI Studio’s free tier on your own key.
              </p>
            </div>
          </section>

          {/* ACT 11: FINAL CTA WITH ORBITING 3D RING */}
          <FinalOrbitCta
            onOpenDownload={() => setDownloadModalOpen(true)}
            onOpenArchitecture={navigate('architecture')}
          />
        </>
      )}

      {route === 'workflows' && (
        <WorkflowsPage onOpenDownload={() => setDownloadModalOpen(true)} />
      )}
      {route === 'architecture' && <ArchitecturePage />}
      {route === 'pricing' && (
        <PricingPage onOpenDownload={() => setDownloadModalOpen(true)} />
      )}
      {route === 'docs' && (
        <SetupAndCreditsPage onOpenDownload={() => setDownloadModalOpen(true)} />
      )}
      {route === 'notfound' && (
        <NotFoundPage
          posterUrls={posterUrls}
          onGoHome={navigate('overview')}
          onGoWorkflows={navigate('workflows')}
          onOpenDownload={() => setDownloadModalOpen(true)}
        />
      )}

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
                Core pure-Rust computer-use & MCP engine powered by{' '}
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
              <div className="text-[#8e8e93] mb-3">Pages</div>
              <div className="flex flex-col gap-2">
                <RollLink href="/" onClick={navigate('overview')} className="text-white/90 hover:text-white">
                  Overview
                </RollLink>
                <RollLink href="/workflows" onClick={navigate('workflows')} className="text-white/90 hover:text-white">
                  16 Demos & 24 Apps
                </RollLink>
                <RollLink href="/architecture" onClick={navigate('architecture')} className="text-white/90 hover:text-white">
                  Architecture
                </RollLink>
                <RollLink href="/pricing" onClick={navigate('pricing')} className="text-white/90 hover:text-white">
                  100% Free
                </RollLink>
                <RollLink href="/docs" onClick={navigate('docs')} className="text-white/90 hover:text-white">
                  Setup & Credits
                </RollLink>
                <RollLink href="/404" onClick={navigate('notfound')} className="text-white/75 hover:text-white">
                  404 Playground
                </RollLink>
              </div>
            </div>

            <div className="md:col-span-2 text-[14px] space-y-2.5">
              <div className="text-[#8e8e93] mb-3">Open Source</div>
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
                <RollLink
                  href="/sitemap.xml"
                  target="_blank"
                  rel="noreferrer"
                  className="text-white/90 hover:text-white"
                >
                  Sitemap.xml
                </RollLink>
              </div>
            </div>

            <div className="md:col-span-2 text-[14px] space-y-2.5">
              <div className="text-[#8e8e93] mb-3">Specs & Domain</div>
              <div className="flex flex-col gap-2 text-white/80">
                <span>opalbridge.ch</span>
                <span>MIT OR Apache-2.0</span>
                <span>Windows 11 x64</span>
                <span>.NET 10 + Rust 1.89</span>
                <span>0.0 px Mixed-DPI</span>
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

          <div className="pt-8 flex flex-col sm:flex-row items-start sm:items-center justify-between gap-3 text-[13px] text-[#8e8e93]">
            <span>© 2026 Opal Bridge (opalbridge.ch) · Open Source (MIT / Apache-2.0)</span>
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

      {/* ─── VERIFIED ZERO-SMARTSCREEN DOWNLOAD & 30s POPUP MODAL ─── */}
      {downloadModalOpen && (
        <div
          className="fixed inset-0 z-[90] bg-black/45 backdrop-blur-md flex items-center justify-center p-6"
          onClick={() => setDownloadModalOpen(false)}
        >
          <div
            className="w-full max-w-[520px] rounded-[24px] bg-white p-8 shadow-2xl border border-black/10"
            onClick={(e) => e.stopPropagation()}
          >
            <div className="flex items-center justify-between mb-5">
              <div className="flex items-center gap-2.5">
                <OpalMark size={28} />
                <span className="text-[18px] font-semibold tracking-tight">opal v1.7.0</span>
              </div>
              <button
                type="button"
                onClick={() => setDownloadModalOpen(false)}
                className="w-8 h-8 rounded-full bg-[#f5f5f7] text-[#1d1d1f] flex items-center justify-center hover:bg-[#e5e5ea] cursor-pointer"
                aria-label="Close"
              >
                ✕
              </button>
            </div>

            <h3 className="text-[27px] font-normal tracking-[-0.03em] leading-tight text-[#1d1d1f]">
              Verified Windows 11 install in 30 seconds
            </h3>
            <p className="mt-2 text-[13.5px] text-[#6e6e73] leading-relaxed">
              Use the SHA-256 verified PowerShell installer to launch Opal Setup directly without browser SmartScreen false-positive blocks:
            </p>

            {/* Primary Zero-SmartScreen 1-Line Verified Command */}
            <div className="mt-4 rounded-[16px] bg-[#161618] text-[#f5f5f7] p-3.5 flex items-center justify-between gap-3">
              <code className="text-[12.5px] truncate">{INSTALL_PS1}</code>
              <button
                type="button"
                onClick={() => {
                  navigator.clipboard?.writeText(INSTALL_PS1);
                  setCopiedPs1(true);
                  window.setTimeout(() => setCopiedPs1(false), 2000);
                }}
                className="px-3.5 py-1.5 rounded-full bg-white text-[#1d1d1f] text-[12px] font-semibold shrink-0 cursor-pointer hover:bg-white/90"
              >
                {copiedPs1 ? 'Copied ✓' : 'Copy'}
              </button>
            </div>

            {/* Mode Preview inside Modal */}
            <div className="mt-4 grid grid-cols-2 gap-2.5">
              <button
                type="button"
                onClick={() => setModalMode('free')}
                className={`text-left p-3 rounded-[15px] border transition-all cursor-pointer ${
                  modalMode === 'free'
                    ? 'border-[#1d1d1f] bg-[#f5f5f7]'
                    : 'border-[#e5e5ea] bg-white hover:border-[#1d1d1f]/40'
                }`}
              >
                <div className="text-[12px] font-semibold text-[#1d1d1f] tabular">$0.00 Forever</div>
                <div className="text-[11.5px] text-[#6e6e73] mt-0.5">Local Ollama & MCP</div>
              </button>
              <button
                type="button"
                onClick={() => setModalMode('voice')}
                className={`text-left p-3 rounded-[15px] border transition-all cursor-pointer ${
                  modalMode === 'voice'
                    ? 'border-[#1d1d1f] bg-[#f5f5f7]'
                    : 'border-[#e5e5ea] bg-white hover:border-[#1d1d1f]/40'
                }`}
              >
                <div className="text-[12px] font-semibold text-[#1d1d1f]">24 kHz Live Voice</div>
                <div className="text-[11.5px] text-[#6e6e73] mt-0.5">Free AI Studio Key</div>
              </button>
            </div>

            <div className="mt-3 rounded-[13px] bg-[#f5f5f7] px-3.5 py-2.5 text-[12px] text-[#1d1d1f]">
              {modalMode === 'free'
                ? 'Popup Step: Select “100% Free Local Mode ($0.00 Forever)” → Click Finish & Start Opal.'
                : 'Popup Step: Paste your free AI Studio key → Rear mouse button for Live Voice, Ctrl+Shift+D for Flow Dictation anywhere.'}
            </div>

            <div className="mt-5 grid grid-cols-2 gap-2.5">
              <a
                href={EXE_DOWNLOAD_URL}
                className="py-3 px-4 rounded-full bg-[#1d1d1f] text-white text-[13px] font-medium hover:bg-black transition-colors text-center"
              >
                Opal-Setup.exe ↓
              </a>
              <a
                href={ZIP_DOWNLOAD_URL}
                className="py-3 px-4 rounded-full bg-[#f5f5f7] text-[#1d1d1f] text-[13px] font-medium hover:bg-[#e5e5ea] transition-colors text-center"
              >
                Portable .zip (No MOTW) ↓
              </a>
            </div>
            <p className="mt-3 text-[11.5px] leading-relaxed text-[#6e6e73]">
              Direct .exe download: if Windows SmartScreen appears before SignPath Foundation OSS signing completes, click{' '}
              <span className="text-[#1d1d1f] font-medium">More info → Run anyway</span> or run the verified PowerShell installer above.
            </p>
          </div>
        </div>
      )}
    </div>
  );
}
