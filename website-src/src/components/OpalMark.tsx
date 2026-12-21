import React from 'react';

interface OpalMarkProps {
  size?: number;
  inverted?: boolean;
  className?: string;
}

/**
 * Sculptural Capsule-Iris Opal Brand Emblem:
 * Matches the new machined dark-titanium Dynamic Island capsule + Leica optical iris lens
 * (1:1 crisp readability from 16px navbar mark to 260px monumental footer emblem).
 */
export const OpalMark: React.FC<OpalMarkProps> = ({
  size,
  inverted = false,
  className = '',
}) => {
  const sqBg = inverted ? '#ffffff' : '#08080a';
  const railFill = inverted ? '#f2f2f5' : '#18191e';
  const railStroke = inverted ? '#1d1d1f' : '#7b7e8a';
  const wellFill = inverted ? '#111216' : '#0b0c10';
  const ringBright = inverted ? '#ffffff' : '#f5f5f7';
  const ringMid = inverted ? '#8e929f' : '#8b8f9c';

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
      <rect width="120" height="120" rx="28" fill={sqBg} />

      {/* Outer machined titanium Dynamic Island capsule bezel */}
      <rect
        x="12"
        y="33"
        width="96"
        height="54"
        rx="27"
        fill={railFill}
        stroke={railStroke}
        strokeWidth="3.2"
      />

      {/* Inner recessed smoked-glass optical chamber */}
      <rect
        x="18.5"
        y="39.5"
        width="83"
        height="41"
        rx="20.5"
        fill={wellFill}
        stroke={ringMid}
        strokeOpacity="0.42"
        strokeWidth="1.5"
      />

      {/* Left & right subtle acoustic/refraction crescents inside the capsule */}
      <path
        d="M35 46C28.8 49.2 28.8 70.8 35 74"
        stroke={ringMid}
        strokeOpacity="0.55"
        strokeWidth="2"
        strokeLinecap="round"
      />
      <path
        d="M85 46C91.2 49.2 91.2 70.8 85 74"
        stroke={ringMid}
        strokeOpacity="0.55"
        strokeWidth="2"
        strokeLinecap="round"
      />

      {/* Central Leica-grade concentric optical iris aperture */}
      <circle cx="60" cy="60" r="16.2" stroke={ringBright} strokeWidth="3" />
      <circle cx="60" cy="60" r="10.2" stroke={ringMid} strokeWidth="1.8" />
      <circle cx="60" cy="60" r="4.8" fill={ringBright} />
      <circle cx="54.8" cy="54.6" r="2.1" fill="#ffffff" />
    </svg>
  );
};
