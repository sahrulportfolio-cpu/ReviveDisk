import type { MediaType } from "../types";

interface DriveIllustrationProps {
  mediaType: MediaType;
  isSystemDrive?: boolean;
  className?: string;
}

/** Layered modern hardware illustration harmonized with the official ReviveDisk icon palette. */
export function DriveIllustration({
  mediaType,
  isSystemDrive = false,
  className = "w-12 h-12 shrink-0",
}: DriveIllustrationProps) {
  if (mediaType === "removable") {
    return (
      <svg viewBox="0 0 56 56" fill="none" className={className}>
        <defs>
          <linearGradient id="sdBody" x1="12" y1="8" x2="44" y2="50" gradientUnits="userSpaceOnUse">
            <stop offset="0%" stopColor="#6EC6FF" />
            <stop offset="100%" stopColor="#0077DC" />
          </linearGradient>
        </defs>
        <path
          d="M17 8H36L44 16V44C44 46.8 41.8 49 39 49H17C14.2 49 12 46.8 12 44V13C12 10.2 14.2 8 17 8Z"
          fill="url(#sdBody)"
        />
        <rect x="17" y="13" width="3.5" height="8" rx="1" fill="#FFE0A3" />
        <rect x="23" y="13" width="3.5" height="8" rx="1" fill="#FFE0A3" />
        <rect x="29" y="13" width="3.5" height="8" rx="1" fill="#FFE0A3" />
        <rect x="17" y="27" width="22" height="16" rx="3" fill="#FFFFFF" fillOpacity="0.92" />
        <rect x="21" y="32" width="14" height="2.6" rx="1.3" fill="#0086E6" />
        <rect x="21" y="37" width="9" height="2.6" rx="1.3" fill="#0EA882" />
      </svg>
    );
  }

  if (mediaType === "disk_image") {
    return (
      <svg viewBox="0 0 56 56" fill="none" className={className}>
        <defs>
          <linearGradient id="imgGrad" x1="8" y1="8" x2="48" y2="48" gradientUnits="userSpaceOnUse">
            <stop offset="0%" stopColor="#E6F4FF" />
            <stop offset="100%" stopColor="#B8DDFB" />
          </linearGradient>
        </defs>
        <rect x="8" y="8" width="40" height="40" rx="10" fill="url(#imgGrad)" stroke="#7BB9EE" strokeWidth="1.5" />
        <circle cx="28" cy="28" r="13" fill="#FFFFFF" stroke="#0086E6" strokeWidth="2" />
        <circle cx="28" cy="28" r="5" fill="#0EA882" />
        <circle cx="28" cy="28" r="2" fill="#FFFFFF" />
        <path d="M35 19L39 15" stroke="#F5820D" strokeWidth="2.4" strokeLinecap="round" />
      </svg>
    );
  }

  const isSsd = mediaType === "ssd";

  return (
    <svg viewBox="0 0 56 56" fill="none" className={className}>
      <defs>
        <linearGradient id="hddShell" x1="8" y1="10" x2="46" y2="46" gradientUnits="userSpaceOnUse">
          <stop offset="0%" stopColor="#EAF4FF" />
          <stop offset="100%" stopColor="#CBE1F7" />
        </linearGradient>
        <linearGradient id="hddFront" x1="8" y1="38" x2="48" y2="48" gradientUnits="userSpaceOnUse">
          <stop offset="0%" stopColor="#3B5570" />
          <stop offset="100%" stopColor="#1D334A" />
        </linearGradient>
        <linearGradient id="platterGrad" x1="18" y1="14" x2="38" y2="34" gradientUnits="userSpaceOnUse">
          <stop offset="0%" stopColor="#45B8FF" />
          <stop offset="100%" stopColor="#0077DC" />
        </linearGradient>
      </defs>

      {/* Top chassis */}
      <path
        d="M12 14C12 11.8 13.8 10 16 10H40C42.2 10 44 11.8 44 14L48 39H8L12 14Z"
        fill="url(#hddShell)"
        stroke="#B5CFE8"
        strokeWidth="1.2"
      />

      {/* Platter (HDD) or flash chip motif (SSD) */}
      {isSsd ? (
        <>
          <rect x="20" y="16" width="16" height="16" rx="3.5" fill="url(#platterGrad)" />
          <rect x="24" y="20" width="8" height="8" rx="1.5" fill="#FFFFFF" fillOpacity="0.9" />
          <circle cx="28" cy="24" r="2" fill="#0EA882" />
        </>
      ) : (
        <>
          <circle cx="28" cy="24" r="10.5" fill="url(#platterGrad)" />
          <circle cx="28" cy="24" r="4" fill="#FFFFFF" />
          <circle cx="28" cy="24" r="1.7" fill="#0077DC" />
          <path d="M19 33L25.5 26" stroke="#FFFFFF" strokeWidth="2.2" strokeLinecap="round" />
        </>
      )}

      {/* Dark metallic front bezel */}
      <rect x="8" y="38" width="40" height="9" rx="3" fill="url(#hddFront)" />
      {/* Status LED */}
      <circle cx="15" cy="42.5" r="1.8" fill="#0EA882" />
      <rect x="33" y="41.4" width="10" height="2.2" rx="1.1" fill="#6F8AA6" />

      {/* Windows OS emblem badge for system drive (C:) */}
      {isSystemDrive && (
        <g transform="translate(3 4)">
          <rect x="0" y="0" width="18" height="18" rx="4.5" fill="#FFFFFF" stroke="#D5E4F3" strokeWidth="1" />
          <rect x="3.5" y="3.5" width="4.8" height="4.8" rx="0.8" fill="#0086E6" />
          <rect x="9.7" y="3.5" width="4.8" height="4.8" rx="0.8" fill="#00A8F3" />
          <rect x="3.5" y="9.7" width="4.8" height="4.8" rx="0.8" fill="#0070D2" />
          <rect x="9.7" y="9.7" width="4.8" height="4.8" rx="0.8" fill="#0EA882" />
        </g>
      )}
    </svg>
  );
}

