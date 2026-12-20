export function ProfileMark({ color, size = 32 }: { color: string; size?: number }) {
  return (
    <svg width={size} height={size} viewBox="0 0 48 48" className="shrink-0" aria-hidden="true" style={{ color }} fill="none">
      <rect x="1" y="1" width="46" height="46" rx="14" fill="currentColor" fillOpacity=".11" />
      <rect x="1.5" y="1.5" width="45" height="45" rx="13.5" stroke="currentColor" strokeOpacity=".24" />
      <g transform="rotate(-27 24 24)">
        <rect x="6.5" y="11.5" width="26" height="15" rx="7.5" fill="currentColor" />
        <rect x="15.5" y="21.5" width="26" height="15" rx="7.5" fill="#111423" stroke="#111423" strokeWidth="4" />
        <rect x="15.5" y="21.5" width="26" height="15" rx="7.5" fill="currentColor" fillOpacity=".24" stroke="currentColor" strokeWidth="2.5" />
        <path d="M11 19a3.5 3.5 0 0 1 3.5-3.5H19" stroke="white" strokeOpacity=".8" strokeWidth="2.3" strokeLinecap="round" />
        <path d="M31 29h4" stroke="currentColor" strokeWidth="3" strokeLinecap="round" />
      </g>
    </svg>
  );
}
