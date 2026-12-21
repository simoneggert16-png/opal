import React, { useState } from 'react';
import { OpalMark } from './OpalMark';

type WorkspaceView = 'background' | 'peek' | 'brought';

const VSCREEN_LOGS = [
  { t: '00.12s', action: 'desktop_batch(5 steps)', detail: 'Filled 28 tax fields on Virtual Screen · 0 cursor steal' },
  { t: '00.38s', action: 'Win32 CreateDesktopW', detail: 'Isolated OpalVirtualScreen (1920×1080) active' },
  { t: '00.64s', action: 'Playwright Persistent', detail: 'Verified live deploy & sitemap.xml in background' },
  { t: '00.91s', action: 'Safety Gate Armed', detail: 'Paused before final Submit · Ready for Peek or Bring Here' },
];

/**
 * Replaces the out-of-place phone/tablet mockup with a 100% native Windows 11
 * Dual-Workspace & Isolated Virtual Screen showcase — showing how you keep your
 * own screen & mouse 100% free while Opal works in parallel on its own 1920x1080 Virtual Screen.
 */
export const EveryDeviceSection: React.FC = () => {
  const [viewMode, setViewMode] = useState<WorkspaceView>('peek');
  const [userClicks, setUserClicks] = useState(0);

  return (
    <section
      id="virtual-screen"
      className="relative w-full py-24 md:py-32 px-6 md:px-14 bg-[#f5f5f7] border-t border-black/[0.05]"
    >
      <div className="max-w-[1320px] mx-auto">
        {/* Editorial Header */}
        <div className="grid grid-cols-1 lg:grid-cols-12 gap-8 items-end mb-14">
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
              Running on a single laptop screen or turned off your ultrawide? Toggle{' '}
              <strong className="font-semibold text-[#1d1d1f]">Virtual Screen</strong> inside the Opal
              Dynamic Island. Your clicks never interrupt Opal’s background tasks — and you can{' '}
              <strong className="font-semibold text-[#1d1d1f]">Peek Live</strong> or click{' '}
              <strong className="font-semibold text-[#1d1d1f]">Bring Here</strong> anytime.
            </p>
          </div>
        </div>

        {/* Interactive Dynamic Island Workspace Switcher */}
        <div className="flex justify-center mb-10">
          <div className="inline-flex flex-wrap items-center gap-2 px-3 py-2 rounded-full bg-[#0b0c10] text-white border border-white/15 shadow-[0_18px_45px_rgba(0,0,0,0.2)]">
            <div className="flex items-center gap-2 pl-2 pr-3 border-r border-white/15">
              <OpalMark size={20} inverted />
              <span className="text-[12.5px] font-semibold tracking-tight">Opal Island</span>
              <span className="w-2 h-2 rounded-full bg-[#30d158]" />
            </div>

            <button
              type="button"
              onClick={() => setViewMode('background')}
              className={`px-3.5 py-1.5 rounded-full text-[12px] font-medium transition-colors cursor-pointer ${
                viewMode === 'background'
                  ? 'bg-white text-[#0b0c10]'
                  : 'text-white/75 hover:text-white hover:bg-white/10'
              }`}
            >
              Virtual Screen (Hidden)
            </button>
            <button
              type="button"
              onClick={() => setViewMode('peek')}
              className={`px-3.5 py-1.5 rounded-full text-[12px] font-medium transition-colors cursor-pointer ${
                viewMode === 'peek'
                  ? 'bg-[#30d158] text-[#050608] font-semibold'
                  : 'text-white/75 hover:text-white hover:bg-white/10'
              }`}
            >
              Peek Live
            </button>
            <button
              type="button"
              onClick={() => setViewMode('brought')}
              className={`px-3.5 py-1.5 rounded-full text-[12px] font-medium transition-colors cursor-pointer ${
                viewMode === 'brought'
                  ? 'bg-[#0a84ff] text-white font-semibold'
                  : 'text-white/75 hover:text-white hover:bg-white/10'
              }`}
            >
              Bring to My Screen
            </button>
          </div>
        </div>

        {/* Dual Native Windows 11 Displays (Zero Phones, Zero Tablets) */}
        <div className="grid grid-cols-1 lg:grid-cols-12 gap-6 items-stretch">
          {/* LEFT: YOUR ACTIVE WINDOWS 11 SCREEN */}
          <div className="lg:col-span-6 rounded-[26px] bg-white border border-black/[0.06] shadow-[0_10px_36px_rgba(0,0,0,0.04)] p-6 md:p-7 flex flex-col justify-between">
            <div>
              <div className="flex items-center justify-between gap-3 mb-4">
                <span className="text-[12px] font-semibold uppercase tracking-[0.06em] text-[#6e6e73]">
                  DISPLAY 1 · YOUR ACTIVE SCREEN
                </span>
                <span className="px-2.5 py-1 rounded-full bg-[#f5f5f7] text-[#1d1d1f] text-[11px] font-medium tabular">
                  0 Cursor Steal · 100% Free
                </span>
              </div>

              <div
                onClick={() => setUserClicks((c) => c + 1)}
                className="relative aspect-[16/10] rounded-[18px] bg-[#0e1015] border border-black/10 overflow-hidden cursor-pointer select-none group"
              >
                <img
                  src={
                    viewMode === 'brought'
                      ? '/opal/unique/wf_13_form_autofill.jpg'
                      : '/opal/unique/wf_21_dual_dpi_monitors.jpg'
                  }
                  alt="Your active Windows 11 desktop stays 100% yours"
                  className="w-full h-full object-cover opacity-90 group-hover:opacity-100 transition-opacity"
                />

                {/* Top mini Opal Dynamic Island inside your monitor */}
                <div className="absolute top-3 left-1/2 -translate-x-1/2 px-3 py-1 rounded-full bg-black/88 border border-white/15 text-white text-[10.5px] font-medium flex items-center gap-2 backdrop-blur-md">
                  <span className="w-1.5 h-1.5 rounded-full bg-[#30d158]" />
                  <span>
                    {viewMode === 'brought'
                      ? 'Brought to your screen · Ready for your click'
                      : 'Virtual Screen active · 3/4 steps'}
                  </span>
                </div>

                {/* Live PiP overlay when Peek is active */}
                {viewMode === 'peek' && (
                  <div className="absolute bottom-3 right-3 w-[44%] rounded-[12px] bg-[#090a0e]/95 border border-white/20 p-2 shadow-2xl backdrop-blur-md">
                    <div className="flex items-center justify-between text-[9px] text-white/80 mb-1.5 px-0.5">
                      <span className="flex items-center gap-1">
                        <span className="w-1.5 h-1.5 rounded-full bg-[#30d158]" />
                        Opal VScreen · 15 FPS
                      </span>
                      <span className="tabular text-white/55">1920×1080</span>
                    </div>
                    <img
                      src="/opal/unique/wf_14_agent_arms.jpg"
                      alt="Live Peek Picture-in-Picture preview"
                      className="w-full aspect-[16/9] object-cover rounded-[7px]"
                    />
                  </div>
                )}

                <div className="absolute bottom-3 left-3 px-3 py-1.5 rounded-full bg-black/75 text-white/90 text-[11px] backdrop-blur-md">
                  {userClicks === 0
                    ? 'Click here to test — never disturbs Virtual Screen'
                    : `Your screen clicked ${userClicks}× · Opal unaffected`}
                </div>
              </div>
            </div>

            <div className="mt-5 pt-4 border-t border-black/[0.06] flex items-center justify-between text-[13px] text-[#515154]">
              <span>Work, watch streams, or code normally on one monitor</span>
              <span className="font-semibold text-[#1d1d1f] tabular">Esc×2 stop</span>
            </div>
          </div>

          {/* RIGHT: OPAL ISOLATED VIRTUAL SCREEN */}
          <div className="lg:col-span-6 rounded-[26px] bg-[#0b0c10] text-white border border-white/[0.08] shadow-[0_18px_48px_rgba(0,0,0,0.18)] p-6 md:p-7 flex flex-col justify-between">
            <div>
              <div className="flex items-center justify-between gap-3 mb-4">
                <span className="text-[12px] font-semibold uppercase tracking-[0.06em] text-white/60">
                  OPAL VIRTUAL SCREEN · BACKGROUND 1920×1080
                </span>
                <span className="px-2.5 py-1 rounded-full bg-[#30d158]/20 text-[#30d158] text-[11px] font-semibold tabular">
                  10× desktop_batch
                </span>
              </div>

              <div className="relative aspect-[16/10] rounded-[18px] bg-[#050608] border border-white/10 overflow-hidden">
                <img
                  src="/opal/unique/wf_17_morning_routine.jpg"
                  alt="Opal Virtual Screen executing background tasks"
                  className={`w-full h-full object-cover transition-all duration-500 ${
                    viewMode === 'background' ? 'opacity-65 scale-[1.01]' : 'opacity-95'
                  }`}
                />
                <div className="absolute inset-x-3 bottom-3 rounded-[14px] bg-black/82 border border-white/12 p-3 backdrop-blur-md space-y-1.5">
                  {VSCREEN_LOGS.map((row) => (
                    <div
                      key={row.t}
                      className="flex items-center justify-between gap-3 text-[11px] leading-snug"
                    >
                      <div className="flex items-center gap-2 min-w-0">
                        <span className="font-mono text-[#30d158] shrink-0">{row.t}</span>
                        <span className="font-semibold text-white shrink-0">{row.action}</span>
                        <span className="text-white/65 truncate">{row.detail}</span>
                      </div>
                    </div>
                  ))}
                </div>
              </div>
            </div>

            <div className="mt-5 pt-4 border-t border-white/10 grid grid-cols-3 gap-3 text-[12px]">
              <div>
                <div className="text-white/50">Isolation</div>
                <div className="font-semibold text-white mt-0.5">Win32 CreateDesktopW</div>
              </div>
              <div>
                <div className="text-white/50">Burst Speed</div>
                <div className="font-semibold text-white mt-0.5 tabular">25 actions / 150 ms</div>
              </div>
              <div>
                <div className="text-white/50">Control</div>
                <div className="font-semibold text-white mt-0.5">Peek · Bring Here</div>
              </div>
            </div>
          </div>
        </div>
      </div>
    </section>
  );
};
