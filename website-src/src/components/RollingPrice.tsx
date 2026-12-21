import React from 'react';

/**
 * Vertical slot-machine rolling digit animation for Opal's Pricing Card 3:
 * Rolls cleanly between "$0" (Google AI Studio Free Tier) and "$3" (~1,000 voice tasks BYOK).
 */
export const RollingPrice: React.FC<{ byokScale: boolean }> = ({ byokScale }) => {
  return (
    <span className="inline-flex items-baseline text-[72px] font-normal leading-none tracking-[-0.04em] tabular text-[#1d1d1f]">
      <span>$</span>
      <span className="relative inline-block overflow-hidden h-[1em] w-[0.62em] align-baseline">
        <span
          style={{
            transform: byokScale ? 'translateY(-50%)' : 'translateY(0%)',
          }}
          className="flex flex-col transition-transform duration-500 ease-[cubic-bezier(0.22,1,0.36,1)]"
        >
          <span className="h-[1em] leading-none">0</span>
          <span className="h-[1em] leading-none">3</span>
        </span>
      </span>
    </span>
  );
};
