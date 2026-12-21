import React, { useState } from 'react';
import { OPAL_FILMS } from '../data/opalFilms';

interface OpusCinemaSectionProps {
  onOpenAllWorkflows: () => void;
}

/**
 * Adapted directly from Premotio's "Make it once. → Send it out" section:
 * Left: Monumental Inter Tight 400 headline + segmented white pill bars selecting any of the
 * 10 real 60-FPS Opus films + audio toggle + crisp 2-column non-obvious breakdown.
 * Right: Dashed technical guide frame housing the pure-#000 9:16 Opus vertical video stage.
 */
export const OpusCinemaSection: React.FC<OpusCinemaSectionProps> = ({
  onOpenAllWorkflows,
}) => {
  const [selectedIdx, setSelectedIdx] = useState(0);
  const [muted, setMuted] = useState(true);

  const film = OPAL_FILMS[selectedIdx];

  return (
    <section id="films" className="relative w-full py-28 md:py-36 px-6 md:px-14 bg-[#f5f5f7]">
      <div className="max-w-[1320px] mx-auto grid grid-cols-1 lg:grid-cols-12 gap-12 lg:gap-10 items-center">
        {/* LEFT COLUMN */}
        <div className="lg:col-span-7 flex flex-col items-start">
          <h2 className="text-[clamp(3.3rem,5.9vw,5.4rem)] font-normal leading-[0.98] tracking-[-0.045em] text-[#1d1d1f] mb-9">
            Ten real demos.
            <br />
            <span className="inline-flex items-center gap-3">
              <span aria-hidden="true">→</span>
              <span>Zero mockups</span>
            </span>
          </h2>

          {/* Row 1: Episodes 01–05 Pill Bar */}
          <div className="flex flex-wrap items-center p-1.5 rounded-full bg-white shadow-[0_6px_24px_rgba(0,0,0,0.06)] border border-black/[0.04] mb-3 gap-0.5">
            {OPAL_FILMS.slice(0, 5).map((item, idx) => {
              const active = selectedIdx === idx;
              return (
                <button
                  key={item.id}
                  type="button"
                  onClick={() => setSelectedIdx(idx)}
                  className={`px-3.5 py-1.5 rounded-full text-[12.5px] font-medium tabular transition-all duration-200 cursor-pointer ${
                    active
                      ? 'bg-[#1d1d1f] text-white shadow-sm'
                      : 'text-[#6e6e73] hover:text-[#1d1d1f]'
                  }`}
                >
                  {item.shortLabel}
                </button>
              );
            })}
          </div>

          {/* Row 2: Episodes 06–10 Pill Bar */}
          <div className="flex flex-wrap items-center p-1.5 rounded-full bg-white shadow-[0_6px_24px_rgba(0,0,0,0.06)] border border-black/[0.04] mb-4 gap-0.5">
            {OPAL_FILMS.slice(5, 10).map((item, offset) => {
              const idx = offset + 5;
              const active = selectedIdx === idx;
              return (
                <button
                  key={item.id}
                  type="button"
                  onClick={() => setSelectedIdx(idx)}
                  className={`px-3.5 py-1.5 rounded-full text-[12.5px] font-medium tabular transition-all duration-200 cursor-pointer ${
                    active
                      ? 'bg-[#1d1d1f] text-white shadow-sm'
                      : 'text-[#6e6e73] hover:text-[#1d1d1f]'
                  }`}
                >
                  {item.shortLabel}
                </button>
              );
            })}
          </div>

          {/* Row 3: Audio & Spec Metadata Pill */}
          <div className="flex flex-wrap items-center gap-3 mb-10">
            <div className="inline-flex items-center p-1.5 rounded-full bg-white shadow-[0_6px_24px_rgba(0,0,0,0.06)] border border-black/[0.04]">
              <button
                type="button"
                onClick={() => setMuted(true)}
                className={`px-3.5 py-1.5 rounded-full text-[12.5px] font-medium transition-all cursor-pointer ${
                  muted ? 'bg-[#1d1d1f] text-white' : 'text-[#8e8e93] hover:text-[#1d1d1f]'
                }`}
              >
                Muted loop
              </button>
              <button
                type="button"
                onClick={() => setMuted(false)}
                className={`px-3.5 py-1.5 rounded-full text-[12.5px] font-medium transition-all cursor-pointer ${
                  !muted ? 'bg-[#1d1d1f] text-white' : 'text-[#8e8e93] hover:text-[#1d1d1f]'
                }`}
              >
                Voice + Score
              </button>
            </div>

            <span className="px-3.5 py-2 rounded-full bg-white border border-black/[0.05] text-[12.5px] font-medium tabular text-[#1d1d1f]">
              {film.audience} · {film.metric}
            </span>

            <span className="text-[12.5px] text-[#8e8e93] tabular">1080×1920 · 60 FPS</span>
          </div>

          {/* Active Film Editorial Details */}
          <div className="mb-8">
            <div className="text-[12px] font-medium text-[#8e8e93] tabular mb-1">
              FILM {film.num} / 10
            </div>
            <h3 className="text-[28px] font-normal tracking-[-0.03em] text-[#1d1d1f]">
              {film.title}
            </h3>
          </div>

          <div className="grid grid-cols-1 sm:grid-cols-2 gap-8 max-w-[600px] mb-9">
            <p className="text-[13.5px] font-medium leading-[1.45] text-[#1d1d1f]">
              {film.summary}
            </p>
            <p className="text-[13.5px] font-medium leading-[1.45] text-[#6e6e73]">
              {film.whyNonObvious}
            </p>
          </div>

          <button
            type="button"
            onClick={onOpenAllWorkflows}
            className="inline-flex items-center gap-2.5 px-6 py-3.5 rounded-full bg-white text-[#1d1d1f] text-[14px] font-medium border border-[#e5e5ea] hover:border-[#1d1d1f] transition-colors cursor-pointer"
          >
            <span>Open full 10-film gallery</span>
            <span aria-hidden="true">→</span>
          </button>
        </div>

        {/* RIGHT COLUMN: Dashed Technical Guide Frame + Pure-#000 9:16 Opus Film Stage */}
        <div className="lg:col-span-5 flex items-center justify-center">
          <div className="relative w-full max-w-[460px] h-[610px] flex items-center justify-center">
            <div
              className="pointer-events-none absolute w-[430px] max-w-full h-[380px] rounded-[24px] border border-dashed border-[#d2d2d7]"
              aria-hidden="true"
            />
            <div className="relative w-[328px] h-[583px] rounded-[32px] overflow-hidden bg-black shadow-[0_28px_75px_rgba(0,0,0,0.22)] ring-1 ring-black/10">
              <video
                key={film.file}
                src={film.file}
                poster={`/videos/poster_${film.num}.jpg`}
                autoPlay
                loop
                muted={muted}
                playsInline
                controls={!muted}
                className="w-full h-full object-cover bg-black"
              />
            </div>
          </div>
        </div>
      </div>
    </section>
  );
};
