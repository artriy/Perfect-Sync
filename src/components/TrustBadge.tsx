import { ShieldCheck, UsersThree, Warning } from "@phosphor-icons/react";
import type { Trust } from "../lib/types";

const STYLE = {
  trusted: { label: "Trusted", Icon: ShieldCheck },
  community: { label: "Community dev", Icon: UsersThree },
  flagged: { label: "Unverified", Icon: Warning },
} as const;

/** Shows a mod's vetting tier. `compact` keeps the visible presentation to an icon. */
export function TrustBadge({ trust, compact }: { trust: Trust; compact?: boolean }) {
  const s = STYLE[trust];
  const accessibleLabel = `${s.label} trust tier`;
  return (
    <span
      className={`inline-flex shrink-0 items-center gap-1 text-[13px] font-medium leading-5 whitespace-nowrap ${trust === "flagged" ? "text-warning" : "text-ink-muted"}`}
      title={accessibleLabel}
      role={compact ? "img" : undefined}
      aria-label={compact ? accessibleLabel : undefined}
    >
      <s.Icon size={compact ? 18 : 16} aria-hidden="true" />
      {!compact && s.label}
    </span>
  );
}
