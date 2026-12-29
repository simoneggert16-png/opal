import React, { useState } from 'react';
import {
  OPAL_APPLICATIONS,
  OPAL_FILMS,
  OpalAudience,
  resolveVideoSrc,
} from '../data/opalFilms';

export type OpalRoute =
  | 'overview'
  | 'workflows'
  | 'architecture'
  | 'pricing'
  | 'docs'
  | 'notfound';

const INSTALL_CMD = 'irm https://opalbridge.ch/install.ps1 | iex';
const EXE_RELEASE_URL =
  'https://github.com/simoneggert16-png/opal/releases/latest/download/Opal-Setup.exe';
const ZIP_RELEASE_URL =
  'https://github.com/simoneggert16-png/opal/releases/latest/download/Opal-Portable-Win64.zip';

export const WorkflowsPage: React.FC<{ onOpenDownload: () => void }> = ({
  onOpenDownload,
}) => {
  const [filter, setFilter] = useState<'All' | OpalAudience>('All');
  const [soundId, setSoundId] = useState<string | null>(null);
  const [hoveredId, setHoveredId] = useState<string>('software-coach');

  const visibleFilms =
    filter === 'All' ? OPAL_FILMS : OPAL_FILMS.filter((f) => f.audience === filter);
  const visibleApps =
    filter === 'All'
      ? OPAL_APPLICATIONS
      : OPAL_APPLICATIONS.filter((a) => a.category === filter);

  return (
    <div className="pt-[118px] pb-28 px-6 md:px-14 bg-[#f5f5f7] min-h-screen">
      <div className="max-w-[1320px] mx-auto">
        {/* Editorial Hero */}
        <div className="grid grid-cols-1 lg:grid-cols-12 gap-10 items-end pb-14 border-b border-black/[0.08]">
          <div className="lg:col-span-8">
            <div className="text-[13px] font-medium text-[#6e6e73] mb-4">
              16 REAL 60-FPS FILMS · 24 USE-CASE APPLICATIONS · WINDOWS 11
            </div>
            <h1 className="text-[clamp(3.3rem,6.4vw,6.0rem)] font-normal leading-[0.95] tracking-[-0.045em] text-[#1d1d1f]">
              Teach me. Do it.
              <br />
              Or give AI{' '}
              <span className="inline-flex items-baseline">
                <span>(</span>
                <span>hands</span>
                <span>)</span>
              </span>
            </h1>
          </div>
          <div className="lg:col-span-4 space-y-4">
            <p className="text-[14px] font-medium leading-[1.45] text-[#1d1d1f]">
              From learning unfamiliar creative & 3D suites live on screen, to auto-filling 28-field tax forms, to giving Claude Code, Codex, and Antigravity physical Win32 arms.
            </p>
          </div>
        </div>

        {/* Filter Bar */}
        <div className="mt-8 flex flex-wrap items-center p-1.5 rounded-full bg-white shadow-[0_6px_24px_rgba(0,0,0,0.05)] border border-black/[0.04] w-fit gap-1">
          {(
            [
              'All',
              'Learn Software',
              'Auto-Fill & Forms',
              'Hands for Agents',
              'Time-Savers',
              '$0 & Comfort',
            ] as const
          ).map((tab) => (
            <button
              key={tab}
              type="button"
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

        {/* PART 1: 12 DISTINCT APPLICATION BLUEPRINTS (Unique 16:10 Windows 11 Visuals) */}
        <div className="mt-14">
          <div className="flex items-baseline justify-between mb-7">
            <h2 className="text-[28px] font-normal tracking-[-0.03em] text-[#1d1d1f]">
              Real-world applications across Windows 11
            </h2>
            <span className="text-[13px] text-[#8e8e93] tabular">
              {visibleApps.length} distinct workflows
            </span>
          </div>

          <div className="grid grid-cols-1 md:grid-cols-2 lg:grid-cols-3 gap-6">
            {visibleApps.map((app) => (
              <div
                key={app.id}
                className="bg-white rounded-[22px] overflow-hidden border border-black/[0.04] shadow-[0_4px_22px_rgba(0,0,0,0.025)] flex flex-col justify-between"
              >
                <div>
                  <div className="relative aspect-[16/10] w-full bg-[#0d0e12] overflow-hidden">
                    <img
                      src={app.image}
                      alt={app.title}
                      loading="lazy"
                      className="w-full h-full object-cover"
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
                    <h3 className="text-[21px] font-normal leading-[1.15] tracking-[-0.025em] text-[#1d1d1f] mb-2.5">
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

        {/* PART 2: ALL 16 REAL 60-FPS OPUS 9:16 FILMS */}
        <div className="mt-20 pt-14 border-t border-black/[0.08]">
          <div className="flex items-baseline justify-between mb-8">
            <h2 className="text-[32px] font-normal tracking-[-0.035em] text-[#1d1d1f]">
              16 vertical 60-FPS Opus live demos
            </h2>
            <span className="text-[13px] text-[#8e8e93] tabular">
              1080×1920 · Charon narration
            </span>
          </div>

          <div className="grid grid-cols-1 md:grid-cols-2 gap-7">
            {visibleFilms.map((film, fIdx) => {
              const unmuted = soundId === film.id;
              const shouldPlay = unmuted || hoveredId === film.id || fIdx === 0;
              const posterUrl = `/videos/poster_${film.num}.jpg`;
              const videoUrl = resolveVideoSrc(film.file);
              return (
                <div
                  key={film.id}
                  onMouseEnter={() => setHoveredId(film.id)}
                  className="bg-white rounded-[24px] p-6 md:p-8 shadow-[0_4px_24px_rgba(0,0,0,0.03)] border border-black/[0.04] grid grid-cols-1 sm:grid-cols-12 gap-6 items-center"
                >
                  <div className="sm:col-span-5 flex justify-center">
                    <div className="relative w-[210px] h-[373px] rounded-[22px] overflow-hidden bg-black shadow-[0_18px_45px_rgba(0,0,0,0.18)]">
                      <img
                        src={posterUrl}
                        alt={film.title}
                        className="absolute inset-0 w-full h-full object-cover"
                      />
                      {shouldPlay && (
                        <video
                          src={videoUrl}
                          poster={posterUrl}
                          autoPlay
                          loop
                          muted={!unmuted}
                          playsInline
                          controls={unmuted}
                          className="relative z-10 w-full h-full object-cover"
                        />
                      )}
                    </div>
                  </div>

                  <div className="sm:col-span-7 flex flex-col justify-between h-full py-1">
                    <div>
                      <div className="flex items-center justify-between gap-2 mb-2.5">
                        <span className="text-[12px] font-medium text-[#8e8e93] tabular">
                          FILM #{film.num} · {film.audience.toUpperCase()}
                        </span>
                        <span className="px-2.5 py-0.5 rounded-full bg-[#f5f5f7] text-[11.5px] font-medium tabular text-[#1d1d1f]">
                          {film.timeSaved}
                        </span>
                      </div>
                      <h3 className="text-[26px] font-normal leading-[1.1] tracking-[-0.03em] text-[#1d1d1f] mb-3">
                        {film.title}
                      </h3>
                      <p className="text-[13.5px] font-medium leading-[1.45] text-[#1d1d1f] mb-3">
                        {film.summary}
                      </p>
                      <p className="text-[13px] leading-[1.45] text-[#6e6e73] border-t border-[#f0f0f2] pt-3">
                        {film.whyNonObvious}
                      </p>
                    </div>

                    <div className="mt-5 flex items-center gap-2.5">
                      <button
                        type="button"
                        onClick={() => setSoundId(unmuted ? null : film.id)}
                        className="px-4 py-2 rounded-full bg-[#1d1d1f] text-white text-[12.5px] font-medium hover:bg-black transition-colors cursor-pointer"
                      >
                        {unmuted ? 'Mute audio' : 'Play with voiceover'}
                      </button>
                      <a
                        href={videoUrl}
                        target="_blank"
                        rel="noreferrer"
                        className="px-4 py-2 rounded-full bg-[#f5f5f7] text-[#1d1d1f] text-[12.5px] font-medium hover:bg-[#e5e5ea] transition-colors"
                      >
                        MP4 ↓
                      </a>
                    </div>
                  </div>
                </div>
              );
            })}
          </div>
        </div>

        {/* Bottom CTA Bar */}
        <div className="mt-16 bg-white rounded-[24px] p-8 md:p-10 flex flex-col md:flex-row items-start md:items-center justify-between gap-6 border border-black/[0.05]">
          <div>
            <h3 className="text-[32px] font-normal tracking-[-0.035em] text-[#1d1d1f]">
              Run all 24 workflows on your Windows 11 PC
            </h3>
            <p className="text-[14px] text-[#6e6e73] mt-1">
              SHA-256 verified 1-line install (zero SmartScreen block) with $0.00 Free Local Mode.
            </p>
          </div>
          <button
            type="button"
            onClick={onOpenDownload}
            className="inline-flex items-center gap-2.5 px-6 py-3.5 rounded-full bg-[#1d1d1f] text-white text-[14px] font-medium hover:bg-black transition-colors cursor-pointer shrink-0"
          >
            <span>Install Opal (Verified)</span>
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
      title: '.NET 10 Smoked-Obsidian Liquid Glass & ODE Springs',
      metric: '60 FPS · k=310, c=28',
      body: 'Opal’s Dynamic Island runs as a per-pixel layered WPF window in .NET 10. LiquidBackdropSampler samples ambient desktop luminance beneath the pill for adaptive glass highlights while an analytical second-order spring solver (stiffness k=310, damping c=28) morphs between compact pill, dual-island Spotify split, and expanded command deck without dropped frames.',
      points: [
        'FullscreenWatcher auto-hides the HUD during DirectX/Vulkan games and fullscreen video',
        'Windows SMTC integration reads live Spotify/Apple Music artwork, timeline, and transport controls',
        'WDA_EXCLUDEFROMCAPTURE hides the HUD from its own screenshots in 0 ms',
      ],
    },
    {
      num: '02',
      title: 'Live Software Coach Overlay & PerMonitorV2 Precision',
      metric: '0.0 px Mixed-DPI Drift',
      body: 'Built in pure Rust on top of @lymvista’s DeskDive core, overlay_annotate draws non-intrusive click-through callouts directly over unfamiliar software controls to teach you live. When you ask Opal to take over, normalized [0..1] vision coordinates map across asymmetric mixed-DPI virtual desktops (3440×1440 @ 100% + 2880×1800 @ 200%) with 0.0 px cursor error.',
      points: [
        'Switch seamlessly between step-by-step live teaching callouts and autonomous Co-Pilot clicks',
        'Absolute virtual-screen SendInput normalization across all active HMONITORs',
        'Human-review safety gate pauses right before irreversible Submit or Payment clicks',
      ],
    },
    {
      num: '03',
      title: 'Detached ShellExecuteW & 147 ms CF_DIB Capture',
      metric: '< 15 ms Launch · 147 ms Shot',
      body: 'Apps opened by Opal launch via detached Win32 ShellExecuteW outside Opal’s Job Object in under 15 ms — so closing or restarting Opal never terminates Photoshop, Blender, browsers, or Excel. Screen capture writes device-independent bitmaps straight to the Windows CF_DIB clipboard + PNG in 147 ms.',
      points: [
        'Zero parent-process handle inheritance or orphan child-kill side effects',
        'Direct Ctrl+V paste into Word, OneNote, Notion, Slack, or WhatsApp',
        'Hardware GPU state left untouched in creative suites like Photoshop & Blender',
      ],
    },
    {
      num: '04',
      title: '24 kHz Gemini Live Duplex Audio & Ambient Room Shield',
      metric: '100 ms Barge-In · 0 Self-Echo',
      body: 'Opal streams 24 kHz PCM voice directly over Gemini Live WebSockets. On open desktop speakers, acoustic anti-echo gating prevents Opal from transcribing its own voice; on headphones or a rear-mouse-button tap (XBUTTON1), 100 ms barge-in interrupts speech immediately. Background conversations in your room trigger stay_silent().',
      points: [
        'XBUTTON1 rear mouse side button + Alt+Space global push/toggle',
        'Ambient Room Shield distinguishes side chatter with roommates from commands directed at Opal',
        'Instant mid-sentence interruption without stuck listening loops',
      ],
    },
    {
      num: '05',
      title: 'Scene-Fenced Local MCP & Zero-Tab CLI Delegation',
      metric: '$0 stdio MCP · 10.74 ms Yield',
      body: 'Running deskdive mcp exposes 6 structured desktop tools over local stdio at $0.00 — giving Claude Code, OpenAI Codex, Cursor, and Antigravity physical desktop hands and eyes. Every mutating action is fenced by (generation_id, seq, scene_revision) so stale actions never fire if a window changed.',
      points: [
        'WH_MOUSE_LL hardware hook detects a 12 px human mouse nudge and aborts automation in 10.74 ms',
        '6 MCP tools: desktop_observe, desktop_act, overlay_annotate, session_status, session_resume, session_stop',
        'CREATE_NO_WINDOW delegates voice queries to local coding CLIs with zero terminal popups',
      ],
    },
  ];

  return (
    <div className="pt-[118px] pb-28 px-6 md:px-14 bg-[#f5f5f7] min-h-screen">
      <div className="max-w-[1320px] mx-auto">
        <div className="max-w-[880px] pb-16 border-b border-black/[0.08]">
          <div className="text-[13px] font-medium text-[#6e6e73] mb-4">
            SYSTEMS ARCHITECTURE · .NET 10 WPF + PURE RUST 1.89
          </div>
          <h1 className="text-[clamp(3.3rem,6.4vw,6.0rem)] font-normal leading-[0.95] tracking-[-0.045em] text-[#1d1d1f]">
            How Opal works
            <br />
            under the{' '}
            <span className="inline-flex items-baseline">
              <span>(</span>
              <span>glass</span>
              <span>)</span>
            </span>
          </h1>
          <p className="mt-6 text-[15px] font-medium leading-[1.5] text-[#6e6e73] max-w-[680px]">
            Two native Windows processes working in concert: a 60 FPS .NET 10 Dynamic Island HUD on top, and @lymvista’s 17 MB pure-Rust DeskDive execution & MCP core underneath.
          </p>
        </div>

        <div className="mt-12 grid grid-cols-2 md:grid-cols-5 gap-4">
          {[
            { k: 'Cursor Drift', v: '0.0 px', s: 'Mixed-DPI virtual desktop' },
            { k: 'App Launch', v: '< 15 ms', s: 'Detached ShellExecuteW' },
            { k: 'DWM Capture', v: '147 ms', s: 'CF_DIB + PNG HUD-free' },
            { k: 'Human Yield', v: '10.74 ms', s: '12 px WH_MOUSE_LL hook' },
            { k: 'Core Binary', v: '17 MB', s: 'Pure Rust · zero Electron' },
          ].map((b) => (
            <div
              key={b.k}
              className="bg-white rounded-[20px] p-6 border border-black/[0.04] shadow-[0_4px_20px_rgba(0,0,0,0.025)]"
            >
              <div className="text-[12px] font-medium text-[#8e8e93]">{b.k}</div>
              <div className="text-[38px] font-normal tracking-[-0.04em] tabular text-[#1d1d1f] mt-2">
                {b.v}
              </div>
              <div className="text-[12px] text-[#6e6e73] mt-1">{b.s}</div>
            </div>
          ))}
        </div>

        <div className="mt-12 space-y-6">
          {subsystems.map((sub) => (
            <div
              key={sub.num}
              className="bg-white rounded-[24px] p-8 md:p-10 border border-black/[0.04] shadow-[0_4px_24px_rgba(0,0,0,0.025)] grid grid-cols-1 lg:grid-cols-12 gap-8"
            >
              <div className="lg:col-span-5">
                <div className="flex items-center gap-3 mb-4">
                  <span className="px-2.5 py-0.5 rounded-full border border-[#1d1d1f]/30 text-[12px] font-medium tabular">
                    {sub.num}
                  </span>
                  <span className="px-3 py-0.5 rounded-full bg-[#f5f5f7] text-[12px] font-medium tabular text-[#1d1d1f]">
                    {sub.metric}
                  </span>
                </div>
                <h2 className="text-[30px] font-normal leading-[1.08] tracking-[-0.032em] text-[#1d1d1f]">
                  {sub.title}
                </h2>
              </div>

              <div className="lg:col-span-7 space-y-5">
                <p className="text-[14.5px] leading-[1.55] text-[#1d1d1f]">{sub.body}</p>
                <ul className="divide-y divide-[#f0f0f2] border-t border-b border-[#f0f0f2] text-[13.5px] font-medium text-[#6e6e73]">
                  {sub.points.map((pt) => (
                    <li key={pt} className="py-3 flex items-center gap-2.5">
                      <span className="text-[#1d1d1f]">→</span>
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
          <div className="text-[13px] font-medium text-[#6e6e73] mb-4">
            OPERATING COSTS & TIME SAVED · ZERO SUBSCRIPTION LOCK-IN
          </div>
          <h1 className="text-[clamp(3.3rem,6.4vw,6.0rem)] font-normal leading-[0.95] tracking-[-0.045em] text-[#1d1d1f]">
            Run Opal for $0.00.
            <br />
            Save {hoursSaved} hours a{' '}
            <span className="inline-flex items-baseline">
              <span>(</span>
              <span>month</span>
              <span>)</span>
            </span>
          </h1>
          <p className="mt-6 text-[15px] font-medium leading-[1.5] text-[#6e6e73] max-w-[650px]">
            Opal is MIT / Apache-2.0 open-source software. There is no Opal cloud account, no telemetry server, and no $20/month SaaS markup.
          </p>
        </div>

        <div className="mt-12 bg-white rounded-[24px] p-8 md:p-10 border border-black/[0.05] shadow-[0_6px_28px_rgba(0,0,0,0.03)]">
          <div className="flex flex-col md:flex-row md:items-center justify-between gap-6 pb-8 border-b border-[#f0f0f2]">
            <div>
              <div className="text-[13px] font-medium text-[#6e6e73]">INTERACTIVE MONTHLY ESTIMATOR</div>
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
              <div className="text-[12px] font-medium text-[#6e6e73]">Local Ollama Offline</div>
              <div className="text-[44px] font-normal tracking-[-0.04em] tabular text-[#1d1d1f] mt-2">
                $0.00
              </div>
              <div className="text-[12.5px] text-[#6e6e73] mt-2">Qwen3-VL + local Whisper on your GPU</div>
            </div>

            <div className="rounded-[18px] bg-[#f5f5f7] p-6">
              <div className="text-[12px] font-medium text-[#6e6e73]">Agent MCP & CLI Bridge</div>
              <div className="text-[44px] font-normal tracking-[-0.04em] tabular text-[#1d1d1f] mt-2">
                $0.00
              </div>
              <div className="text-[12.5px] text-[#6e6e73] mt-2">Uses your existing Claude / Codex / Antigravity</div>
            </div>

            <div className="rounded-[18px] bg-[#1d1d1f] text-white p-6">
              <div className="text-[12px] font-medium text-white/70">Gemini 4 Flash / Live BYOK</div>
              <div className="text-[44px] font-normal tracking-[-0.04em] tabular mt-2">
                ${byokMonthly}
              </div>
              <div className="text-[12.5px] text-white/70 mt-2">Or $0.00 within AI Studio free tier</div>
            </div>

            <div className="rounded-[18px] bg-[#f5f5f7] p-6 opacity-65">
              <div className="text-[12px] font-medium text-[#6e6e73]">Typical Closed AI SaaS</div>
              <div className="text-[44px] font-normal tracking-[-0.04em] tabular text-[#1d1d1f] line-through mt-2">
                $20.00
              </div>
              <div className="text-[12.5px] text-[#6e6e73] mt-2">Browser-only or capped cloud credits</div>
            </div>
          </div>
        </div>

        <div className="mt-10 flex justify-center">
          <button
            type="button"
            onClick={onOpenDownload}
            className="inline-flex items-center gap-2.5 px-7 py-3.5 rounded-full bg-[#1d1d1f] text-white text-[14px] font-medium hover:bg-black transition-colors cursor-pointer"
          >
            <span>Install Opal (Verified · $0.00)</span>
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

  const mcpSnippet = `{
  "mcpServers": {
    "deskdive": {
      "command": "%LOCALAPPDATA%\\\\DeskDive\\\\bin\\\\deskdive.exe",
      "args": ["mcp"]
    }
  }
}`;

  const copyText = (key: string, val: string) => {
    navigator.clipboard?.writeText(val);
    setCopied(key);
    window.setTimeout(() => setCopied(null), 1800);
  };

  return (
    <div className="pt-[118px] pb-28 px-6 md:px-14 bg-[#f5f5f7] min-h-screen">
      <div className="max-w-[1280px] mx-auto">
        <div className="max-w-[840px] pb-14 border-b border-black/[0.08]">
          <div className="text-[13px] font-medium text-[#6e6e73] mb-4">
            VERIFIED WINDOWS 11 INSTALL · DEVELOPER MCP · OPEN-SOURCE CREDITS
          </div>
          <h1 className="text-[clamp(3.3rem,6.4vw,6.0rem)] font-normal leading-[0.95] tracking-[-0.045em] text-[#1d1d1f]">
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

        {/* Verified Zero-SmartScreen 1-Line Install + Popup Visual Card */}
        <div className="mt-12 bg-white rounded-[24px] p-8 md:p-10 border border-black/[0.04] grid grid-cols-1 lg:grid-cols-12 gap-10 items-center">
          <div className="lg:col-span-6 space-y-5">
            <span className="px-3 py-1 rounded-full bg-[#f5f5f7] text-[12px] font-medium text-[#1d1d1f]">
              RECOMMENDED · SHA-256 VERIFIED · NO SMARTSCREEN BLOCK
            </span>
            <h2 className="text-[34px] font-normal leading-[1.08] tracking-[-0.035em] text-[#1d1d1f]">
              Install in 5 seconds without Windows SmartScreen friction
            </h2>
            <p className="text-[13.5px] leading-[1.5] text-[#6e6e73]">
              Paste one command into Windows PowerShell — it verifies the cryptographic SHA-256 hash against GitHub Releases and opens the native Opal Setup popup immediately:
            </p>
            <div className="rounded-[16px] bg-[#161618] text-[#f5f5f7] p-4 flex items-center justify-between gap-3">
              <code className="text-[13px] truncate">{INSTALL_CMD}</code>
              <button
                type="button"
                onClick={() => copyText('ps1', INSTALL_CMD)}
                className="px-3.5 py-1.5 rounded-full bg-white text-[#1d1d1f] text-[12px] font-medium shrink-0 cursor-pointer hover:bg-white/90"
              >
                {copied === 'ps1' ? 'Copied ✓' : 'Copy'}
              </button>
            </div>

            <div className="pt-2 flex flex-wrap items-center gap-3">
              <button
                type="button"
                onClick={onOpenDownload}
                className="inline-flex items-center gap-2.5 px-6 py-3 rounded-full bg-[#1d1d1f] text-white text-[13.5px] font-medium hover:bg-black transition-colors cursor-pointer"
              >
                <span>All download options (.exe / .zip)</span>
                <span aria-hidden="true">→</span>
              </button>
              <a
                href={EXE_RELEASE_URL}
                className="px-5 py-3 rounded-full bg-[#f5f5f7] text-[#1d1d1f] text-[13.5px] font-medium hover:bg-[#e5e5ea] transition-colors"
              >
                Direct Opal-Setup.exe ↓
              </a>
              <a
                href={ZIP_RELEASE_URL}
                className="px-5 py-3 rounded-full bg-[#f5f5f7] text-[#1d1d1f] text-[13.5px] font-medium hover:bg-[#e5e5ea] transition-colors"
              >
                Portable .zip ↓
              </a>
            </div>

            <p className="text-[12px] text-[#8e8e93] leading-relaxed">
              SHA-256 (v1.7.0): <code className="text-[11px]">be212c05dca766d3609406d21c0c4fddfba8ca92077018daf5e54452b5bb65a1</code> · Self-contained .NET 10 win-x64 + Dec 29 DeskDive Rust core.
            </p>
          </div>

          <div className="lg:col-span-6 flex justify-center">
            <img
              src="/opal/setup_free.png"
              alt="Real Windows 11 Opal Setup Popup with Capsule-Iris Logo"
              className="w-full max-w-[440px] rounded-[20px] shadow-[0_24px_65px_rgba(0,0,0,0.14)] border border-black/10"
            />
          </div>
        </div>

        {/* Developer MCP Config + Upstream @lymvista Attribution */}
        <div className="mt-8 grid grid-cols-1 lg:grid-cols-2 gap-8">
          <div className="bg-white rounded-[24px] p-8 md:p-9 border border-black/[0.04] flex flex-col justify-between">
            <div>
              <div className="text-[12px] font-medium text-[#8e8e93] mb-2">FOR CODING AGENTS · $0.00 LOCAL STDIO</div>
              <h3 className="text-[28px] font-normal tracking-[-0.03em] text-[#1d1d1f] mb-3">
                Connect Claude Code, OpenAI Codex, Cursor & Antigravity
              </h3>
              <p className="text-[13.5px] leading-[1.48] text-[#6e6e73] mb-5">
                Opal installs deskdive.exe automatically under %LOCALAPPDATA%\DeskDive\bin. Add this snippet to your agent’s mcp.json:
              </p>
              <pre className="rounded-[16px] bg-[#161618] text-[#f5f5f7] p-5 text-[12.5px] leading-relaxed overflow-x-auto">
                <code>{mcpSnippet}</code>
              </pre>
            </div>
            <div className="mt-6">
              <button
                type="button"
                onClick={() => copyText('mcp', mcpSnippet)}
                className="px-5 py-2.5 rounded-full bg-[#f5f5f7] text-[#1d1d1f] text-[13px] font-medium hover:bg-[#e5e5ea] transition-colors cursor-pointer"
              >
                {copied === 'mcp' ? 'Copied mcp.json ✓' : 'Copy mcp.json snippet'}
              </button>
            </div>
          </div>

          <div className="bg-[#161618] text-[#f5f5f7] rounded-[24px] p-8 md:p-9 flex flex-col justify-between">
            <div>
              <div className="text-[12px] font-medium text-[#98989d] mb-2">
                OPEN-SOURCE ATTRIBUTION · MIT OR APACHE-2.0
              </div>
              <h3 className="text-[32px] font-normal leading-[1.08] tracking-[-0.035em] text-white mb-4">
                Core Rust engine created by @lymvista
              </h3>
              <p className="text-[14px] leading-[1.55] text-white/80 mb-6">
                Opal builds directly upon DeskDive — the pure-Rust computer-use engine, scene-fenced MCP server, and Win32 / Linux / macOS input substrate authored by @lymvista. Opal v1.7.0 adds the 102 FPS zero-shader .NET 10 Liquid Glass Dynamic Island (customizable Minimal · Blank · Battery · Clock · Hide idle styles), built-in Flow Dictation into any Windows app (Ctrl+Shift+D / mouse side button), 37 ms dual-clipboard PNG+DIB region capture, hardened Gemini 4 Live duplex voice, and CREATE_NO_WINDOW CLI delegation.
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
                className="px-5 py-2.5 rounded-full bg-white text-[#1d1d1f] text-[13px] font-medium hover:bg-white/90 transition-colors"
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
