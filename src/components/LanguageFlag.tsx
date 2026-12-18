import type { LanguageCode } from "../settings";

interface LanguageFlagProps {
  code: LanguageCode;
  className?: string;
}

/**
 * Crisp inline SVG country flags representing each supported UI language.
 * Rendered as native SVG instead of Unicode flag emojis (Windows does not render flag emojis).
 */
export function LanguageFlag({
  code,
  className = "w-5 h-3.5",
}: LanguageFlagProps) {
  const base = `${className} inline-block shrink-0 rounded-[3px] overflow-hidden ring-1 ring-black/10`;

  switch (code) {
    case "en":
      // United States flag
      return (
        <svg viewBox="0 0 24 16" className={base} aria-hidden="true">
          <rect width="24" height="16" fill="#FFFFFF" />
          <rect y="0" width="24" height="1.23" fill="#B22234" />
          <rect y="2.46" width="24" height="1.23" fill="#B22234" />
          <rect y="4.92" width="24" height="1.23" fill="#B22234" />
          <rect y="7.38" width="24" height="1.23" fill="#B22234" />
          <rect y="9.85" width="24" height="1.23" fill="#B22234" />
          <rect y="12.31" width="24" height="1.23" fill="#B22234" />
          <rect y="14.77" width="24" height="1.23" fill="#B22234" />
          <rect width="10.2" height="8.62" fill="#3C3B6E" />
          <g fill="#FFFFFF">
            <circle cx="2" cy="1.7" r="0.55" />
            <circle cx="4.1" cy="1.7" r="0.55" />
            <circle cx="6.2" cy="1.7" r="0.55" />
            <circle cx="8.3" cy="1.7" r="0.55" />
            <circle cx="3.05" cy="3.1" r="0.55" />
            <circle cx="5.15" cy="3.1" r="0.55" />
            <circle cx="7.25" cy="3.1" r="0.55" />
            <circle cx="2" cy="4.5" r="0.55" />
            <circle cx="4.1" cy="4.5" r="0.55" />
            <circle cx="6.2" cy="4.5" r="0.55" />
            <circle cx="8.3" cy="4.5" r="0.55" />
            <circle cx="3.05" cy="5.9" r="0.55" />
            <circle cx="5.15" cy="5.9" r="0.55" />
            <circle cx="7.25" cy="5.9" r="0.55" />
            <circle cx="2" cy="7.3" r="0.55" />
            <circle cx="4.1" cy="7.3" r="0.55" />
            <circle cx="6.2" cy="7.3" r="0.55" />
            <circle cx="8.3" cy="7.3" r="0.55" />
          </g>
        </svg>
      );

    case "id":
      // Indonesia flag (Merah-Putih)
      return (
        <svg viewBox="0 0 24 16" className={base} aria-hidden="true">
          <rect width="24" height="8" fill="#CE1126" />
          <rect y="8" width="24" height="8" fill="#FFFFFF" />
        </svg>
      );

    case "ko":
      // South Korea flag (Taegeukgi)
      return (
        <svg viewBox="0 0 24 16" className={base} aria-hidden="true">
          <rect width="24" height="16" fill="#FFFFFF" />
          {/* Taegeuk emblem */}
          <g transform="translate(12,8) rotate(-33.7)">
            <path d="M -3.4 0 A 3.4 3.4 0 0 1 3.4 0 Z" fill="#CD2E3A" />
            <path d="M -3.4 0 A 3.4 3.4 0 0 0 3.4 0 Z" fill="#0047A0" />
            <circle cx="-1.7" cy="0" r="1.7" fill="#CD2E3A" />
            <circle cx="1.7" cy="0" r="1.7" fill="#0047A0" />
          </g>
          {/* Four trigrams */}
          <g stroke="#111111" strokeWidth="0.7" strokeLinecap="butt">
            {/* Top-left (Geon: 3 solid) */}
            <g transform="translate(5.2,3.7) rotate(-33.7)">
              <line x1="-1.8" y1="-1" x2="1.8" y2="-1" />
              <line x1="-1.8" y1="0" x2="1.8" y2="0" />
              <line x1="-1.8" y1="1" x2="1.8" y2="1" />
            </g>
            {/* Top-right (Gam: broken-solid-broken) */}
            <g transform="translate(18.8,3.7) rotate(33.7)">
              <line x1="-1.8" y1="-1" x2="-0.3" y2="-1" />
              <line x1="0.3" y1="-1" x2="1.8" y2="-1" />
              <line x1="-1.8" y1="0" x2="1.8" y2="0" />
              <line x1="-1.8" y1="1" x2="-0.3" y2="1" />
              <line x1="0.3" y1="1" x2="1.8" y2="1" />
            </g>
            {/* Bottom-left (Ri: solid-broken-solid) */}
            <g transform="translate(5.2,12.3) rotate(33.7)">
              <line x1="-1.8" y1="-1" x2="1.8" y2="-1" />
              <line x1="-1.8" y1="0" x2="-0.3" y2="0" />
              <line x1="0.3" y1="0" x2="1.8" y2="0" />
              <line x1="-1.8" y1="1" x2="1.8" y2="1" />
            </g>
            {/* Bottom-right (Gon: 3 broken) */}
            <g transform="translate(18.8,12.3) rotate(-33.7)">
              <line x1="-1.8" y1="-1" x2="-0.3" y2="-1" />
              <line x1="0.3" y1="-1" x2="1.8" y2="-1" />
              <line x1="-1.8" y1="0" x2="-0.3" y2="0" />
              <line x1="0.3" y1="0" x2="1.8" y2="0" />
              <line x1="-1.8" y1="1" x2="-0.3" y2="1" />
              <line x1="0.3" y1="1" x2="1.8" y2="1" />
            </g>
          </g>
        </svg>
      );

    case "zh":
      // China flag
      return (
        <svg viewBox="0 0 24 16" className={base} aria-hidden="true">
          <rect width="24" height="16" fill="#DE2910" />
          {/* Main star */}
          <polygon
            points="4.2,2.1 4.8,3.9 6.7,3.9 5.2,5.0 5.8,6.8 4.2,5.7 2.6,6.8 3.2,5.0 1.7,3.9 3.6,3.9"
            fill="#FFDE00"
          />
          {/* Four smaller stars */}
          <g fill="#FFDE00">
            <circle cx="8.3" cy="2.1" r="0.72" />
            <circle cx="9.6" cy="3.6" r="0.72" />
            <circle cx="9.6" cy="5.6" r="0.72" />
            <circle cx="8.3" cy="7.1" r="0.72" />
          </g>
        </svg>
      );

    case "es":
      // Spain flag
      return (
        <svg viewBox="0 0 24 16" className={base} aria-hidden="true">
          <rect width="24" height="16" fill="#AA151B" />
          <rect y="4" width="24" height="8" fill="#F1BF00" />
          {/* Simplified coat of arms emblem */}
          <rect x="5.4" y="6.2" width="2.8" height="3.6" rx="0.6" fill="#AA151B" />
          <rect x="6.0" y="6.8" width="1.6" height="2.4" rx="0.3" fill="#F1BF00" />
          <rect x="5.8" y="5.5" width="2.0" height="0.7" rx="0.2" fill="#B91C1C" />
        </svg>
      );

    case "ru":
      // Russia flag (White-Blue-Red)
      return (
        <svg viewBox="0 0 24 16" className={base} aria-hidden="true">
          <rect y="0" width="24" height="5.34" fill="#FFFFFF" />
          <rect y="5.33" width="24" height="5.34" fill="#0039A6" />
          <rect y="10.66" width="24" height="5.34" fill="#D52B1E" />
        </svg>
      );
  }
}
