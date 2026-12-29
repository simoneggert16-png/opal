import React, { useEffect, useRef, useState } from 'react';
import { OpalMark } from './OpalMark';

type AgentKey = 'Claude Code' | 'OpenAI Codex' | 'Cursor' | 'Antigravity';

// Exact 7 stdio MCP tools exposed by deskdive-core/src/mcp.rs
const MCP_TOOLS = [
  'desktop_observe',
  'desktop_act',
  'desktop_batch',
  'overlay_annotate',
  'session_status',
  'session_resume',
  'session_stop',
] as const;

interface LiveTarget {
  name: string;
  img: string;
  step: 0 | 1 | 2;
  isPortrait?: boolean;
}

const LIVE_TARGETS: LiveTarget[] = [
  { name: 'Flow Whisper', img: '/opal/v4/v4_02_flow_studio.jpg', step: 0 },
  { name: 'Chrome Gmail', img: '/opal/v4/v4_03_gmail_dictation.jpg', step: 0 },
  { name: 'Ledger Form', img: '/opal/v4/v4_04_ledger_receipt.jpg', step: 2 },
  { name: 'File Explorer', img: '/opal/v4/v4_05_explorer_sort.jpg', step: 2 },
  { name: 'Excel Chart', img: '/opal/v4/v4_10_excel_live.jpg', step: 1 },
  { name: 'Controls Tab', img: '/opal/v4/flow_studio_controls.png', step: 0, isPortrait: true },
];

