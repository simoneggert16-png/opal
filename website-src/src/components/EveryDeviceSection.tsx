import React, { useState } from 'react';
import { OpalMark } from './OpalMark';

type WorkspaceView = 'background' | 'peek' | 'brought';

const VSCREEN_LOGS = [
  { t: '00.12s', action: 'desktop_batch(5 steps)', detail: 'Filled expense fields on Virtual Screen · 0 cursor steal' },
  { t: '00.38s', action: 'Win32 CreateDesktopW', detail: 'Isolated OpalVirtualScreen (1920×1080) active' },
  { t: '00.64s', action: 'overlay_annotate', detail: 'Target controls verified · 0.0 px mixed-DPI drift' },
  { t: '00.91s', action: 'Safety Gate Armed', detail: 'Paused before Submit · Ready for Peek or Bring Here' },
];

/**
 * Pure Monochrome Black & White + Subtle Sky-Blue (#38BDF8) Windows 11 Isolated Virtual Screen Showcase.
 * Zero neon green, zero duplicate islands, matched Ledger capture on Virtual Screen & Peek PiP.
 */
export const EveryDeviceSection: React.FC = () => {
  const [viewMode, setViewMode] = useState<WorkspaceView>('peek');
  const [userClicks, setUserClicks] = useState(0);

  const testPillLabel =
    viewMode === 'brought'
      ? userClicks === 0
        ? 'Window brought to Display 1 · Click to interact'
        : `Brought window clicked ${userClicks}× on your screen`
      : userClicks === 0
        ? 'Click here to test — never disturbs Virtual Screen'
        : `Your screen clicked ${userClicks}× · Opal unaffected`;

  return (
    <section
      id="virtual-screen"
      className="relative w-full py-24 md:py-32 px-6 md:px-14 bg-[#f5f5f7] border-t border-black/[0.06]"
    >
      <div className="max-w-[1320px] mx-auto">
        {/* Editorial Header */}
        <div className="grid grid-cols-1 lg:grid-cols-12 gap-8 items-end mb-12">
          <div className="lg:col-span-7">
            <div className="text-[12.5px] font-semibold uppercase tracking-[0.08em] text-[#6e6e73] mb-3">
              WINDOWS 11 ISOLATED VIRTUAL SCREEN · 10× DESKTOP_BATCH
            </div>
            <h2 className="text-[clamp(3.0rem,5.4vw,4.9rem)] font-normal leading-[0.96] tracking-[-0.045em] text-[#1d1d1f]">
              Keep your screen.
              <br />
              Give Opal its own{' '}
              <span className="inline-flex items-baseline">
                <span>(</span>
                <span>virtual</span>
                <span>)</span>
              </span>{' '}
              display
            </h2>
          </div>

          <div className="lg:col-span-5">
            <p className="text-[15px] leading-[1.52] text-[#515154]">
              Working on one laptop screen or turned off your second monitor? Toggle{' '}
              <strong className="font-semibold text-[#1d1d1f]">Virtual Screen</strong> inside the monochrome
              Opal Dynamic Island. Your clicks never disturb Opal’s background tasks — and you can{' '}
              <strong className="font-semibold text-[#1d1d1f]">Peek Live</strong> or click{' '}
              <strong className="font-semibold text-[#1d1d1f]">Bring Here</strong> anytime.
            </p>
          </div>
        </div>

        {/* Interactive Monochrome Dynamic Island Switcher */}
        <div className="flex justify-center mb-10">
          <div
            className="inline-flex flex-wrap items-center justify-center gap-1.5 px-3 py-2 rounded-full bg-[#090a0f] text-white border border-white/14 shadow-[0_18px_45px_rgba(0,0,0,0.22)]"
            role="group"
            aria-label="Virtual Screen display mode"
          >
            <div className="flex items-center gap-2 pl-2 pr-3 border-r border-white/14">
              <OpalMark size={20} inverted />
              <span className="text-[12.5px] font-semibold tracking-tight">Opal Island</span>
              <span className="w-2 h-2 rounded-full bg-[#38bdf8]" />
            </div>

            <button
              type="button"
              aria-pressed={viewMode === 'background'}
              onClick={() => setViewMode('background')}
              className={`px-3.5 py-1.5 rounded-full text-[12px] font-medium transition-colors cursor-pointer ${
                viewMode === 'background'
                  ? 'bg-white text-[#090a0f]'
                  : 'text-white/75 hover:text-white hover:bg-white/10'
              }`}
            >
              Virtual Screen (Hidden)
            </button>
            <button
              type="button"
              aria-pressed={viewMode === 'peek'}
              onClick={() => setViewMode('peek')}
              className={`px-3.5 py-1.5 rounded-full text-[12px] font-medium transition-colors cursor-pointer ${
                viewMode === 'peek'
                  ? 'bg-white text-[#090a0f] font-semibold ring-1 ring-[#38bdf8]/50'
                  : 'text-white/75 hover:text-white hover:bg-white/10'
              }`}
            >
              Peek Live
            </button>
            <button
              type="button"
              aria-pressed={viewMode === 'brought'}
              onClick={() => setViewMode('brought')}
              className={`px-3.5 py-1.5 rounded-full text-[12px] font-medium transition-colors cursor-pointer ${
                viewMode === 'brought'
                  ? 'bg-[#38bdf8] text-[#090a0f] font-semibold'
                  : 'text-white/75 hover:text-white hover:bg-white/10'
              }`}
            >
              Bring to My Screen
            </button>
          </div>
        </div>

        {/* Dual Native Windows 11 Displays */}
        <div className="grid grid-cols-1 lg:grid-cols-12 gap-6 items-stretch">
          {/* LEFT: YOUR ACTIVE WINDOWS 11 SCREEN */}
          <div className="lg:col-span-6 rounded-[24px] bg-white border border-black/[0.06] shadow-[0_10px_36px_rgba(0,0,0,0.04)] p-6 md:p-7 flex flex-col justify-between">
            <div>
              <div className="flex flex-wrap items-center justify-between gap-2 mb-4">
                <span className="text-[12px] font-semibold uppercase tracking-[0.06em] text-[#6e6e73]">
                  DISPLAY 1 · YOUR ACTIVE SCREEN
                </span>
                <span className="px-2.5 py-1 rounded-full bg-[#f5f5f7] text-[#1d1d1f] text-[11px] font-medium tabular">
                  {viewMode === 'brought'
                    ? 'Brought Here · Ready for Review'
                    : '0 Cursor Steal · 100% Free'}
                </span>
              </div>

              <button
                type="button"
                onClick={() => setUserClicks((c) => c + 1)}
                aria-label={testPillLabel}
                className="relative block w-full text-left aspect-[16/10] rounded-[16px] bg-[#090a0f] border border-black/10 overflow-hidden cursor-pointer select-none group"
              >
                <img
                  src={
                    viewMode === 'brought'
                      ? '/opal/v4/v4_04_ledger_receipt.jpg'
                      : '/opal/v4/v4_03_gmail_dictation.jpg'
                  }
                  alt={
                    viewMode === 'brought'
                      ? 'Ledger Finance window brought onto your active Windows 11 desktop'
                      : 'Your active Windows 11 desktop stays 100% yours'
                  }
                  className="w-full h-full object-cover opacity-95 group-hover:opacity-100 transition-opacity"
                />

                {/* Live PiP overlay when Peek is active */}
                {viewMode === 'peek' && (
                  <div className="absolute bottom-2.5 right-2.5 sm:bottom-3 sm:right-3 w-[43%] sm:w-[44%] rounded-[12px] bg-[#090a0f]/95 border border-white/20 p-1.5 sm:p-2 shadow-2xl backdrop-blur-md">
                    <div className="flex items-center justify-between text-[8.5px] sm:text-[9px] text-white/85 mb-1 sm:mb-1.5 px-0.5">
                      <span className="flex items-center gap-1 truncate">
                        <span className="w-1.5 h-1.5 rounded-full bg-[#38bdf8] shrink-0" />
                        <span className="truncate">Opal VScreen · 15 FPS</span>
                      </span>
                      <span className="tabular text-white/60 hidden sm:inline">1920×1080</span>
                    </div>
                    <img
                      src="/opal/v4/v4_04_ledger_receipt.jpg"
                      alt="Live Peek Picture-in-Picture preview of Ledger Finance on Virtual Screen"
                      className="w-full aspect-[16/9] object-cover rounded-[7px]"
                    />
                  </div>
                )}

                <span
                  className={`absolute bottom-2.5 left-2.5 sm:bottom-3 sm:left-3 px-3 py-1.5 rounded-full bg-[#090a0f]/86 border border-white/15 text-white text-[10.5px] sm:text-[11px] backdrop-blur-md truncate ${
                    viewMode === 'peek' ? 'max-w-[49%] sm:max-w-[50%]' : 'max-w-[calc(100%-1.5rem)]'
                  }`}
                >
                  {testPillLabel}
                </span>
              </button>
            </div>

            <div className="mt-5 pt-4 border-t border-black/[0.06] flex items-center justify-between text-[13px] text-[#515154]">
              <span>Work, watch videos, or code normally on one monitor</span>
              <span className="font-semibold text-[#1d1d1f] tabular">Ctrl+Alt+V</span>
            </div>
          </div>

          {/* RIGHT: OPAL ISOLATED VIRTUAL SCREEN */}
          <div className="lg:col-span-6 rounded-[24px] bg-[#090a0f] text-white border border-white/[0.08] shadow-[0_18px_48px_rgba(0,0,0,0.20)] p-6 md:p-7 flex flex-col justify-between">
            <div>
              <div className="flex flex-wrap items-center justify-between gap-2 mb-4">
                <span className="text-[12px] font-semibold uppercase tracking-[0.06em] text-white/65">
                  OPAL VIRTUAL SCREEN · BACKGROUND 1920×1080
                </span>
                <span className="px-2.5 py-1 rounded-full bg-[#38bdf8]/15 border border-[#38bdf8]/35 text-[#7dd3fc] text-[11px] font-semibold tabular">
                  10× desktop_batch
                </span>
              </div>

              <div className="relative aspect-[16/10] rounded-[16px] bg-[#050608] border border-white/12 overflow-hidden">
                <img
                  src="/opal/v4/v4_04_ledger_receipt.jpg"
                  alt="Opal Virtual Screen filling Ledger Finance expense reimbursement in background"
                  className={`w-full h-full object-cover transition-all duration-500 ${
                    viewMode === 'background' ? 'opacity-65 scale-[1.01]' : 'opacity-92'
                  }`}
                />
                <div className="absolute inset-x-3 bottom-3 rounded-[14px] bg-[#090a0f]/90 border border-white/14 p-3 backdrop-blur-md space-y-1.5">
                  {VSCREEN_LOGS.map((row) => (
                    <div
                      key={row.t}
                      className="flex items-center justify-between gap-3 text-[11px] leading-snug"
                    >
                      <div className="flex items-center gap-2 min-w-0">
                        <span className="font-mono text-[#7dd3fc] shrink-0">{row.t}</span>
                        <span className="font-semibold text-white shrink-0">{row.action}</span>
                        <span className="text-white/70 truncate">{row.detail}</span>
                      </div>
                    </div>
                  ))}
                </div>
              </div>
            </div>

            <div className="mt-5 pt-4 border-t border-white/10 grid grid-cols-3 gap-3 text-[12px]">
              <div>
                <div className="text-white/60">Isolation</div>
                <div className="font-semibold text-white mt-0.5">Win32 CreateDesktopW</div>
              </div>
              <div>
                <div className="text-white/60">Burst Speed</div>
                <div className="font-semibold text-white mt-0.5 tabular">25 actions / 150 ms</div>
              </div>
              <div>
                <div className="text-white/60">Control</div>
                <div className="font-semibold text-white mt-0.5">Peek · Bring Here</div>
              </div>
            </div>
          </div>
        </div>
      </div>
    </section>
  );
};
