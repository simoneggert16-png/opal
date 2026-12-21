import React from 'react';

interface OpalMarkProps {
  size?: number;
  inverted?: boolean;
  className?: string;
}

/**
 * Architectural Opal squircle emblem (rx=28 in 120x120 viewBox, matching Premotio's exact
 * 24px navbar mark, 64px preloader mark, and 286px monumental footer squircle):
 * Concentric Dynamic Island capsule + precision optical refraction ring.
 */
export const OpalMark: React.FC<OpalMarkProps> = ({
  size,
  inverted = false,
  className = '',
}) => {
  const bg = inverted ? '#ffffff' : '#0b0b0d';
  const fg = inverted ? '#09090b' : '#ffffff';
  const mid = inverted ? '#6e6e75' : '#9c9ca4';
  const faint = inverted ? '#c4c4cc' : '#45454c';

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
      <rect width="120" height="120" rx="28" fill={bg} />

      {/* Outer precision orbital ring */}
      <circle cx="60" cy="63" r="34" stroke={faint} strokeWidth="3.5" />
      <path
        d="M32 49C37.5 36.8 48 29 60 29C72 29 82.5 36.8 88 49"
        stroke={mid}
        strokeWidth="4.5"
        strokeLinecap="round"
      />

      {/* Top Dynamic Island capsule silhouette */}
      <rect x="25" y="22" width="70" height="22" rx="11" fill={fg} />
      <circle cx="36" cy="33" r="4.2" fill={bg} />
      <rect x="74" y="30.5" width="11" height="5" rx="2.5" fill={bg} />

      {/* Optical Liquid Glass focal ring below the Island */}
      <circle cx="60" cy="70" r="18.5" stroke={fg} strokeWidth="7" />
      <circle cx="60" cy="70" r="5.5" fill={mid} />
    </svg>
  );
};