export const McpStudioSection: React.FC = () => {
  const sectionRef = useRef<HTMLElement>(null);
  const [inView, setInView] = useState(false);
  const [agent, setAgent] = useState<AgentKey>('Claude Code');
  const [step, setStep] = useState<0 | 1 | 2>(1);
  const [selectedTargetIdx, setSelectedTargetIdx] = useState<number | null>(null);
  const [typedDraft, setTypedDraft] = useState('');
  const [customInput, setCustomInput] = useState('');
  const [lastSubmittedPrompt, setLastSubmittedPrompt] = useState<string | null>(null);
  const [paused, setPaused] = useState(false);

  // Gate typing animation & auto-advance timers strictly on viewport visibility
  useEffect(() => {
    const el = sectionRef.current;
    if (!el) return;
    const io = new IntersectionObserver(
      ([entry]) => setInView(entry.isIntersecting),
      { threshold: 0.1 }
    );
    io.observe(el);
    return () => io.disconnect();
  }, []);

  useEffect(() => {
    if (paused || !inView) return;
    const drafts = [
      'Inspect the live Windows 11 build on Display 2.',
      'Annotate the chart control with overlay_annotate (< 2 ms).',
      'Run desktop_batch on Virtual Screen & capture CF_DIB.',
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
      setSelectedTargetIdx(null);
      setStep(next);
    }, 4500);

    return () => {
      window.clearInterval(typeTimer);
      window.clearTimeout(advanceTimer);
    };
  }, [step, paused, inView]);

  const handleSubmit = (e: React.FormEvent) => {
    e.preventDefault();
    const trimmed = customInput.trim();
    if (!trimmed) return;
    setPaused(true);
    setLastSubmittedPrompt(trimmed);
    setSelectedTargetIdx(null);
    setStep((prev) => ((prev + 1) % 3) as 0 | 1 | 2);
    setCustomInput('');
  };

  const selectedTarget = selectedTargetIdx !== null ? LIVE_TARGETS[selectedTargetIdx] : null;
  const activePreviewImg = selectedTarget
    ? selectedTarget.img
    : step === 0
      ? '/opal/v4/v4_02_flow_studio.jpg'
      : step === 1
        ? '/opal/v4/v4_10_excel_live.jpg'
        : '/opal/v4/v4_04_ledger_receipt.jpg';
  const activePreviewPortrait = Boolean(selectedTarget?.isPortrait);

  const toastMessage = selectedTarget
    ? `${agent} focused ${selectedTarget.name} via desktop_observe (rev #41)`
    : step === 0
      ? `${agent} observed Opal Flow on DISPLAY2 (3440×1440 · rev #41)`
      : step === 1
        ? `${agent} called overlay_annotate (< 2 ms · 0.0 px drift)`
        : `${agent} verified Ledger via desktop_batch (147 ms CF_DIB)`;

  const activeTargetHighlightIdx =
    selectedTargetIdx !== null
      ? selectedTargetIdx
      : step === 0
        ? 0
        : step === 1
          ? 4
          : 2;

  return (
    <section
      id="mcp"
      ref={sectionRef}
      className="relative w-full py-24 md:py-32 px-6 md:px-14 bg-[#f5f5f7]"
    >
      <div className="max-w-[1320px] mx-auto">
        {/* TOP HEADER ROW */}
        <div className="grid grid-cols-1 lg:grid-cols-12 gap-10 items-end mb-14">
          <div className="lg:col-span-7">
            <h2 className="text-[clamp(3.2rem,5.8vw,5.2rem)] font-normal leading-[0.96] tracking-[-0.045em] text-[#1d1d1f]">
              Connect your AI
              <br />
              agent through
              <br />
              <span className="inline-flex items-center gap-3">
                <span aria-hidden="true">→</span>
                <span>MCP</span>
              </span>
            </h2>

            {/* Pure Monochrome Agent Pills */}
            <div className="flex flex-wrap items-center gap-3 mt-9" role="group" aria-label="Select AI coding agent">
              {(
                [
                  { name: 'Claude Code', glyph: '●', s: 1 },
                  { name: 'OpenAI Codex', glyph: '◎', s: 0 },
                  { name: 'Cursor', glyph: '◆', s: 2 },
                  { name: 'Antigravity', glyph: '✦', s: 1 },
                ] as const
              ).map((pill) => {
                const selected = agent === pill.name;
                return (
                  <button
                    key={pill.name}
                    type="button"
                    aria-pressed={selected}
                    onClick={() => {
                      setPaused(true);
                      setAgent(pill.name);
                      setSelectedTargetIdx(null);
                      setStep(pill.s as 0 | 1 | 2);
                    }}
                    className={`inline-flex items-center gap-2.5 px-5 py-2.5 rounded-full text-[14.5px] font-medium transition-all duration-200 cursor-pointer border ${
                      selected
                        ? 'bg-[#090a0f] text-white border-[#090a0f] shadow-[0_10px_28px_rgba(0,0,0,0.14)]'
                        : 'bg-white text-[#1d1d1f] border-black/[0.06] hover:border-black/30'
                    }`}
                  >
                    <span
                      className={`text-[13px] leading-none ${
                        selected ? 'text-[#38bdf8]' : 'text-[#1d1d1f]'
                      }`}
                      aria-hidden="true"
                    >
                      {pill.glyph}
                    </span>
                    <span>{pill.name}</span>
                  </button>
                );
              })}
            </div>
          </div>

          <div className="lg:col-span-5 grid grid-cols-1 sm:grid-cols-2 gap-6">
            <p className="text-[13.5px] font-medium leading-[1.48] text-[#1d1d1f]">
              deskdive mcp runs locally over stdio for $0.00 — giving terminal agents physical Windows 11 eyes, overlays, and hands.
            </p>
            <p className="text-[13.5px] font-medium leading-[1.48] text-[#515154]">
              Or speak into Opal’s Dynamic Island to prompt installed CLIs invisibly via CREATE_NO_WINDOW with zero open network ports.
            </p>
          </div>
        </div>

        {/* MAIN INTERACTIVE MCP STUDIO WORKBENCH */}
        <div className="grid grid-cols-1 lg:grid-cols-12 gap-7 items-center">
          {/* LEFT: Floating opal × Agent Chat Card */}
          <div className="lg:col-span-4 bg-white rounded-[22px] shadow-[0_20px_60px_rgba(0,0,0,0.07)] border border-black/[0.06] overflow-hidden flex flex-col h-[490px]">
            <div className="px-5 py-4 border-b border-[#f0f0f2] flex items-center justify-between gap-2">
              <div className="flex items-center gap-2 text-[13px] font-medium text-[#1d1d1f] min-w-0">
                <OpalMark size={20} />
                <span className="font-semibold tracking-tight">opal</span>
                <span className="text-[#6e6e73] text-[12px]">×</span>
                <span className="truncate">{agent}</span>
              </div>
              <div className="flex items-center gap-2 shrink-0">
                <span className="text-[11px] font-mono text-[#0369a1] font-medium tabular hidden sm:inline">
                  $0 · stdio
                </span>
                <button
                  type="button"
                  aria-pressed={paused}
                  onClick={() => setPaused((p) => !p)}
                  className="px-2.5 py-1 rounded-full bg-[#f5f5f7] text-[#1d1d1f] text-[11px] font-medium border border-black/[0.08] hover:border-black/25 cursor-pointer"
                >
                  {paused ? 'Resume' : 'Pause'}
                </button>
              </div>
            </div>

            <div className="flex-1 p-5 flex flex-col justify-end gap-3.5 overflow-y-auto">
              {lastSubmittedPrompt && (
                <>
                  <div className="self-end bg-[#090a0f] text-white text-[13px] font-medium px-4 py-2 rounded-2xl max-w-[92%]">
                    {lastSubmittedPrompt}
                  </div>
                  <div className="text-[12px] text-[#515154]">
                    Dispatched to <code className="font-mono text-[#0369a1]">deskdive mcp</code> ({agent}) — scene fence verified.
                  </div>
                </>
              )}

              {step >= 1 && (
                <>
                  <div className="self-end bg-[#090a0f] text-white text-[13px] font-medium px-4 py-2 rounded-2xl">
                    Annotate the chart button in Excel and verify 0.0 px drift.
                  </div>
                  <div className="flex items-center gap-3">
                    <div className="w-10 h-10 rounded-[8px] overflow-hidden bg-[#090a0f] shrink-0 border border-black/10">
                      <img src="/opal/v4/v4_10_excel_live.jpg" alt="" className="w-full h-full object-cover" />
                    </div>
                    <div className="text-[12px] leading-snug">
                      <div className="text-[#1d1d1f] font-semibold">deskdive / overlay_annotate</div>
                      <div className="text-[#6e6e73]">3440×1440 · &lt; 2 ms overlay</div>
                    </div>
                  </div>
                  <div className="text-[13px] text-[#1d1d1f]">
                    Monochrome annotation drawn live over Insert Chart — target coordinates locked.
                  </div>
                </>
              )}

              {step === 2 && (
                <>
                  <div className="self-end bg-[#515154] text-white text-[12px] font-medium px-3.5 py-1.5 rounded-2xl">
                    Fill Ledger Finance fields and pause before submit.
                  </div>
                  <div className="flex items-center gap-3">
                    <div className="w-10 h-10 rounded-[8px] overflow-hidden bg-[#090a0f] shrink-0 border border-black/10">
                      <img src="/opal/v4/v4_04_ledger_receipt.jpg" alt="" className="w-full h-full object-cover" />
                    </div>
                    <div className="text-[12px] leading-snug">
                      <div className="text-[#1d1d1f] font-semibold">deskdive / desktop_batch</div>
                      <div className="text-[#6e6e73]">147 ms CF_DIB · HUD excluded</div>
                    </div>
                  </div>
                </>
              )}

              {step === 0 && !lastSubmittedPrompt && (
                <div className="space-y-2.5 pb-6">
                  <div className="text-[12px] text-[#6e6e73]">
                    deskdive mcp listening on local stdio ($0.00/mo · DPAPI hardened)...
                  </div>
                  <div className="h-2.5 w-3/4 rounded-full bg-[#ececf0]" />
                  <div className="h-2.5 w-1/2 rounded-full bg-[#ececf0]" />
                </div>
              )}
            </div>

            <form onSubmit={handleSubmit} className="p-4 pt-2">
              <div className="flex items-center justify-between gap-2 px-4 py-2 rounded-full border border-[#1d1d1f]/65 bg-white">
                <input
                  type="text"
                  value={customInput || (!paused ? typedDraft : '')}
                  onChange={(e) => {
                    setPaused(true);
                    setCustomInput(e.target.value);
                  }}
                  placeholder="Send a desktop action via MCP..."
                  className="flex-1 bg-transparent text-[13px] text-[#1d1d1f] placeholder-[#6e6e73] outline-none"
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
          <div className="lg:col-span-8 relative bg-white rounded-[22px] shadow-[0_22px_65px_rgba(0,0,0,0.08)] border border-black/[0.06] overflow-hidden flex flex-col h-[490px]">
            <div className="h-10 px-4 border-b border-[#ececf0] flex items-center justify-between text-[10.5px] text-[#6e6e73] shrink-0">
              <div className="flex items-center gap-2 min-w-0">
                <OpalMark size={15} />
                <span className="font-semibold text-[#1d1d1f] shrink-0">deskdive mcp</span>
                <span className="text-[#6e6e73]">/</span>
                <span className="text-[#1d1d1f]/80 hidden sm:inline truncate">
                  DISPLAY2 (3440×1440) + Virtual Screen (1920×1080)
                </span>
              </div>
              <div className="flex items-center gap-2 shrink-0">
                <span className="px-2.5 py-0.5 rounded-full bg-[#f5f5f7] text-[#1d1d1f] text-[9.5px] font-mono">
                  23.9 MB RAM
                </span>
                <span className="px-2.5 py-0.5 rounded-full bg-[#090a0f] text-white text-[9.5px] font-mono">
                  $0.00 / mo
                </span>
              </div>
            </div>

            <div className="flex-1 min-h-0 flex relative">
              {/* Left Monitor & Clickable Real V4 Window Targets */}
              <div className="hidden sm:flex w-[156px] border-r border-[#ececf0] p-2.5 flex-col gap-2 bg-[#fafafa] shrink-0">
                <div className="flex items-baseline justify-between">
                  <span className="text-[11px] font-semibold text-[#1d1d1f]">Real Windows</span>
                  <span className="text-[9px] text-[#6e6e73] font-mono">Win32</span>
                </div>
                <div className="grid grid-cols-2 gap-1.5">
                  {LIVE_TARGETS.map((target, rIdx) => {
                    const active = activeTargetHighlightIdx === rIdx;
                    return (
                      <button
                        key={target.name}
                        type="button"
                        aria-pressed={active}
                        onClick={() => {
                          setPaused(true);
                          setSelectedTargetIdx(rIdx);
                          setStep(target.step);
                        }}
                        className="flex flex-col gap-0.5 text-left cursor-pointer group"
                      >
                        <div
                          className={`aspect-[4/3] w-full rounded-[6px] overflow-hidden bg-[#090a0f] relative border transition-colors ${
                            active
                              ? 'border-[#38bdf8] ring-1 ring-[#38bdf8]/40'
                              : 'border-black/10 group-hover:border-black/35'
                          }`}
                        >
                          <img
                            src={target.img}
                            alt={target.name}
                            className={`w-full h-full ${
                              target.isPortrait ? 'object-contain p-0.5 bg-[#090a0f]' : 'object-cover'
                            }`}
                          />
                        </div>
                        <span className="text-[8.5px] font-medium text-[#1d1d1f] truncate w-full">
                          {target.name}
                        </span>
                      </button>
                    );
                  })}
                </div>
              </div>

              {/* Center Real 1:1 Windows 11 Visual Frame (zero duplicate cursor overlay!) */}
              <div className="flex-1 min-w-0 flex flex-col bg-[#090a0f] relative">
                <div className="flex-1 min-h-0 flex items-center justify-center p-3 relative overflow-hidden">
                  <img
                    src={activePreviewImg}
                    alt="Live DeskDive MCP Windows 11 target"
                    className={`w-full h-full rounded-[12px] border border-white/12 transition-all duration-500 ${
                      activePreviewPortrait ? 'object-contain p-2 bg-[#090a0f]' : 'object-cover'
                    }`}
                  />

                  {/* Floating Monochrome Action Toast (clipped cleanly inside frame on narrow screens) */}
                  <div className="absolute bottom-4 left-1/2 -translate-x-1/2 max-w-[calc(100%-1.5rem)] px-3.5 py-1.5 rounded-full bg-[#090a0f]/92 border border-white/20 shadow-xl flex items-center gap-2 z-20 backdrop-blur-md">
                    <span className="w-1.5 h-1.5 rounded-full bg-[#38bdf8] shrink-0" />
                    <span className="text-[11px] font-medium text-white truncate min-w-0">
                      {toastMessage}
                    </span>
                    <button
                      type="button"
                      onClick={() => {
                        setPaused(true);
                        setSelectedTargetIdx(null);
                        setStep((prev) => ((prev + 1) % 3) as 0 | 1 | 2);
                      }}
                      className="text-[11px] text-[#7dd3fc] hover:text-white cursor-pointer shrink-0"
                    >
                      Next →
                    </button>
                  </div>
                </div>

                {/* Bottom Fencing Strip */}
                <div className="bg-white border-t border-[#ececf0] px-3 py-2 shrink-0 flex items-center justify-between gap-2 text-[9.5px]">
                  <span className="font-mono text-[#1d1d1f] tabular truncate">
                    Fence: (gen_id: 7, seq: {18 + step}, scene_rev: {40 + step})
                  </span>
                  <span className="text-[#6e6e73] shrink-0 hidden sm:inline">
                    Core: @lymvista/DeskDive · MIT / Apache-2.0
                  </span>
                </div>
              </div>

              {/* Right MCP Tools & Safety Inspector */}
              <div className="hidden md:flex w-[184px] border-l border-[#ececf0] p-2.5 flex-col gap-2 bg-white text-[9px] shrink-0">
                <div>
                  <div className="font-semibold text-[#1d1d1f] text-[11px]">
                    MCP Tools <span className="text-[#6e6e73] text-[8.5px]">7 exposed</span>
                  </div>
                  <div className="text-[8.5px] text-[#6e6e73]">Rust stdio · zero open ports</div>
                </div>
                <div className="flex flex-col gap-1 pt-1 border-t border-[#f0f0f2]">
                  {MCP_TOOLS.map((tool, idx) => {
                    const active =
                      (step === 0 && idx === 0) ||
                      (step === 1 && idx === 3) ||
                      (step === 2 && idx === 2);
                    return (
                      <div
                        key={tool}
                        className={`px-2 py-1 rounded-[6px] flex items-center justify-between tabular ${
                          active ? 'bg-[#090a0f] text-white font-medium' : 'bg-[#f5f5f7] text-[#1d1d1f]'
                        }`}
                      >
                        <code>{tool}</code>
                        <span className={`text-[7.5px] ${active ? 'text-[#7dd3fc]' : 'text-[#6e6e73]'}`}>
                          {active ? 'live' : 'ok'}
                        </span>
                      </div>
                    );
                  })}
                </div>
                <div className="text-[8px] font-semibold text-[#6e6e73] uppercase pt-1 border-t border-[#f0f0f2]">
                  Security &amp; Yield
                </div>
                <div className="h-5 rounded-full bg-[#f5f5f7] px-2 flex items-center justify-between">
                  <span className="text-[#6e6e73]">Human yield</span>
                  <span className="tabular font-semibold text-[#1d1d1f]">10.74 ms</span>
                </div>
                <div className="h-5 rounded-full bg-[#f5f5f7] px-2 flex items-center justify-between">
                  <span className="text-[#6e6e73]">Key storage</span>
                  <span className="font-semibold text-[#1d1d1f]">Win DPAPI</span>
                </div>
              </div>
            </div>
          </div>
        </div>
      </div>
    </section>
  );
};
