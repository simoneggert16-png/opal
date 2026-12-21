import React, { useState } from 'react';
import { OPAL_FILMS } from '../data/opalFilms';

export type OpalRoute = 'overview' | 'workflows' | 'architecture' | 'pricing' | 'docs';

export const WorkflowsPage: React.FC<{ onOpenDownload: () => void }> = ({ onOpenDownload }) => {
  const [filter, setFilter] = useState<'All' | 'Everyday' | 'Builders' | '$0 & Open'>('All');
  const [soundId, setSoundId] = useState<string | null>(null);
  const [hoveredId, setHoveredId] = useState<string>('overview');

  const visible =
    filter === 'All' ? OPAL_FILMS : OPAL_FILMS.filter((f) => f.audience === filter);

  return (
    <div className="pt-[118px] pb-28 px-6 md:px-14 bg-[#f5f5f7] min-h-screen">
      <div className="max-w-[1320px] mx-auto">
        {/* Editorial Hero */}
        <div className="grid grid-cols-1 lg:grid-cols-12 gap-10 items-end pb-16 border-b border-black/[0.08]">
          <div className="lg:col-span-8">
            <div className="text-[13px] font-medium text-[#6e6e73] mb-4">
              10 REAL WINDOWS 11 RECORDINGS · 1080×1920 @ 60 FPS
            </div>
            <h1 className="text-[clamp(3.3rem,6.4vw,6.0rem)] font-normal leading-[0.95] tracking-[-0.045em] text-[#1d1d1f]">
              What normal chat
              <br />
              tabs cannot{' '}
              <span className="inline-flex items-baseline">
                <span>(</span>
                <span>touch</span>
                <span>)</span>
              </span>
            </h1>
          </div>
          <div className="lg:col-span-4 space-y-4">
            <p className="text-[14px] font-medium leading-[1.45] text-[#1d1d1f]">
              Every clip below is a real ffmpeg gdigrab screen capture on Windows 11 — operating native File Explorer, Setup, Paint, Notepad, Calculator, Clipboard, Spotify SMTC, and local MCP.
            </p>
            <div className="inline-flex items-center p-1.5 rounded-full bg-white shadow-[0_6px_24px_rgba(0,0,0,0.06)] border border-black/[0.04]">
              {(['All', 'Everyday', 'Builders', '$0 & Open'] as const).map((tab) => (
                <button
                  key={tab}
                  type="button"
                  onClick={() => setFilter(tab)}
                  className={`px-3.5 py-1.5 rounded-full text-[12.5px] font-medium transition-all cursor-pointer ${
                    filter === tab
                      ? 'bg-[#1d1d1f] text-white'
                      : 'text-[#6e6e73] hover:text-[#1d1d1f]'
                  }`}
                >
                  {tab}
                </button>
              ))}
            </div>
          </div>
        </div>

        {/* 10-Film Showcase Cards */}
        <div className="mt-14 grid grid-cols-1 md:grid-cols-2 gap-7">
          {visible.map((film, fIdx) => {
            const unmuted = soundId === film.id;
            const shouldPlay = unmuted || hoveredId === film.id || fIdx === 0;
            const posterUrl = `/videos/poster_${film.num}.jpg`;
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
                        src={film.file}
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
                    <div className="flex items-center justify-between gap-2 mb-3">
                      <span className="text-[12px] font-medium text-[#8e8e93] tabular">
                        FILM {film.num} · {film.audience.toUpperCase()}
                      </span>
                      <span className="px-2.5 py-0.5 rounded-full bg-[#f5f5f7] text-[11.5px] font-medium tabular text-[#1d1d1f]">
                        {film.metric}
                      </span>
                    </div>
                    <h2 className="text-[28px] font-normal leading-[1.08] tracking-[-0.03em] text-[#1d1d1f] mb-3">
                      {film.title}
                    </h2>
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
                      href={film.file}
                      download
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

        {/* Bottom CTA Bar */}
        <div className="mt-16 bg-white rounded-[24px] p-8 md:p-10 flex flex-col md:flex-row items-start md:items-center justify-between gap-6 border border-black/[0.05]">
          <div>
            <h3 className="text-[32px] font-normal tracking-[-0.035em] text-[#1d1d1f]">
              Try every workflow on your own Windows 11 PC
            </h3>
            <p className="text-[14px] text-[#6e6e73] mt-1">
              1-click Opal-Setup.exe installer with $0.00 Free Local Mode included.
            </p>
          </div>
          <button
            type="button"
            onClick={onOpenDownload}
            className="inline-flex items-center gap-2.5 px-6 py-3.5 rounded-full bg-[#1d1d1f] text-white text-[14px] font-medium hover:bg-black transition-colors cursor-pointer shrink-0"
          >
            <span>Download Opal-Setup.exe</span>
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
      title: 'PerMonitorV2 Virtual-Desktop Coordinate Engine',
      metric: '0.0 px Mixed-DPI Drift',
      body: 'Built in pure Rust on top of @lymvista’s DeskDive core, every screen observation and pointer injection maps normalized [0..1] vision coordinates directly across asymmetric Windows virtual desktops — including negative-offset secondary displays and mixed scaling (e.g. 3440×1440 @ 100% paired with 2880×1800 @ 200%).',
      points: [
        'Absolute virtual-screen SendInput normalization across all active HMONITORs',
        'Single-call multi-stroke input batching draws complex vector paths smoothly',
        'Debounced single-click vs Enter-submit guard prevents accidental double-send in chat apps',
      ],
    },
    {
      num: '03',
      title: 'Detached ShellExecuteW & 147 ms CF_DIB Capture',
      metric: '< 15 ms Launch · 147 ms Shot',
      body: 'Apps opened by Opal launch via detached Win32 ShellExecuteW outside Opal’s Job Object in under 15 ms — so closing or restarting Opal never terminates Photoshop, Paint, browsers, or Excel. Screen capture writes device-independent bitmaps straight to the Windows CF_DIB clipboard + PNG in 147 ms.',
      points: [
        'Zero parent-process handle inheritance or orphan child-kill side effects',
        'Direct Ctrl+V paste into Word, OneNote, Notion, Slack, or WhatsApp',
        'Hardware GPU state left untouched in creative suites like Photoshop',
      ],
    },
    {
      num: '04',
      title: '24 kHz Gemini Live Duplex Audio & Ambient Room Shield',
      metric: '100 ms Barge-In · 0 Self-Echo',
      body: 'Opal streams 24 kHz PCM voice directly over Gemini Live WebSockets. On open desktop speakers, acoustic anti-echo gating prevents Opal from transcribing its own voice; on headphones or a rear-mouse-button tap (XBUTTON1), 100 ms barge-in interrupts speech immediately. Background conversations in your room trigger the silent stay_silent tool.',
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
      body: 'Running deskdive mcp exposes 6 structured desktop tools over local stdio at $0.00. Every mutating action is fenced by (generation_id, seq, scene_revision) so stale actions never fire if a window changed. Voice queries about code or private vaults delegate to Antigravity, Claude Code, or OpenAI Codex via CREATE_NO_WINDOW.',
      points: [
        'WH_MOUSE_LL hardware hook detects a 12 px human mouse nudge and aborts automation in 10.74 ms',
        '6 MCP tools: desktop_observe, desktop_act, overlay_annotate, session_status, session_resume, session_stop',
        'Zero terminal windows popped open on your desktop during background agent queries',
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

        {/* Measured Benchmark Strip */}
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

        {/* 5 Deep Architectural Subsystems */}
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

  return (
    <div className="pt-[118px] pb-28 px-6 md:px-14 bg-[#f5f5f7] min-h-screen">
      <div className="max-w-[1260px] mx-auto">
        <div className="max-w-[820px] pb-14 border-b border-black/[0.08]">
          <div className="text-[13px] font-medium text-[#6e6e73] mb-4">
            OPERATING COSTS · ZERO SUBSCRIPTION LOCK-IN
          </div>
          <h1 className="text-[clamp(3.3rem,6.4vw,6.0rem)] font-normal leading-[0.95] tracking-[-0.045em] text-[#1d1d1f]">
            Run Opal for $0.00.
            <br />
            Or pennies per{' '}
            <span className="inline-flex items-baseline">
              <span>(</span>
              <span>task</span>
              <span>)</span>
            </span>
          </h1>
          <p className="mt-6 text-[15px] font-medium leading-[1.5] text-[#6e6e73] max-w-[650px]">
            Opal is MIT / Apache-2.0 open-source software. There is no Opal cloud account, no telemetry server, and no $20/month SaaS markup.
          </p>
        </div>

        {/* Interactive Monthly Cost Calculator */}
        <div className="mt-12 bg-white rounded-[24px] p-8 md:p-10 border border-black/[0.05] shadow-[0_6px_28px_rgba(0,0,0,0.03)]">
          <div className="flex flex-col md:flex-row md:items-center justify-between gap-6 pb-8 border-b border-[#f0f0f2]">
            <div>
              <div className="text-[13px] font-medium text-[#6e6e73]">INTERACTIVE MONTHLY ESTIMATOR</div>
              <h2 className="text-[28px] font-normal tracking-[-0.03em] text-[#1d1d1f] mt-1">
                {tasksPerMonth} desktop tasks / month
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
            <span>Download Opal-Setup.exe ($0.00)</span>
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
            30-SECOND ONBOARDING · DEVELOPER MCP · OPEN-SOURCE CREDITS
          </div>
          <h1 className="text-[clamp(3.3rem,6.4vw,6.0rem)] font-normal leading-[0.95] tracking-[-0.045em] text-[#1d1d1f]">
            One installer.
            <br />
            Built on open{' '}
            <span className="inline-flex items-baseline">
              <span>(</span>
              <span>shoulders</span>
              <span>)</span>
            </span>
          </h1>
        </div>

        {/* Consumer 1-Click Setup Visual Card */}
        <div className="mt-12 bg-white rounded-[24px] p-8 md:p-10 border border-black/[0.04] grid grid-cols-1 lg:grid-cols-12 gap-10 items-center">
          <div className="lg:col-span-6 space-y-5">
            <span className="px-3 py-1 rounded-full bg-[#f5f5f7] text-[12px] font-medium text-[#1d1d1f]">
              FOR EVERYDAY USERS · NO TERMINAL
            </span>
            <h2 className="text-[36px] font-normal leading-[1.06] tracking-[-0.035em] text-[#1d1d1f]">
              Download Opal-Setup.exe and pick your mode in the popup
            </h2>
            <ol className="divide-y divide-[#f0f0f2] border-t border-b border-[#f0f0f2] text-[14px] font-medium text-[#1d1d1f]">
              <li className="py-3.5">1. Download and launch Opal-Setup.exe on Windows 11 (x64).</li>
              <li className="py-3.5">2. Select 100% Free Local Mode ($0.00) or paste a Google AI Studio key.</li>
              <li className="py-3.5">3. Tap your rear mouse side button (XBUTTON1) or Alt+Space anytime.</li>
              <li className="py-3.5">4. Move your mouse 12 px to stop and reclaim control in 10.74 ms.</li>
            </ol>
            <button
              type="button"
              onClick={onOpenDownload}
              className="inline-flex items-center gap-2.5 px-6 py-3.5 rounded-full bg-[#1d1d1f] text-white text-[14px] font-medium hover:bg-black transition-colors cursor-pointer"
            >
              <span>Download Opal-Setup.exe</span>
              <span aria-hidden="true">→</span>
            </button>
          </div>

          <div className="lg:col-span-6 flex justify-center">
            <img
              src="/opal/setup_free.png"
              alt="Real Windows 11 Opal Setup Popup"
              className="w-full max-w-[440px] rounded-[20px] shadow-[0_24px_65px_rgba(0,0,0,0.14)] border border-black/10"
            />
          </div>
        </div>

        {/* Developer MCP Config + Upstream @lymvista Attribution Side-by-Side */}
        <div className="mt-8 grid grid-cols-1 lg:grid-cols-2 gap-8">
          {/* Developer MCP Card */}
          <div className="bg-white rounded-[24px] p-8 md:p-9 border border-black/[0.04] flex flex-col justify-between">
            <div>
              <div className="text-[12px] font-medium text-[#8e8e93] mb-2">FOR CODING AGENTS · $0.00 LOCAL STDIO</div>
              <h3 className="text-[28px] font-normal tracking-[-0.03em] text-[#1d1d1f] mb-3">
                Connect Claude Code, OpenAI Codex, Cursor & Antigravity
              </h3>
              <p className="text-[13.5px] leading-[1.48] text-[#6e6e73] mb-5">
                Opal-Setup.exe installs deskdive.exe automatically under %LOCALAPPDATA%\DeskDive\bin. Add this snippet to your agent’s mcp.json:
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

          {/* Dedicated @lymvista Upstream Attribution Card */}
          <div className="bg-[#161618] text-[#f5f5f7] rounded-[24px] p-8 md:p-9 flex flex-col justify-between">
            <div>
              <div className="text-[12px] font-medium text-[#98989d] mb-2">
                OPEN-SOURCE ATTRIBUTION · MIT OR APACHE-2.0
              </div>
              <h3 className="text-[32px] font-normal leading-[1.08] tracking-[-0.035em] text-white mb-4">
                Core Rust engine created by @lymvista
              </h3>
              <p className="text-[14px] leading-[1.55] text-white/80 mb-6">
                Opal builds directly upon DeskDive — the pure-Rust computer-use engine, scene-fenced MCP server, and Win32 / Linux / macOS input substrate authored by @lymvista. Opal adds the .NET 10 Smoked-Obsidian Liquid Glass Dynamic Island, 1-click consumer setup wizard, PerMonitorV2 mixed-DPI pipeline, Gemini 4 Live duplex voice with Ambient Room Shield, and CREATE_NO_WINDOW CLI delegation.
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
                  <span>Dual License</span>
                  <span className="text-white/70">MIT OR Apache-2.0</span>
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
