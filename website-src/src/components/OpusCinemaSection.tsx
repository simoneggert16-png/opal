import React, { useState } from 'react';
import { OPAL_FILMS, OpalAudience, resolveVideoSrc } from '../data/opalFilms';

interface OpusCinemaSectionProps {
  onOpenAllWorkflows: () => void;
}

const PILLARS: Array<'Featured' | OpalAudience> = [
  'Featured',
  'Learn Software',
  'Auto-Fill & Forms',
  'Hands for Agents',
  'Time-Savers',
  '$0 & Comfort',
];

export const OpusCinemaSection: React.FC<OpusCinemaSectionProps> = ({
  onOpenAllWorkflows,
}) => {
  const [pillar, setPillar] = useState<'Featured' | OpalAudience>('Featured');
  const [selectedId, setSelectedId] = useState<string>('software-coach');
  const [muted, setMuted] = useState(true);

  const filtered =
    pillar === 'Featured'
      ? OPAL_FILMS.slice(0, 8)
      : OPAL_FILMS.filter((f) => f.audience === pillar);

  const film =
    OPAL_FILMS.find((f) => f.id === selectedId) || filtered[0] || OPAL_FILMS[0];
  const videoUrl = resolveVideoSrc(film.file);
  const posterUrl = `/videos/poster_${film.num}.jpg`;

  return (
    <section id="films" className="relative w-full py-28 md:py-36 px-6 md:px-14 bg-[#f5f5f7]">
      <div className="max-w-[1320px] mx-auto grid grid-cols-1 lg:grid-cols-12 gap-12 lg:gap-10 items-center">
        {/* LEFT COLUMN */}
        <div className="lg:col-span-7 flex flex-col items-start">
          <h2 className="text-[clamp(3.3rem,5.9vw,5.4rem)] font-normal leading-[0.98] tracking-[-0.045em] text-[#1d1d1f] mb-8">
            Sixteen real demos.
            <br />
            <span className="inline-flex items-center gap-3">
              <span aria-hidden="true">→</span>
              <span>Every use case</span>
            </span>
          </h2>

          {/* Row 1: Category Pillar Filter */}
          <div className="flex flex-wrap items-center p-1.5 rounded-full bg-white shadow-[0_6px_24px_rgba(0,0,0,0.06)] border border-black/[0.04] mb-3 gap-0.5">
            {PILLARS.map((cat) => {
              const active = pillar === cat;
              return (
                <button
                  key={cat}
                  type="button"
                  onClick={() => {
                    setPillar(cat);
                    const nextList =
                      cat === 'Featured'
                        ? OPAL_FILMS.slice(0, 8)
                        : OPAL_FILMS.filter((f) => f.audience === cat);
                    if (nextList[0]) setSelectedId(nextList[0].id);
                  }}
                  className={`px-3.5 py-1.5 rounded-full text-[12.5px] font-medium transition-all duration-200 cursor-pointer ${
                    active
                      ? 'bg-[#1d1d1f] text-white shadow-sm'
                      : 'text-[#6e6e73] hover:text-[#1d1d1f]'
                  }`}
                >
                  {cat}
                </button>
              );
            })}
          </div>

          {/* Row 2: Episode Selector Pills within Active Category */}
          <div className="flex flex-wrap items-center p-1.5 rounded-2xl bg-white shadow-[0_6px_24px_rgba(0,0,0,0.05)] border border-black/[0.04] mb-4 gap-1">
            {filtered.map((item) => {
              const active = film.id === item.id;
              return (
                <button
                  key={item.id}
                  type="button"
                  onClick={() => setSelectedId(item.id)}
                  className={`px-3 py-1.5 rounded-full text-[12px] font-medium tabular transition-all duration-200 cursor-pointer ${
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

          {/* Row 3: Audio & Time-Saved Metadata */}
          <div className="flex flex-wrap items-center gap-3 mb-9">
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
              {film.timeSaved} · {film.metric}
            </span>
          </div>

          {/* Active Film Editorial Details */}
          <div className="mb-7">
            <div className="text-[12px] font-medium text-[#8e8e93] tabular mb-1">
              OPUS FILM #{film.num} · {film.audience.toUpperCase()}
            </div>
            <h3 className="text-[28px] font-normal tracking-[-0.03em] text-[#1d1d1f]">
              {film.title}
            </h3>
          </div>

          <div className="grid grid-cols-1 sm:grid-cols-2 gap-8 max-w-[610px] mb-9">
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
            className="inline-flex items-center gap-2.5 px-6 py-3.5 rounded-full bg-[#1d1d1f] text-white text-[14px] font-medium hover:bg-black transition-colors cursor-pointer"
          >
            <span>Explore all 16 films & 24 applications</span>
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
              <img
                src={posterUrl}
                alt={film.title}
                className="absolute inset-0 w-full h-full object-cover"
              />
              <video
                key={videoUrl}
                src={videoUrl}
                poster={posterUrl}
                autoPlay
                loop
                muted={muted}
                playsInline
                controls={!muted}
                className="relative z-10 w-full h-full object-cover"
              />
            </div>
          </div>
        </div>
      </div>
    </section>
  );
};
