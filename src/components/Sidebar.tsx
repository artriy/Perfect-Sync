import { useLayoutEffect, useRef } from "react";
import { ArrowUp, CaretRight, GearSix, Plus } from "@phosphor-icons/react";
import packageInfo from "../../package.json";
import { isTou, isTouProvider } from "../lib/bundles";
import type { Profile } from "../lib/types";
import { ProfileMark } from "./ProfileMark";

interface SidebarProps {
  profiles: Profile[];
  activeId: string;
  busy: boolean;
  selectionBlocked: boolean;
  onSelect: (id: string) => void;
  onNewProfile: () => void;
  onOpenSettings: () => void;
}

export function Sidebar({ profiles, activeId, busy, selectionBlocked, onSelect, onNewProfile, onOpenSettings }: SidebarProps) {
  const currentProfile = useRef<HTMLButtonElement>(null);
  useLayoutEffect(() => {
    currentProfile.current?.scrollIntoView({ block: "nearest", inline: "nearest" });
  }, [activeId]);

  return (
    <aside className="profile-rail flex min-h-0 shrink-0 flex-col gap-3 border-r border-line max-[720px]:flex-row max-[720px]:items-center max-[720px]:gap-2 max-[720px]:border-r-0 max-[720px]:border-b">
      <div className="flex items-center justify-between gap-2 pl-3 max-[720px]:pl-0">
        <h2 className="text-[clamp(17px,1.65vw,23px)] font-normal text-ink-muted max-[720px]:sr-only">Profiles</h2>
        <button type="button" disabled={busy} onClick={onNewProfile} aria-label="New profile" title="New profile" className="ring-focus flex h-9 items-center gap-1 rounded-lg px-2 text-[15px] font-medium text-ink-dim hover:bg-control hover:text-ink disabled:opacity-50">
          <Plus size={18} aria-hidden="true" /><span className="max-[720px]:sr-only">New</span>
        </button>
      </div>
      <nav aria-label="Profiles" className="scroll-region -mx-1 flex flex-1 flex-col gap-1.5 overflow-y-auto px-1 py-1 max-[720px]:flex-row max-[720px]:overflow-x-auto max-[720px]:overflow-y-hidden">
        {profiles.map((profile) => {
          const selected = activeId === profile.id;
          const bundle = profile.mods.some((mod) => mod.enabled && isTou(mod.packageId));
          let enabled = 0;
          let updates = 0;
          for (const mod of profile.mods) {
            if (mod.managed || (bundle && isTouProvider(mod.packageId))) continue;
            if (mod.enabled) enabled++;
            if (mod.update) updates++;
          }
          const status = !profile.gameInstanceId ? "Choose a game" : enabled ? `${enabled} enabled` : "No mods enabled";
          return (
            <button
              key={profile.id}
              ref={selected ? currentProfile : undefined}
              type="button"
              aria-current={selected ? "page" : undefined}
              disabled={selectionBlocked}
              onClick={() => onSelect(profile.id)}
              title={`${profile.name} · ${status}`}
              className="nav-choice ring-focus relative flex min-h-[clamp(52px,5.2vw,74px)] min-w-0 shrink-0 items-center gap-2 px-2.5 py-1.5 text-left text-[clamp(17px,1.65vw,23px)] leading-[1.15] tracking-[-0.02em] max-[720px]:min-h-10 max-[720px]:max-w-60 max-[720px]:text-[16px]"
            >
              <ProfileMark color={profile.crewColor} />
              <span className="line-clamp-2 min-w-0 flex-1 wrap-anywhere text-balance">{profile.name}</span>
              <span className="sr-only">{status}</span>
              {selected ? <CaretRight size={19} className="shrink-0" aria-hidden="true" /> : updates > 0 && (
                <span className="flex shrink-0 items-center text-[14px] tabular-nums" title={`${updates} updates available`}>
                  <ArrowUp size={14} aria-hidden="true" />{updates}<span className="sr-only"> updates available</span>
                </span>
              )}
            </button>
          );
        })}
      </nav>
      <div className="flex items-center justify-between gap-1">
        <button type="button" disabled={busy} aria-label="Settings" title="Settings" onClick={onOpenSettings} className="ring-focus flex h-11 items-center gap-2.5 rounded-lg px-3 text-[17px] text-ink-dim hover:bg-control hover:text-ink disabled:opacity-50 max-[720px]:px-2">
          <GearSix size={22} aria-hidden="true" /><span className="max-[720px]:sr-only">Settings</span>
        </button>
        <span className="pr-2 text-[14px] text-ink-muted tabular-nums max-[720px]:hidden">v{packageInfo.version}</span>
      </div>
    </aside>
  );
}
