import { useEffect, useState } from "react";
import perfectSyncLogo from "../assets/perfect-sync-logo.svg";
import packageInfo from "../../package.json";
import { Copy, GearSix, LinkSimple, Minus, Square, X } from "@phosphor-icons/react";
import {
  inTauri,
  onWindowResized,
  winClose,
  winIsMaximized,
  winMinimize,
  winToggleMaximize,
} from "../lib/bridge";

interface TopBarProps {
  busy?: boolean;
  onJoinLobby?: () => void;
  onOpenSettings?: () => void;
}

export function TopBar({ busy, onJoinLobby, onOpenSettings }: TopBarProps) {
  const [isMaximized, setIsMaximized] = useState(false);
  const [windowError, setWindowError] = useState(false);

  useEffect(() => {
    let active = true;
    let unlisten = () => {};
    const refresh = () => {
      void winIsMaximized()
        .then((maximized) => {
          if (active) setIsMaximized(maximized);
        })
        .catch(() => { if (active) setWindowError(true); });
    };

    refresh();
    void onWindowResized(refresh)
      .then((stop) => {
        if (active) unlisten = stop;
        else stop();
      })
      .catch(() => { if (active) setWindowError(true); });

    return () => {
      active = false;
      unlisten();
    };
  }, []);


  const toggleMaximize = async () => {
    await winToggleMaximize();
    setIsMaximized(await winIsMaximized());
  };

  return (
    <header data-tauri-drag-region className="title-bar flex h-14 min-w-0 shrink-0 items-center gap-2 border-b border-white/10 pr-2 pl-5 max-[520px]:h-12 max-[520px]:gap-0.5 max-[520px]:pl-2">
      <div data-tauri-drag-region className="flex shrink-0 items-center gap-2.5">
        <img data-tauri-drag-region src={perfectSyncLogo} alt="" draggable={false} className="h-8 w-8 rounded-lg" />
        <span data-tauri-drag-region className="text-[17px] font-semibold tracking-[-0.025em] max-[420px]:hidden">Perfect Sync</span>
        <span data-tauri-drag-region className="font-mono text-[11px] text-ink-faint max-[600px]:hidden">v{packageInfo.version}</span>
      </div>
      <div data-tauri-drag-region className="min-w-0 flex-1 self-stretch" />
      {windowError && <span role="alert" className="truncate text-[13px] text-amber-200">Window control unavailable</span>}
      {onJoinLobby && (
        <button type="button" disabled={busy} onClick={onJoinLobby} className="ring-focus flex h-9 shrink-0 items-center gap-2 rounded-lg px-3 text-[14px] font-medium text-ink hover:bg-white/8 disabled:opacity-50 max-[520px]:px-2">
          <LinkSimple size={18} weight="bold" aria-hidden="true" className="text-accent-2" />
          <span className="max-[520px]:sr-only">Join lobby</span>
        </button>
      )}
      {onOpenSettings && (
        <button type="button" disabled={busy} aria-label="Settings" title="Settings" onClick={onOpenSettings} className="ring-focus grid h-9 w-9 shrink-0 place-items-center rounded-lg text-ink-dim hover:bg-white/8 hover:text-ink disabled:opacity-50">
          <GearSix size={20} />
        </button>
      )}
      {inTauri && <div className="ml-1 flex shrink-0 items-center gap-0.5 border-l border-white/10 pl-2 max-[520px]:ml-0">
        <button
          type="button"
          aria-label="Minimize"
          onClick={() => void winMinimize().catch(() => setWindowError(true))}
          className="ring-focus grid h-10 w-10 place-items-center rounded-xl text-ink-dim transition-colors hover:bg-white/10 hover:text-ink max-[520px]:h-9 max-[520px]:w-9"
        >
          <Minus size={15} weight="bold" />
        </button>
        <button
          type="button"
          aria-label={isMaximized ? "Restore" : "Maximize"}
          title={isMaximized ? "Restore" : "Maximize"}
          onClick={() => void toggleMaximize().catch(() => setWindowError(true))}
          className="ring-focus grid h-10 w-10 place-items-center rounded-xl text-ink-dim transition-colors hover:bg-white/10 hover:text-ink max-[520px]:h-9 max-[520px]:w-9"
        >
          {isMaximized ? <Copy size={13} weight="bold" /> : <Square size={13} weight="bold" />}
        </button>
        <button
          type="button"
          aria-label="Close"
          onClick={() => void winClose().catch(() => setWindowError(true))}
          className="ring-focus grid h-10 w-10 place-items-center rounded-xl text-ink-dim transition-colors hover:bg-[#e23b3b] hover:text-white max-[520px]:h-9 max-[520px]:w-9"
        >
          <X size={16} weight="bold" />
        </button>
      </div>}
    </header>
  );
}