export function RecycleBinIllustration({ className = "w-11 h-11 shrink-0" }: { className?: string }) {
  return (
    <svg viewBox="0 0 56 56" fill="none" className={className}>
      <defs>
        <linearGradient id="binBody" x1="14" y1="14" x2="42" y2="48" gradientUnits="userSpaceOnUse">
          <stop offset="0%" stopColor="#DFF1FF" />
          <stop offset="100%" stopColor="#9ED0FA" />
        </linearGradient>
      </defs>
      <rect x="13" y="11" width="30" height="5" rx="2.5" fill="#68B5F5" />
      <path d="M16 17H40L37.5 45C37.2 47.2 35.4 49 33.1 49H22.9C20.6 49 18.8 47.2 18.5 45L16 17Z" fill="url(#binBody)" stroke="#7CB9EE" strokeWidth="1.2" />
      {/* Circular recovery arrow echo */}
      <circle cx="28" cy="33" r="7.5" stroke="#0086E6" strokeWidth="2.4" strokeDasharray="34 12" strokeLinecap="round" />
      <path d="M33.5 27.5L36.5 29.8L32.8 31.8" stroke="#0EA882" strokeWidth="2.2" strokeLinecap="round" strokeLinejoin="round" />
    </svg>
  );
}

export function DesktopIllustration({ className = "w-11 h-11 shrink-0" }: { className?: string }) {
  return (
    <svg viewBox="0 0 56 56" fill="none" className={className}>
      <defs>
        <linearGradient id="screenGrad" x1="8" y1="11" x2="48" y2="39" gradientUnits="userSpaceOnUse">
          <stop offset="0%" stopColor="#4BC0FF" />
          <stop offset="100%" stopColor="#0077DC" />
        </linearGradient>
      </defs>
      <rect x="7" y="10" width="42" height="29" rx="5" fill="url(#screenGrad)" />
      <rect x="11" y="14" width="13" height="8" rx="2" fill="#FFFFFF" fillOpacity="0.9" />
      <rect x="11" y="25" width="7" height="7" rx="1.5" fill="#FFFFFF" fillOpacity="0.7" />
      <rect x="20" y="25" width="7" height="7" rx="1.5" fill="#A8F0DB" fillOpacity="0.9" />
      <rect x="24" y="39" width="8" height="6" fill="#9BB7D4" />
      <rect x="17" y="44" width="22" height="3.5" rx="1.75" fill="#4B6682" />
    </svg>
  );
}

