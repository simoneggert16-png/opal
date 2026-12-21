import React, { useEffect, useState } from 'react';
import { OpalMark } from './OpalMark';

interface McpStudioSectionProps {
  posterUrls: string[];
}

type AgentKey = 'Claude Code' | 'OpenAI Codex' | 'Cursor' | 'Antigravity';

const MCP_TOOLS = [
  'desktop_observe',
  'desktop_act',
  'desktop_batch',
  'overlay_annotate',
  'session_status',
  'session_resume',
  'session_stop',
];

export const McpStudioSection: React.FC<McpStudioSectionProps> = ({ posterUrls }) => {
  const [agent, setAgent] = useState<AgentKey>('Claude Code');
  const [step, setStep] = useState<0 | 1 | 2>(1);
  const [typedDraft, setTypedDraft] = useState('');
  const [customInput, setCustomInput] = useState('');
  const [paused, setPaused] = useState(false);

  useEffect(() => {
    if (paused) return;
    const drafts = [
      'Inspect the live Windows 11 build on Monitor 1.',
      'Click Finish & Start Opal and verify 60 FPS.',
      'Annotate the Save button and capture CF_DIB.',
    ];
    let charIdx = 0;
    const activeStep: 0 | 1 | 2 = step;
    setTypedDraft('');

    const typeTimer = window.setInterval(() => {
      const nextText = drafts[(activeStep + 1) % 3];
      charIdx += 1;
      if (charIdx <= nextText.length) {
        setTypedDraft(nextText.slice(0, charIdx));
      } else {
        window.clearInterval(typeTimer);
      }
    }, 52);

    const advanceTimer = window.setTimeout(() => {
      const next = ((activeStep + 1) % 3) as 0 | 1 | 2;
      setStep(next);
    }, 4500);

    return () => {
      window.clearInterval(typeTimer);
      window.clearTimeout(advanceTimer);
    };
  }, [step, paused]);

  const handleSubmit = (e: React.FormEvent) => {
    e.preventDefault();
    if (!customInput.trim()) return;
    setPaused(true);
    setStep((prev) => ((prev + 1) % 3) as 0 | 1 | 2);
    setCustomInput('');
  };

  const isInspectMode = step === 2;
  const toastMessage =
    step === 0
      ? `${agent} observed DISPLAY2 (3440×1440 · rev #41)`
      : step === 1
        ? `${agent} clicked “Finish & Start Opal” (0.0 px drift)`
        : `${agent} verified UI & copied 147 ms CF_DIB frame`;

  const cursorStyle =
    step === 0
      ? { left: '46%', top: '74%' }
      : step === 1
        ? { left: '44%', top: '52%' }
        : { left: '78%', top: '78%' };

  return (
    <section id="mcp" className="relative w-full py-28 md:py-36 px-6 md:px-14 bg-[#f5f5f7]">
      <div className="max-w-[1320px] mx-auto">
        {/* TOP HEADER ROW */}
        <div className="grid grid-cols-1 lg:grid-cols-12 gap-10 items-end mb-16">
          <div className="lg:col-span-7">
            <h2 className="text-[clamp(3.3rem,6vw,5.5rem)] font-normal leading-[0.96] tracking-[-0.045em] text-[#1d1d1f]">
              Connect your AI
              <br />
              agent through
              <br />
              <span className="inline-flex items-center gap-3">
                <span aria-hidden="true">→</span>
                <span>MCP</span>
              </span>
            </h2>

            {/* Tilted floating white pills matching Premotio's exact visual craft */}
            <div className="flex flex-wrap items-center gap-4 mt-10">
              {(
                [
                  { name: 'Claude Code', rot: '-rotate-[4deg]', glyph: '✸', color: '#d97757', s: 1 },
                  { name: 'OpenAI Codex', rot: 'rotate-[3deg] translate-y-2.5', glyph: '◎', color: '#1d1d1f', s: 0 },
                  { name: 'Cursor', rot: '-rotate-[2.5deg]', glyph: '◆', color: '#1d1d1f', s: 2 },
                  { name: 'Antigravity', rot: 'rotate-[2deg] translate-y-1.5', glyph: '✦', color: '#1d1d1f', s: 1 },
                ] as const
              ).map((pill) => {
                const selected = agent === pill.name;
                return (
                  <button
                    key={pill.name}
                    type="button"
                    onClick={() => {
                      setPaused(true);
                      setAgent(pill.name);
                      setStep(pill.s as 0 | 1 | 2);
                    }}
                    className={`inline-flex items-center gap-2.5 px-5 py-2.5 rounded-full bg-white shadow-[0_10px_28px_rgba(0,0,0,0.07)] border text-[15px] font-medium text-[#1d1d1f] ${pill.rot} hover:rotate-0 transition-all duration-300 cursor-pointer ${
                      selected ? 'border-[#1d1d1f]' : 'border-black/[0.04]'
                    }`}
                  >
                    <span style={{ color: pill.color }} className="text-[16px] leading-none" aria-hidden="true">
                      {pill.glyph}
                    </span>
                    <span>{pill.name}</span>
                  </button>
                );
              })}
            </div>
          </div>

          <div className="lg:col-span-5 grid grid-cols-1 sm:grid-cols-2 gap-6">
            <p className="text-[13px] font-medium leading-[1.45] text-[#1d1d1f]">
              deskdive mcp runs locally over stdio for $0.00 — giving terminal agents real Windows 11 eyes and hands.
            </p>
            <p className="text-[13px] font-medium leading-[1.45] text-[#1d1d1f] sm:translate-y-7">
              Or speak into Opal’s Dynamic Island to prompt installed CLIs invisibly via CREATE_NO_WINDOW.
            </p>
          </div>
        </div>

        {/* MAIN INTERACTIVE MCP STUDIO WORKBENCH */}
        <div className="grid grid-cols-1 lg:grid-cols-12 gap-8 items-center">
          {/* LEFT: Floating opal × Agent Chat Card */}
          <div className="lg:col-span-4 bg-white rounded-[22px] shadow-[0_20px_60px_rgba(0,0,0,0.08)] border border-black/[0.05] overflow-hidden flex flex-col h-[500px]">
            <div className="px-5 py-4 border-b border-[#f0f0f2] flex items-center justify-between">
              <div className="flex items-center gap-2 text-[13px] font-medium text-[#1d1d1f]">
                <OpalMark size={20} />
                <span className="font-semibold tracking-tight">opal</span>
                <span className="text-[#c7c7cc] text-[12px]">×</span>
                <span>{agent}</span>
              </div>
              <span className="text-[12px] text-[#8e8e93] font-medium tabular">$0 · stdio</span>
            </div>

            <div className="flex-1 p-5 flex flex-col justify-end gap-3.5 overflow-hidden">
              {step >= 1 && (
                <>
                  <div className="self-end bg-[#1d1d1f] text-white text-[13px] font-medium px-4 py-2 rounded-full">
                    Test the live Windows 11 build and click Finish.
                  </div>
                  <div className="flex items-center gap-3">
                    <div className="w-9 h-9 rounded-[8px] overflow-hidden bg-[#f0f0f2] shrink-0 border border-black/5">
                      {posterUrls[1] && (
                        <img src={posterUrls[1]} alt="" className="w-full h-full object-cover" />
                      )}
                    </div>
                    <div className="text-[12px] leading-snug">
                      <div className="text-[#8e8e93] font-medium">deskdive / desktop_observe</div>
                      <div className="text-[#6e6e73]">3440×1440 · scene_rev 41</div>
                    </div>
                  </div>
                  <div className="text-[13px] text-[#1d1d1f]">
                    Clicked “Finish & Start Opal” — Dynamic Island live at 60 FPS.
                  </div>
                </>
              )}

              {step === 2 && (
                <>
                  <div className="self-end bg-[#8e8e93] text-white text-[12px] font-medium px-3.5 py-1.5 rounded-full">
                    Annotate UI and verify DWM screenshot.
                  </div>
                  <div className="flex items-center gap-3">
                    <div className="w-9 h-9 rounded-[8px] overflow-hidden bg-[#f0f0f2] shrink-0 border border-black/5">
                      {posterUrls[6] && (
                        <img src={posterUrls[6]} alt="" className="w-full h-full object-cover" />
                      )}
                    </div>
                    <div className="text-[12px] leading-snug">
                      <div className="text-[#8e8e93] font-medium">deskdive / overlay_annotate</div>
                      <div className="text-[#6e6e73]">147 ms CF_DIB · HUD excluded</div>
                    </div>
                  </div>
                  <div className="text-[13px] text-[#1d1d1f]">
                    Visual check passed — 0 console or layout regressions.
                  </div>
                </>
              )}

              {step === 0 && (
                <div className="space-y-2.5 pb-6">
                  <div className="text-[12px] text-[#8e8e93]">
                    deskdive mcp listening on local stdio ($0.00/mo)...
                  </div>
                  <div className="h-2.5 w-3/4 rounded-full bg-[#ececf0]" />
                  <div className="h-2.5 w-1/2 rounded-full bg-[#ececf0]" />
                </div>
              )}
            </div>

            <form onSubmit={handleSubmit} className="p-4 pt-2">
              <div className="flex items-center justify-between gap-2 px-4 py-2 rounded-full border border-[#1d1d1f]/75 bg-white">
                <input
                  type="text"
                  value={customInput || (!paused ? typedDraft : '')}
                  onChange={(e) => {
                    setPaused(true);
                    setCustomInput(e.target.value);
                  }}
                  placeholder="Send a desktop action via MCP..."
                  className="flex-1 bg-transparent text-[13px] text-[#1d1d1f] placeholder-[#8e8e93] outline-none"
                />
                <button
                  type="submit"
                  aria-label="Send prompt to Opal DeskDive MCP"
                  className="w-7 h-7 rounded-full bg-[#1d1d1f] text-white flex items-center justify-center text-[12px] cursor-pointer hover:opacity-85 transition-opacity shrink-0"
                >
                  ↵
                </button>
              </div>
            </form>
          </div>

          {/* RIGHT: Live Windows 11 Desktop & DeskDive MCP Inspector */}
          <div className="lg:col-span-8 relative bg-white rounded-[18px] shadow-[0_22px_65px_rgba(0,0,0,0.08)] border border-[#e5e5ea] overflow-hidden flex flex-col h-[500px]">
            <div className="h-9 px-3.5 border-b border-[#ececf0] flex items-center justify-between text-[10px] text-[#6e6e73] shrink-0">
              <div className="flex items-center gap-2">
                <OpalMark size={15} />
                <span className="font-semibold text-[#1d1d1f]">deskdive mcp</span>
                <span className="text-[#c7c7cc]">/</span>
                <span className="text-[#1d1d1f]/80">DISPLAY2 (3440×1440) + DISPLAY1 (2880×1800)</span>
              </div>
              <div className="flex items-center gap-2">
                <span className="px-2.5 py-0.5 rounded-full bg-[#f5f5f7] text-[#1d1d1f] text-[9px] font-medium tabular">
                  CREATE_NO_WINDOW
                </span>
                <span className="px-2.5 py-0.5 rounded-full bg-[#1d1d1f] text-white text-[9px] font-medium tabular">
                  $0.00 / mo
                </span>
              </div>
            </div>

            <div className="flex-1 min-h-0 flex relative">
              {/* Left Monitor & Window Targets */}
              <div className="hidden sm:flex w-[148px] border-r border-[#ececf0] p-2.5 flex-col gap-2 bg-[#fafafa] shrink-0">
                <div className="flex items-baseline justify-between">
                  <span className="text-[11px] font-medium text-[#1d1d1f]">Live Windows</span>
                  <span className="text-[9px] text-[#8e8e93] tabular">Win32</span>
                </div>
                <div className="grid grid-cols-2 gap-1.5">
                  {[
                    { name: 'Win32 QA', img: posterUrls[5], active: true },
                    { name: 'Legacy ERP', img: posterUrls[6], active: step === 1 },
                    { name: 'Blender 3D', img: posterUrls[9], active: false },
                    { name: 'Dual-DPI', img: posterUrls[12], active: step === 2 },
                    { name: 'Ollama $0', img: posterUrls[13], active: false },
                    { name: 'install.ps1', img: posterUrls[15], active: false },
                  ].map((r) => (
                    <div key={r.name} className="flex flex-col gap-0.5">
                      <div
                        className={`aspect-[3/4] rounded-[5px] overflow-hidden bg-black relative border ${
                          r.active ? 'border-[#1d1d1f]' : 'border-transparent'
                        }`}
                      >
                        {r.img && <img src={r.img} alt="" className="w-full h-full object-cover" />}
                        {r.active && (
                          <span className="absolute bottom-0.5 left-0.5 px-1 rounded bg-black/80 text-white text-[6.5px]">
                            ✓ Target
                          </span>
                        )}
                      </div>
                      <span className="text-[8px] font-medium text-[#1d1d1f]">{r.name}</span>
                    </div>
                  ))}
                </div>
              </div>

              {/* Center Live 3D Ring / Annotated Desktop Preview */}
              <div className="flex-1 min-w-0 flex flex-col bg-[#ebebf0] relative">
                <div className="flex-1 min-h-0 flex items-center justify-center p-3 relative overflow-hidden">
                  <div
                    className="relative h-full aspect-[4/3] max-w-full rounded-[12px] bg-[#090a0d] overflow-hidden flex items-center justify-center shadow-lg"
                    style={{ perspective: '700px' }}
                  >
                    <div
                      className="relative w-full h-full flex items-center justify-center"
                      style={{
                        transformStyle: 'preserve-3d',
                        transform: isInspectMode
                          ? 'scale(1.0)'
                          : 'rotateX(18deg) rotateZ(-18deg)',
                      }}
                    >
                      <div
                        className="relative w-full h-full flex items-center justify-center"
                        style={{
                          transformStyle: 'preserve-3d',
                          animation: isInspectMode
                            ? 'none'
                            : 'pm-mcp-ring-spin 20s linear infinite',
                        }}
                      >
                        {Array.from({ length: 10 }).map((_, i) => {
                          const a = (i / 10) * Math.PI * 2;
                          const x = Math.sin(a) * 102;
                          const z = Math.cos(a) * 102;
                          const url = posterUrls[(14 + i) % Math.max(1, posterUrls.length)];
                          return (
                            <div
                              key={i}
                              className="absolute w-[60px] h-[80px] rounded-[4px] overflow-hidden shadow-md"
                              style={{
                                transform: isInspectMode
                                  ? `translate3d(${(i - 4.5) * 38}px, ${Math.cos(i) * 14}px, ${i * 3}px)`
                                  : `translate3d(${x}px, 0px, ${z}px) rotateY(${(a * 180) / Math.PI}deg)`,
                                opacity: isInspectMode ? (i >= 3 && i <= 6 ? 1 : 0.25) : 0.96,
                              }}
                            >
                              {url && <img src={url} alt="" className="w-full h-full object-cover" />}
                            </div>
                          );
                        })}
                      </div>
                    </div>
                  </div>

                  {/* Floating white action toast */}
                  <div className="absolute bottom-3 left-1/2 -translate-x-1/2 px-3.5 py-1.5 rounded-full bg-white shadow-[0_8px_24px_rgba(0,0,0,0.12)] border border-black/[0.06] flex items-center gap-2.5 whitespace-nowrap z-20">
                    <span className="text-[11px] font-medium text-[#1d1d1f]">{toastMessage}</span>
                    <button
                      type="button"
                      onClick={() => {
                        setPaused(true);
                        setStep((prev) => (prev === 0 ? 2 : ((prev - 1) as 0 | 1 | 2)));
                      }}
                      className="text-[11px] text-[#8e8e93] hover:text-[#1d1d1f] cursor-pointer"
                    >
                      Step
                    </button>
                  </div>
                </div>

                {/* Bottom Fencing Strip */}
                <div className="bg-white border-t border-[#ececf0] px-3 py-2 shrink-0 flex items-center justify-between text-[9px]">
                  <span className="font-medium text-[#1d1d1f] tabular">
                    Fence: (gen_id: 7, seq: {18 + step}, scene_rev: {40 + step})
                  </span>
                  <span className="text-[#6e6e73]">Core: @lymvista/DeskDive · MIT / Apache-2.0</span>
                </div>
              </div>

              {/* Right MCP Tools & Safety Fencing Inspector */}
              <div className="hidden md:flex w-[182px] border-l border-[#ececf0] p-2.5 flex-col gap-2 bg-white text-[9px] shrink-0">
                <div>
                  <div className="font-medium text-[#1d1d1f] text-[11px]">
                    MCP Tools <span className="text-[#8e8e93] text-[8px]">6 exposed</span>
                  </div>
                  <div className="text-[8px] text-[#8e8e93]">Rust stdio · zero API cost</div>
                </div>
                <div className="flex flex-col gap-1 pt-1 border-t border-[#f0f0f2]">
                  {MCP_TOOLS.map((tool, idx) => {
                    const active =
                      (step === 0 && idx === 0) ||
                      (step === 1 && idx === 1) ||
                      (step === 2 && idx === 2);
                    return (
                      <div
                        key={tool}
                        className={`px-2 py-1 rounded-[6px] flex items-center justify-between tabular ${
                          active ? 'bg-[#1d1d1f] text-white font-medium' : 'bg-[#f5f5f7] text-[#1d1d1f]'
                        }`}
                      >
                        <code>{tool}</code>
                        <span className="text-[7.5px] opacity-75">{active ? 'live' : 'ok'}</span>
                      </div>
                    );
                  })}
                </div>
                <div className="text-[7.5px] font-medium text-[#8e8e93] uppercase pt-1 border-t border-[#f0f0f2]">
                  Safety Guards
                </div>
                <div className="h-5 rounded-full bg-[#f5f5f7] px-2 flex items-center justify-between">
                  <span className="text-[#6e6e73]">Human yield</span>
                  <span className="tabular font-medium text-[#1d1d1f]">10.74 ms</span>
                </div>
                <div className="h-5 rounded-full bg-[#f5f5f7] px-2 flex items-center justify-between">
                  <span className="text-[#6e6e73]">Detach child</span>
                  <span className="font-medium text-[#1d1d1f]">ShellExecuteW</span>
                </div>
              </div>

              {/* Animated Floating AI Cursor */}
              <div
                className="pointer-events-none absolute z-30 transition-all duration-700 ease-[cubic-bezier(0.22,1,0.36,1)]"
                style={cursorStyle}
              >
                <svg width="14" height="14" viewBox="0 0 16 16" fill="#1d1d1f" className="-mb-1 -ml-1">
                  <path d="M1 1l5 13 2-5 5-2L1 1z" />
                </svg>
                <div className="ml-2 inline-flex items-center gap-1 px-2.5 py-1 rounded-full bg-[#1d1d1f] text-white text-[10px] font-medium shadow-lg">
                  <span>{agent}</span>
                </div>
              </div>
            </div>
          </div>
        </div>
      </div>
    </section>
  );
};
