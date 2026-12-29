import React from 'react';

interface OpalMarkProps {
  size?: number;
  inverted?: boolean;
  className?: string;
}

/**
 * Minimal Liquid Glass Dynamic Island Pill Emblem:
 * Matches Opal v1.7.0's smoked-obsidian squircle tile + frosted glass pill icon.
 */
export const OpalMark: React.FC<OpalMarkProps> = ({
  size,
  inverted = false,
  className = '',
}) => {
  const tileBg = inverted ? '#f5f5f7' : '#111216';
  const tileStroke = inverted ? 'rgba(0,0,0,0.12)' : 'rgba(255,255,255,0.22)';
  const pillFill = inverted ? '#1d1d1f' : 'url(#opalPillGrad)';
  const pillStroke = inverted ? 'rgba(0,0,0,0.35)' : 'rgba(255,255,255,0.78)';

  return (
    <svg
      width={size}
      height={size}
      viewBox="0 0 120 120"
      fill="none"
      xmlns="http://www.w3.org/2000/svg"
      className={`shrink-0 ${className}`}
      aria-hidden="true"
    >
      <defs>
        <linearGradient id="opalPillGrad" x1="24" y1="44" x2="96" y2="76" gradientUnits="userSpaceOnUse">
          <stop offset="0%" stopColor="#eef2f7" stopOpacity="0.95" />
          <stop offset="55%" stopColor="#b9c2cf" stopOpacity="0.88" />
          <stop offset="100%" stopColor="#86909f" stopOpacity="0.92" />
        </linearGradient>
      </defs>
      <rect x="2" y="2" width="116" height="116" rx="28" fill={tileBg} stroke={tileStroke} strokeWidth="3" />
      <rect x="23" y="45" width="74" height="30" rx="15" fill={pillFill} stroke={pillStroke} strokeWidth="2.5" />
    </svg>
  );
};