export function DocumentsIllustration({ className = "w-11 h-11 shrink-0" }: { className?: string }) {
  return (
    <svg viewBox="0 0 56 56" fill="none" className={className}>
      <rect x="16" y="8" width="28" height="36" rx="4.5" fill="#CFE8FC" />
      <rect x="11" y="12" width="29" height="36" rx="4.5" fill="#FFFFFF" stroke="#8AC2F0" strokeWidth="1.5" />
      <rect x="16" y="20" width="14" height="3" rx="1.5" fill="#0086E6" />
      <rect x="16" y="27" width="19" height="2.6" rx="1.3" fill="#B5D0E8" />
      <rect x="16" y="33" width="16" height="2.6" rx="1.3" fill="#B5D0E8" />
      <circle cx="33" cy="38" r="5" fill="#0EA882" />
      <path d="M31 38L32.4 39.4L35.3 36.5" stroke="#FFFFFF" strokeWidth="1.8" strokeLinecap="round" strokeLinejoin="round" />
    </svg>
  );
}

export function SelectFolderIllustration({ className = "w-11 h-11 shrink-0" }: { className?: string }) {
  return (
    <svg viewBox="0 0 56 56" fill="none" className={className}>
      <defs>
        <linearGradient id="folderGrad" x1="8" y1="16" x2="48" y2="46" gradientUnits="userSpaceOnUse">
          <stop offset="0%" stopColor="#65C2FF" />
          <stop offset="100%" stopColor="#0080E0" />
        </linearGradient>
      </defs>
      <path d="M8 15C8 12.8 9.8 11 12 11H23L27 16H44C46.2 16 48 17.8 48 20V24H8V15Z" fill="#8CD2FF" />
      <rect x="8" y="18" width="40" height="27" rx="5" fill="url(#folderGrad)" />
      <rect x="14" y="26" width="18" height="3" rx="1.5" fill="#FFFFFF" fillOpacity="0.85" />
      <rect x="14" y="32" width="12" height="2.5" rx="1.25" fill="#FFFFFF" fillOpacity="0.55" />
      {/* Warm amber plus echo from official icon */}
      <circle cx="40" cy="36" r="7" fill="#F5820D" stroke="#FFFFFF" strokeWidth="1.6" />
      <path d="M40 33V39M37 36H43" stroke="#FFFFFF" strokeWidth="2" strokeLinecap="round" />
    </svg>
  );
}

export function LostPartitionIllustration({ className = "w-12 h-12 shrink-0" }: { className?: string }) {
  return (
    <svg viewBox="0 0 56 56" fill="none" className={className}>
      <path
        d="M12 14C12 11.8 13.8 10 16 10H40C42.2 10 44 11.8 44 14L48 39H8L12 14Z"
        fill="#FFF4E6"
        stroke="#F6C892"
        strokeWidth="1.3"
      />
      <rect x="8" y="38" width="40" height="9" rx="3" fill="#3B5570" />
      <circle cx="28" cy="24" r="9.5" fill="#F5820D" fillOpacity="0.16" stroke="#F5820D" strokeWidth="2" strokeDasharray="5 3" />
      <circle cx="28" cy="24" r="3" fill="#F5820D" />
      <circle cx="15" cy="42.5" r="1.8" fill="#F5820D" />
    </svg>
  );
}
