import React, { useEffect, useRef, useState } from 'react';
import {
  getDownloadUrls,
  OPAL_APPLICATIONS,
  OPAL_INTERACTIVE_DEMOS,
  OpalAudience,
} from '../data/opalFilms';
import { claimMedia, releaseMedia } from '../mediaBus';

export type OpalRoute =
  | 'overview'
  | 'workflows'
  | 'architecture'
  | 'pricing'
  | 'docs'
  | 'notfound';

const INSTALL_CMD = 'irm https://opalbridge.ch/install.ps1 | iex';
const DEFAULT_X64_URLS = getDownloadUrls('x64');

const WORKFLOWS_PROMPT_MEDIA_ID = 'workflows-prompt';
const WORKFLOWS_FILM_MEDIA_ID = 'workflows-film';

export const WorkflowsPage: React.FC<{ onOpenDownload: () => void }> = ({
  onOpenDownload,
}) => {
  const [filter, setFilter] = useState<'All' | OpalAudience>('All');
  const [activeControlKey, setActiveControlKey] = useState<string | null>(null);
  const audioRef = useRef<HTMLAudioElement | null>(null);
  const videoRef = useRef<HTMLVideoElement | null>(null);

  const visibleApps =
    filter === 'All'
      ? OPAL_APPLICATIONS
      : OPAL_APPLICATIONS.filter((a) => a.category === filter);

  const stopPromptAudio = () => {
    if (audioRef.current) {
      audioRef.current.onended = null;
      audioRef.current.onerror = null;
      audioRef.current.pause();
    }
    releaseMedia(WORKFLOWS_PROMPT_MEDIA_ID);
    setActiveControlKey(null);
  };

  useEffect(() => {
    return () => {
      stopPromptAudio();
      audioRef.current = null;
      releaseMedia(WORKFLOWS_FILM_MEDIA_ID);
    };
  }, []);

  const togglePromptAudio = (controlKey: string, src: string) => {
    try {
      if (!audioRef.current) audioRef.current = new Audio();
      const a = audioRef.current;
      if (activeControlKey === controlKey && !a.paused) {
        stopPromptAudio();
        return;
      }
      a.pause();
      a.src = src;
      a.onended = () => {
        setActiveControlKey(null);
        releaseMedia(WORKFLOWS_PROMPT_MEDIA_ID);
      };
      a.onerror = () => {
        setActiveControlKey(null);
        releaseMedia(WORKFLOWS_PROMPT_MEDIA_ID);
      };
      claimMedia(WORKFLOWS_PROMPT_MEDIA_ID, () => {
        a.pause();
        setActiveControlKey(null);
      });
      setActiveControlKey(controlKey);
      a.play().catch(() => {
        setActiveControlKey(null);
        releaseMedia(WORKFLOWS_PROMPT_MEDIA_ID);
      });
    } catch {
      setActiveControlKey(null);
      releaseMedia(WORKFLOWS_PROMPT_MEDIA_ID);
    }
  };

  return (
    <div className="pt-[118px] pb-28 px-6 md:px-14 bg-[#f5f5f7] min-h-screen">
      <div className="max-w-[1320px] mx-auto">
        {/* Editorial Hero */}
        <div className="grid grid-cols-1 lg:grid-cols-12 gap-10 items-end pb-12 border-b border-black/[0.08]">
          <div className="lg:col-span-8">
            <div className="text-[12.5px] font-semibold uppercase tracking-[0.08em] text-[#6e6e73] mb-4">
              LOCAL WHISPER FLOW · LIVE SPOTLIGHT · REAL WINDOWS 11 DEMOS
            </div>
            <h1 className="text-[clamp(3.2rem,6.2vw,5.6rem)] font-normal leading-[0.95] tracking-[-0.045em] text-[#1d1d1f]">
              Spoken prompt first.
              <br />
              Real Windows{' '}
              <span className="inline-flex items-baseline">
                <span>(</span>
                <span>action</span>
                <span>)</span>
              </span>
            </h1>
          </div>
          <div className="lg:col-span-4 space-y-3">
            <p className="text-[14px] font-medium leading-[1.5] text-[#515154]">
              Every workflow below uses genuine 1:1 Windows 11 renders — from offline faster-whisper dictation and live screen highlighting to isolated Virtual Screen automation.
            </p>
          </div>
        </div>

        {/* Featured Official 16:9 V4 Launch Film */}
        <div className="mt-10 rounded-[24px] bg-[#090a0f] border border-black/15 shadow-[0_24px_65px_rgba(0,0,0,0.18)] overflow-hidden">
          <div className="px-6 py-4 border-b border-white/10 flex flex-wrap items-center justify-between gap-3">
            <div className="flex items-center gap-2.5">
              <span className="w-2 h-2 rounded-full bg-[#38bdf8]" />
              <span className="text-[14px] font-medium text-white">
                Official Opal Launch Film (1080p · Charon Voiceover + Lyria Score)
              </span>
            </div>
            <span className="text-[11.5px] font-mono text-[#7dd3fc]">
              Opal Flow · Gmail · Ledger · Explorer · Excel · Agents
            </span>
          </div>
          <div className="aspect-video w-full bg-black">
            <video
              ref={videoRef}
              src="/opal/v4/opal_official_film.mp4"
              poster="/opal/v4/v4_02_flow_studio.jpg"
              controls
              playsInline
              onPlay={() =>
                claimMedia(WORKFLOWS_FILM_MEDIA_ID, () => {
                  videoRef.current?.pause();
                })
              }
              onPause={() => releaseMedia(WORKFLOWS_FILM_MEDIA_ID)}
              onEnded={() => releaseMedia(WORKFLOWS_FILM_MEDIA_ID)}
              className="w-full h-full object-contain"
            />
          </div>
        </div>

        {/* Filter Bar */}
        <div
          className="mt-12 flex flex-wrap items-center p-1.5 rounded-2xl sm:rounded-full bg-white shadow-[0_6px_24px_rgba(0,0,0,0.05)] border border-black/[0.05] w-fit gap-1"
          role="group"
          aria-label="Filter workflow cards"
        >
          {(
            [
              'All',
              'Whisper Flow',
              'Live Spotlight',
              'Auto-Fill & Forms',
              'Hands for Agents',
              'Virtual Screen',
              '$0 & Security',
            ] as const
          ).map((tab) => (
            <button
              key={tab}
              type="button"
              aria-pressed={filter === tab}
              onClick={() => setFilter(tab)}
              className={`px-4 py-1.5 rounded-full text-[13px] font-medium transition-all cursor-pointer ${
                filter === tab
                  ? 'bg-[#1d1d1f] text-white'
                  : 'text-[#6e6e73] hover:text-[#1d1d1f]'
              }`}
            >
              {tab}
            </button>
          ))}
        </div>

        {/* REAL FILM-GRADE APPLICATIONS GRID */}
        <div className="mt-10 grid grid-cols-1 md:grid-cols-2 lg:grid-cols-3 gap-6">
          {visibleApps.map((app) => {
            const controlKey = `card:${app.id}`;
            const isPlaying = activeControlKey === controlKey;
            return (
              <div
                key={app.id}
                className="bg-white rounded-[22px] overflow-hidden border border-black/[0.05] shadow-[0_4px_22px_rgba(0,0,0,0.03)] flex flex-col justify-between"
              >
                <div>
                  <div className="relative aspect-[16/10] w-full bg-[#090a0f] overflow-hidden flex items-center justify-center">
                    <img
                      src={app.image}
                      alt={app.title}
                      loading="lazy"
                      className={`w-full h-full ${
                        app.isPortrait ? 'object-contain p-2 bg-[#090a0f]' : 'object-cover'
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
                    <div className="rounded-[12px] bg-[#f5f5f7] px-3.5 py-2.5 mb-3 text-[12px] text-[#1d1d1f]">
                      <span className="text-[#6e6e73] font-medium">Spoken prompt: </span>
                      “{app.spokenPrompt}”
                    </div>
                    <button
                      type="button"
                      aria-pressed={isPlaying}
                      onClick={() => togglePromptAudio(controlKey, app.promptAudio)}
                      className="inline-flex items-center gap-2 px-3.5 py-1.5 rounded-full bg-[#090a0f] text-white text-[12px] font-medium hover:bg-black cursor-pointer"
                    >
                      <span className="w-1.5 h-1.5 rounded-full bg-[#38bdf8]" />
                      <span>{isPlaying ? '■ Stop Prompt Audio' : '▶ Play Spoken Prompt'}</span>
                    </button>
                  </div>
                </div>
              </div>
            );
          })}
        </div>

        {/* SPOKEN PROMPT INDEX TABLE */}
        <div className="mt-16 bg-white rounded-[24px] p-8 border border-black/[0.06]">
          <div className="flex flex-wrap items-baseline justify-between gap-4 mb-6">
            <h2 className="text-[26px] font-normal tracking-[-0.03em] text-[#1d1d1f]">
              Spoken-Prompt Library (Charon Studio Audio)
            </h2>
            <span className="text-[12.5px] font-mono text-[#6e6e73]">
              6 interactive two-phase scenarios
            </span>
          </div>
          <div className="divide-y divide-[#f0f0f2]">
            {OPAL_INTERACTIVE_DEMOS.map((d) => {
              const controlKey = `row:${d.id}`;
              const isPlaying = activeControlKey === controlKey;
              return (
                <div key={d.id} className="py-4 flex flex-col sm:flex-row sm:items-center justify-between gap-3">
                  <div>
                    <div className="text-[11.5px] font-mono text-[#0369a1]">{d.num} · {d.category}</div>
                    <div className="text-[15px] font-medium text-[#1d1d1f] mt-0.5">“{d.spokenPrompt}”</div>
                  </div>
                  <button
                    type="button"
                    aria-pressed={isPlaying}
                    onClick={() => togglePromptAudio(controlKey, d.promptAudio)}
                    className="px-4 py-2 rounded-full bg-[#f5f5f7] text-[#1d1d1f] text-[12px] font-medium hover:bg-[#e5e5ea] shrink-0 cursor-pointer"
                  >
                    {isPlaying ? '■ Stop' : '▶ Hear Prompt'}
                  </button>
                </div>
              );
            })}
          </div>
        </div>

        {/* Bottom CTA Bar */}
        <div className="mt-12 bg-[#090a0f] text-white rounded-[24px] p-8 md:p-10 flex flex-col md:flex-row items-start md:items-center justify-between gap-6">
          <div>
            <h3 className="text-[30px] font-normal tracking-[-0.035em] text-white">
              Run Opal v2.0 natively on your Windows PC
            </h3>
            <p className="text-[14px] text-white/70 mt-1">
              23.9 MB RAM · Local Whisper Flow · Windows x64, ARM64 &amp; x86 · DPAPI encrypted.
            </p>
          </div>
          <button
            type="button"
            onClick={onOpenDownload}
            className="inline-flex items-center gap-2.5 px-6 py-3.5 rounded-full bg-white text-[#090a0f] text-[14px] font-semibold hover:bg-white/90 transition-colors cursor-pointer shrink-0"
          >
            <span>Install Opal Free</span>
            <span aria-hidden="true">→</span>
          </button>
        </div>
      </div>
    </div>
  );
};

export const ArchitecturePage: React.FC = () => {
  const subsystems = [
    {
      num: '01',
      title: '23.9 MB .NET 10 Monochrome Liquid Glass HUD',
      metric: '23.9 MB WS · Workstation GC',
      body: 'Opal’s Dynamic Island runs as a pure native .NET 10 WPF process with Workstation GC, TieredPGO, clipped 12×8 px ambient edge sampling (replacing heavy full-screen PrintWindow captures), and automatic idle working-set trimming.',
      points: [
        'Measured 91.7% working-set RAM drop (288.4 MB → 23.9 MB) with zero animation jank',
        'Pure monochrome Black & White aesthetic with restrained Sky-Blue (#38BDF8) active switches',
        'FullscreenWatcher auto-hides the HUD during DirectX/Vulkan games and fullscreen video',
      ],
    },
    {
      num: '02',
      title: 'Opal Flow — Built-In Local Offline Whisper Engine',
      metric: '$0 Offline · faster-whisper',
      body: 'A complete open-source Wispr Flow alternative integrated natively into Opal. Dictate into any Windows app with Smart AI Cleanup, Swiss German → High German conversion, custom dictionary, voice snippets, and opt-in speech editing over highlighted text.',
      points: [
        'Runs 100% locally via faster-whisper (base / small / medium / large-v3-turbo) with 0 cloud bytes',
        'App-aware writing tone (Auto per App, Casual, Professional, Verbatim) & clipboard preservation',
        'Optional Gemini Transcribe 1 or Groq Whisper v3 Turbo cloud fallback with DPAPI-encrypted keys',
      ],
    },
    {
      num: '03',
      title: 'Real-Time highlight_on_screen Spotlight & Obsidian Cursor',
      metric: '< 2 ms Overlay · 0.0 px Drift',
      body: 'DeskDive’s live voice loop exposes a native highlight_on_screen tool so Opal never hallucinates marking an area — it emits exact pixel coordinates to OpalSpotlightWindow, drawing a click-through pulsing Liquid Glass frame and gliding the compact rounded Obsidian Cursor straight to the button.',
      points: [
        'Spans asymmetric mixed-DPI multi-monitor virtual desktops with 0.0 px coordinate error',
        'Hard anti-hallucination system prompt forces real tool invocation whenever asked to point or mark',
        'Complete Opal self-context baked into the live system prompt (Simon Eggert, @lymvista/DeskDive, Opal Flow)',
      ],
    },
    {
      num: '04',
      title: 'Universal Mouse Auto-Detector & Live Global Shortcuts',
      metric: 'All Mice · Zero Restart',
      body: 'Dedicated high-priority WH_MOUSE_LL + WH_KEYBOARD_LL thread supports every mouse (Logitech Options+/G-Hub, Razer Synapse, Corsair iCUE, SteelSeries GG, generic 5-button, middle button) via 1-click live button capture plus 5 live-rebindable global keyboard shortcuts.',
      points: [
        'Click Detect Button in Controls tab → press any physical mouse button or vendor-remapped virtual key',
        'Rebinds Show/Hide Island, Opal Voice, Flow Dictation, Obsidian Cursor, and Virtual Screen live',
        '10.74 ms physical mouse nudge takeover hook prevents ever fighting the AI for your cursor',
      ],
    },
    {
      num: '05',
      title: 'Bombproof Local Security & Multi-Arch (x64 · ARM64 · x86)',
      metric: 'DPAPI · NTFS ACLs · 0 Ports',
      body: 'Opal exposes zero TCP/UDP network listeners. API keys are encrypted at rest via Windows DPAPI (DataProtectionScope.CurrentUser), config directories are hardened to CurrentUser + SYSTEM NTFS ACLs only, and all P/Invoke calls are architecture-safe across Windows x64, ARM64, and x86.',
      points: [
        'Transparent DPAPI encryption (dpapi:<base64>) ensures zero plaintext API keys ever touch disk',
        'Strict per-user NTFS ACLs applied automatically on %LOCALAPPDATA%\\Opal & ~/.config/deskdive',
        'Native CI matrix & verified compiles for win-x64, win-arm64 (Snapdragon X), and win-x86',
      ],
    },
  ];

  return (
    <div className="pt-[118px] pb-28 px-6 md:px-14 bg-[#f5f5f7] min-h-screen">
      <div className="max-w-[1320px] mx-auto">
        <div className="max-w-[880px] pb-14 border-b border-black/[0.08]">
          <div className="text-[12.5px] font-semibold uppercase tracking-[0.08em] text-[#6e6e73] mb-4">
            SYSTEMS ARCHITECTURE · .NET 10 + RUST · X64 / ARM64 / X86
          </div>
          <h1 className="text-[clamp(3.2rem,6.2vw,5.8rem)] font-normal leading-[0.95] tracking-[-0.045em] text-[#1d1d1f]">
            How Opal works
            <br />
            under the{' '}
            <span className="inline-flex items-baseline">
              <span>(</span>
              <span>glass</span>
              <span>)</span>
            </span>
          </h1>
          <p className="mt-6 text-[15px] font-medium leading-[1.52] text-[#515154] max-w-[680px]">
            Two ultra-lean native Windows binaries working together: a 23.9 MB .NET 10 monochrome Dynamic Island + Whisper Flow HUD on top, and @lymvista’s pure-Rust DeskDive engine underneath.
          </p>
        </div>

        <div className="mt-10 grid grid-cols-2 md:grid-cols-5 gap-4">
          {[
            { k: 'Measured RAM', v: '23.9 MB', s: 'Workstation GC + trim' },
            { k: 'Cursor Drift', v: '0.0 px', s: 'Mixed-DPI PerMonitorV2' },
            { k: 'Spotlight', v: '< 2 ms', s: 'highlight_on_screen' },
            { k: 'Network Surface', v: '0 Ports', s: 'DPAPI + NTFS ACLs' },
            { k: 'Architectures', v: '3 Arch', s: 'Win x64 · ARM64 · x86' },
          ].map((b) => (
            <div
              key={b.k}
              className="bg-white rounded-[20px] p-6 border border-black/[0.05] shadow-[0_4px_20px_rgba(0,0,0,0.025)]"
            >
              <div className="text-[12px] font-medium text-[#6e6e73]">{b.k}</div>
              <div className="text-[34px] font-normal tracking-[-0.04em] tabular text-[#1d1d1f] mt-2">
                {b.v}
              </div>
              <div className="text-[12px] text-[#6e6e73] mt-1">{b.s}</div>
            </div>
          ))}
        </div>

        <div className="mt-10 space-y-6">
          {subsystems.map((sub) => (
            <div
              key={sub.num}
              className="bg-white rounded-[24px] p-8 md:p-10 border border-black/[0.05] grid grid-cols-1 lg:grid-cols-12 gap-8"
            >
              <div className="lg:col-span-5">
                <div className="flex items-center gap-3 mb-4">
                  <span className="px-2.5 py-0.5 rounded-full bg-[#090a0f] text-white text-[12px] font-mono">
                    {sub.num}
                  </span>
                  <span className="px-3 py-0.5 rounded-full bg-[#f5f5f7] text-[12px] font-mono text-[#0369a1]">
                    {sub.metric}
                  </span>
                </div>
                <h2 className="text-[28px] font-normal leading-[1.1] tracking-[-0.03em] text-[#1d1d1f]">
                  {sub.title}
                </h2>
              </div>

              <div className="lg:col-span-7 space-y-5">
                <p className="text-[14.5px] leading-[1.58] text-[#1d1d1f]">{sub.body}</p>
                <ul className="divide-y divide-[#f0f0f2] border-t border-b border-[#f0f0f2] text-[13.5px] font-medium text-[#515154]">
                  {sub.points.map((pt) => (
                    <li key={pt} className="py-3 flex items-center gap-2.5">
                      <span className="text-[#0369a1]" aria-hidden="true">→</span>
                      <span>{pt}</span>
                    </li>
                  ))}
                </ul>
              </div>
            </div>
          ))}
        </div>
      </div>
    </div>
  );
};

export const PricingPage: React.FC<{ onOpenDownload: () => void }> = ({ onOpenDownload }) => {
  const [tasksPerMonth, setTasksPerMonth] = useState(350);
  const byokMonthly = (tasksPerMonth * 0.0032).toFixed(2);
  const hoursSaved = ((tasksPerMonth * 3.2) / 60).toFixed(1);

  return (
    <div className="pt-[118px] pb-28 px-6 md:px-14 bg-[#f5f5f7] min-h-screen">
      <div className="max-w-[1260px] mx-auto">
        <div className="max-w-[820px] pb-14 border-b border-black/[0.08]">
          <div className="text-[12.5px] font-semibold uppercase tracking-[0.08em] text-[#6e6e73] mb-4">
            $0.00 OPEN SOURCE · REPLACES PAID DICTATION + DESKTOP AI SUBSCRIPTIONS
          </div>
          <h1 className="text-[clamp(3.2rem,6.2vw,5.8rem)] font-normal leading-[0.95] tracking-[-0.045em] text-[#1d1d1f]">
            Run Opal for $0.00.
            <br />
            Save {hoursSaved} hours a{' '}
            <span className="inline-flex items-baseline">
              <span>(</span>
              <span>month</span>
              <span>)</span>
            </span>
          </h1>
          <p className="mt-6 text-[15px] font-medium leading-[1.52] text-[#515154] max-w-[650px]">
            MIT / Apache-2.0 open source. Replaces $12/mo Wispr Flow subscriptions with built-in local faster-whisper and $20/mo desktop agents with local Ollama &amp; stdio MCP.
          </p>
        </div>

        <div className="mt-12 bg-white rounded-[24px] p-8 md:p-10 border border-black/[0.06]">
          <div className="flex flex-col md:flex-row md:items-center justify-between gap-6 pb-8 border-b border-[#f0f0f2]">
            <div>
              <div className="text-[12.5px] font-semibold text-[#6e6e73]">INTERACTIVE MONTHLY ESTIMATOR</div>
              <h2 className="text-[28px] font-normal tracking-[-0.03em] text-[#1d1d1f] mt-1">
                {tasksPerMonth} tasks / month · ~{hoursSaved} hrs saved
              </h2>
            </div>
            <div className="flex items-center gap-4 w-full md:w-[360px]">
              <input
                type="range"
                min={50}
                max={2000}
                step={50}
                value={tasksPerMonth}
                onChange={(e) => setTasksPerMonth(Number(e.target.value))}
                className="pm-range flex-1"
                aria-label="Desktop tasks per month"
              />
              <span className="tabular text-[14px] font-medium text-[#1d1d1f] w-20 text-right">
                {tasksPerMonth} / mo
              </span>
            </div>
          </div>

          <div className="mt-8 grid grid-cols-1 md:grid-cols-4 gap-5">
            <div className="rounded-[18px] bg-[#f5f5f7] p-6">
              <div className="text-[12px] font-medium text-[#6e6e73]">Opal Flow (Local Whisper)</div>
              <div className="text-[44px] font-normal tracking-[-0.04em] tabular text-[#1d1d1f] mt-2">$0.00</div>
              <div className="text-[12.5px] text-[#6e6e73] mt-2">100% offline faster-whisper + local Ollama</div>
            </div>

            <div className="rounded-[18px] bg-[#f5f5f7] p-6">
              <div className="text-[12px] font-medium text-[#6e6e73]">Agent MCP &amp; CLI Bridge</div>
              <div className="text-[44px] font-normal tracking-[-0.04em] tabular text-[#1d1d1f] mt-2">$0.00</div>
              <div className="text-[12.5px] text-[#6e6e73] mt-2">Uses your existing Claude / Codex / Antigravity</div>
            </div>

            <div className="rounded-[18px] bg-[#090a0f] text-white p-6">
              <div className="text-[12px] font-medium text-[#7dd3fc]">Gemini 4 Live BYOK</div>
              <div className="text-[44px] font-normal tracking-[-0.04em] tabular mt-2">${byokMonthly}</div>
              <div className="text-[12.5px] text-white/70 mt-2">Or $0.00 in AI Studio free tier · DPAPI locked</div>
            </div>

            <div className="rounded-[18px] bg-[#f5f5f7] p-6 opacity-75">
              <div className="text-[12px] font-medium text-[#6e6e73]">Wispr Flow + Closed SaaS</div>
              <div className="text-[44px] font-normal tracking-[-0.04em] tabular text-[#1d1d1f] line-through mt-2">$32.00</div>
              <div className="text-[12.5px] text-[#6e6e73] mt-2">Closed cloud subscriptions &amp; telemetry</div>
            </div>
          </div>
        </div>

        <div className="mt-10 flex justify-center">
          <button
            type="button"
            onClick={onOpenDownload}
            className="inline-flex items-center gap-2.5 px-7 py-3.5 rounded-full bg-[#1d1d1f] text-white text-[14px] font-medium hover:bg-black transition-colors cursor-pointer"
          >
            <span>Install Opal v2.0 ($0.00)</span>
            <span aria-hidden="true">→</span>
          </button>
        </div>
      </div>
    </div>
  );
};

export const SetupAndCreditsPage: React.FC<{ onOpenDownload: () => void }> = ({
  onOpenDownload,
}) => {
  const [copied, setCopied] = useState<string | null>(null);
  const [copyError, setCopyError] = useState<string | null>(null);
  const copyTimerRef = useRef<number | null>(null);

  const mcpSnippet = `{
  "mcpServers": {
    "deskdive": {
      "command": "C:\\\\Users\\\\<YOUR_USER>\\\\AppData\\\\Local\\\\Opal\\\\deskdive.exe",
      "args": ["mcp", "--headless"]
    }
  }
}`;

  useEffect(() => {
    return () => {
      if (copyTimerRef.current !== null) {
        window.clearTimeout(copyTimerRef.current);
      }
    };
  }, []);

  const copyText = async (key: string, val: string) => {
    if (copyTimerRef.current !== null) {
      window.clearTimeout(copyTimerRef.current);
      copyTimerRef.current = null;
    }
    try {
      if (!navigator.clipboard?.writeText) {
        throw new Error('Clipboard API unavailable');
      }
      await navigator.clipboard.writeText(val);
      setCopyError(null);
      setCopied(key);
      copyTimerRef.current = window.setTimeout(() => {
        setCopied(null);
        copyTimerRef.current = null;
      }, 1800);
    } catch {
      setCopied(null);
      setCopyError(key);
      copyTimerRef.current = window.setTimeout(() => {
        setCopyError(null);
        copyTimerRef.current = null;
      }, 2400);
    }
  };

  return (
    <div className="pt-[118px] pb-28 px-6 md:px-14 bg-[#f5f5f7] min-h-screen">
      <div className="max-w-[1280px] mx-auto">
        <div className="max-w-[840px] pb-14 border-b border-black/[0.08]">
          <div className="text-[12.5px] font-semibold uppercase tracking-[0.08em] text-[#6e6e73] mb-4">
            VERIFIED WINDOWS INSTALL · DPAPI SECURITY · OPEN-SOURCE CREDITS
          </div>
          <h1 className="text-[clamp(3.2rem,6.2vw,5.8rem)] font-normal leading-[0.95] tracking-[-0.045em] text-[#1d1d1f]">
            Verified setup.
            <br />
            Built on open{' '}
            <span className="inline-flex items-baseline">
              <span>(</span>
              <span>shoulders</span>
              <span>)</span>
            </span>
          </h1>
        </div>

        {/* Verified Install + Real Controls Tab Preview */}
        <div className="mt-12 bg-white rounded-[24px] p-8 md:p-10 border border-black/[0.05] grid grid-cols-1 lg:grid-cols-12 gap-10 items-center">
          <div className="lg:col-span-6 space-y-5">
            <span className="px-3 py-1 rounded-full bg-[#f5f5f7] text-[12px] font-mono text-[#0369a1]">
              SHA-256 VERIFIED · WIN X64 · ARM64 · X86
            </span>
            <h2 className="text-[32px] font-normal leading-[1.08] tracking-[-0.035em] text-[#1d1d1f]">
              Install in 5 seconds &amp; auto-detect any mouse
            </h2>
            <p className="text-[13.5px] leading-[1.52] text-[#515154]">
              Paste one command into Windows PowerShell — verifies SHA-256, applies per-user NTFS ACL hardening, and opens Opal with built-in local Whisper Flow:
            </p>
            <div className="rounded-[16px] bg-[#090a0f] text-[#f5f5f7] p-4 flex items-center justify-between gap-3">
              <code className="text-[13px] truncate">{INSTALL_CMD}</code>
              <button
                type="button"
                onClick={() => void copyText('ps1', INSTALL_CMD)}
                className="px-3.5 py-1.5 rounded-full bg-white text-[#090a0f] text-[12px] font-semibold shrink-0 cursor-pointer hover:bg-white/90"
              >
                {copied === 'ps1' ? 'Copied ✓' : copyError === 'ps1' ? 'Copy failed' : 'Copy'}
              </button>
            </div>

            <div className="pt-2 flex flex-wrap items-center gap-3">
              <button
                type="button"
                onClick={onOpenDownload}
                className="inline-flex items-center gap-2.5 px-6 py-3 rounded-full bg-[#1d1d1f] text-white text-[13.5px] font-medium hover:bg-black transition-colors cursor-pointer"
              >
                <span>Select architecture (x64 / ARM64 / x86)</span>
                <span aria-hidden="true">→</span>
              </button>
              <a
                href={DEFAULT_X64_URLS.exeUrl}
                className="px-5 py-3 rounded-full bg-[#f5f5f7] text-[#1d1d1f] text-[13.5px] font-medium hover:bg-[#e5e5ea] transition-colors"
              >
                {DEFAULT_X64_URLS.exeName} ↓
              </a>
              <a
                href={DEFAULT_X64_URLS.zipUrl}
                className="px-5 py-3 rounded-full bg-[#f5f5f7] text-[#1d1d1f] text-[13.5px] font-medium hover:bg-[#e5e5ea] transition-colors"
              >
                {DEFAULT_X64_URLS.zipName} ↓
              </a>
            </div>
          </div>

          <div className="lg:col-span-6 flex justify-center">
            <img
              src="/opal/v4/flow_studio_controls.png"
              alt="Real Opal Controls Tab — Universal Mouse Auto-Detector, Shortcuts and DPAPI Security"
              className="w-full max-w-[440px] rounded-[20px] shadow-[0_24px_65px_rgba(0,0,0,0.18)] border border-black/10"
            />
          </div>
        </div>

        {/* Developer MCP Config + Upstream @lymvista Attribution */}
        <div className="mt-8 grid grid-cols-1 lg:grid-cols-2 gap-8">
          <div className="bg-white rounded-[24px] p-8 md:p-9 border border-black/[0.05] flex flex-col justify-between">
            <div>
              <div className="text-[12px] font-mono text-[#0369a1] mb-2">
                FOR CODING AGENTS · $0.00 LOCAL STDIO
              </div>
              <h3 className="text-[28px] font-normal tracking-[-0.03em] text-[#1d1d1f] mb-3">
                Connect Claude Code, OpenAI Codex, Cursor &amp; Antigravity
              </h3>
              <p className="text-[13.5px] leading-[1.48] text-[#515154] mb-5">
                Opal bundles deskdive.exe locally with zero open ports. Add this snippet to your agent’s mcp.json (replacing <code className="text-[#1d1d1f]">&lt;YOUR_USER&gt;</code> with your Windows username):
              </p>
              <pre className="rounded-[16px] bg-[#090a0f] text-[#f5f5f7] p-5 text-[12.5px] leading-relaxed overflow-x-auto">
                <code>{mcpSnippet}</code>
              </pre>
              <p className="mt-3 text-[12.5px] text-[#6e6e73]">
                Tip: Run <code className="px-1.5 py-0.5 rounded bg-[#f5f5f7] text-[#1d1d1f]">deskdive mcp --print-config</code> to print your exact local path automatically.
              </p>
            </div>
            <div className="mt-6">
              <button
                type="button"
                onClick={() => void copyText('mcp', mcpSnippet)}
                className="px-5 py-2.5 rounded-full bg-[#f5f5f7] text-[#1d1d1f] text-[13px] font-medium hover:bg-[#e5e5ea] transition-colors cursor-pointer"
              >
                {copied === 'mcp'
                  ? 'Copied mcp.json ✓'
                  : copyError === 'mcp'
                    ? 'Copy failed — select manually'
                    : 'Copy mcp.json snippet'}
              </button>
            </div>
          </div>

          <div className="bg-[#090a0f] text-[#f5f5f7] rounded-[24px] p-8 md:p-9 flex flex-col justify-between">
            <div>
              <div className="text-[12px] font-mono text-[#7dd3fc] mb-2">
                OPEN-SOURCE ATTRIBUTION · MIT OR APACHE-2.0
              </div>
              <h3 className="text-[30px] font-normal leading-[1.08] tracking-[-0.035em] text-white mb-4">
                Core Rust engine created by @lymvista
              </h3>
              <p className="text-[14px] leading-[1.58] text-white/78 mb-6">
                Opal builds directly upon DeskDive — the pure-Rust computer-use engine, scene-fenced MCP server, and Win32 input substrate created by @lymvista. Opal v2.0 (authored by Simon Eggert) adds the 23.9 MB .NET 10 monochrome Liquid Glass Dynamic Island, built-in local Whisper Flow dictation, real-time highlight_on_screen Spotlight, compact Obsidian Cursor, universal mouse/hotkey auto-detection, DPAPI security hardening, and native Windows x64 / ARM64 / x86 support.
              </p>
              <ul className="divide-y divide-white/10 border-t border-b border-white/10 text-[13.5px] text-white/85">
                <li className="py-3 flex justify-between">
                  <span>Upstream Rust Core</span>
                  <a
                    href="https://github.com/lymvista/DeskDive"
                    target="_blank"
                    rel="noreferrer"
                    className="underline underline-offset-4 hover:text-white"
                  >
                    github.com/lymvista/DeskDive ↗
                  </a>
                </li>
                <li className="py-3 flex justify-between">
                  <span>Opal Windows 11 Suite</span>
                  <a
                    href="https://github.com/simoneggert16-png/opal"
                    target="_blank"
                    rel="noreferrer"
                    className="underline underline-offset-4 hover:text-white"
                  >
                    github.com/simoneggert16-png/opal ↗
                  </a>
                </li>
                <li className="py-3 flex justify-between">
                  <span>Official Domain</span>
                  <span className="text-white/90">opalbridge.ch</span>
                </li>
              </ul>
            </div>

            <div className="mt-6 flex flex-wrap gap-3">
              <a
                href="https://github.com/lymvista/DeskDive"
                target="_blank"
                rel="noreferrer"
                className="px-5 py-2.5 rounded-full bg-white text-[#090a0f] text-[13px] font-semibold hover:bg-white/90 transition-colors"
              >
                Star @lymvista/DeskDive ↗
              </a>
              <a
                href="https://github.com/simoneggert16-png/opal"
                target="_blank"
                rel="noreferrer"
                className="px-5 py-2.5 rounded-full border border-white/20 text-white text-[13px] font-medium hover:bg-white/10 transition-colors"
              >
                View Opal Repo ↗
              </a>
            </div>
          </div>
        </div>
      </div>
    </div>
  );
};
