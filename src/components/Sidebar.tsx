import { ArrowUp, Plus } from "@phosphor-icons/react";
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
}

export function Sidebar({ profiles, activeId, busy, selectionBlocked, onSelect, onNewProfile }: SidebarProps) {
  return (
    <aside className="profile-rail flex min-h-0 w-[clamp(210px,21vw,272px)] shrink-0 flex-col gap-3 border-r border-white/10 p-3 max-[720px]:w-full max-[720px]:flex-row max-[720px]:items-center max-[720px]:border-r-0 max-[720px]:border-b max-[720px]:py-2">
      <div className="flex items-center justify-between gap-2 px-2 pt-1 max-[720px]:shrink-0 max-[720px]:px-0 max-[720px]:pt-0">
        <h2 className="text-[14px] font-semibold text-ink-dim max-[720px]:sr-only">Profiles <span className="ml-1 text-[12px] font-normal text-ink-faint">{profiles.length}</span></h2>
        <button type="button" disabled={busy} onClick={onNewProfile} aria-label="New profile" className="ring-focus flex h-8 items-center gap-1 rounded-lg px-2 text-[13px] font-medium text-accent hover:bg-white/8 disabled:opacity-50">
          <Plus size={14} weight="bold" aria-hidden="true" /> New
        </button>
      </div>
      <nav aria-label="Profiles" className="scroll-region -mx-1 flex flex-1 flex-col gap-1 overflow-y-auto px-1 py-1 max-[720px]:flex-row max-[720px]:overflow-x-auto max-[720px]:overflow-y-hidden">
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
          return (
            <button
              key={profile.id}
              type="button"
              aria-current={selected ? "page" : undefined}
              disabled={selectionBlocked}
              onClick={() => onSelect(profile.id)}
              title={profile.name}
              className="profile-link ring-focus flex min-w-0 shrink-0 items-center gap-2.5 rounded-xl border border-transparent px-2.5 py-3 text-left max-[720px]:w-48 max-[720px]:py-1.5"
            >
              <ProfileMark color={profile.crewColor} size={34} />
              <span className="min-w-0 flex-1">
                <span className="block truncate text-[14.5px] leading-5 font-medium">{profile.name}</span>
                <span className="mt-0.5 block truncate text-[12.5px] leading-4 text-ink-faint">
                  {!profile.gameInstanceId ? "Choose a game" : enabled ? `${enabled} enabled` : "No mods enabled"}
                </span>
              </span>
              {updates > 0 && (
                <span className="flex items-center gap-0.5 rounded-md bg-[#a18afa]/15 px-1.5 py-1 text-[12px] leading-none font-medium text-[#d3c7ff]" aria-label={`${updates} updates available`}>
                  <ArrowUp size={11} weight="bold" aria-hidden="true" />{updates}
                </span>
              )}
            </button>
          );
        })}
      </nav>
    </aside>
  );
}
