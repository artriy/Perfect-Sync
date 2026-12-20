export function ProfileMark({ color, size = 24 }: { color: string; size?: number }) {
  return (
    <svg width={size} height={size} viewBox="0 0 24 24" className="shrink-0" aria-hidden="true" fill="none" stroke="currentColor" strokeWidth="1.7" strokeLinecap="round" strokeLinejoin="round">
      <path d="m2 7 10-5 10 5-10 5Z" />
      <path d="m2 12 10 5 10-5" stroke={color} strokeWidth="2.3" />
      <path d="m2 17 10 5 10-5" />
    </svg>
  );
}
