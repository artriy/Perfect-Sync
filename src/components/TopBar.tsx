import { useEffect, useState } from "react";
import perfectSyncLogo from "../../docs/assets/logo-mark.svg";
import { Copy, LinkSimple, Minus, Square, X } from "@phosphor-icons/react";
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
}

export function TopBar({ busy, onJoinLobby }: TopBarProps) {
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
    <header data-tauri-drag-region className="title-bar flex min-w-0 shrink-0 items-center gap-2 border-b border-line max-[520px]:gap-0">
      <div data-tauri-drag-region className="flex shrink-0 items-center gap-2.5">
        <img data-tauri-drag-region src={perfectSyncLogo} alt="" draggable={false} className="size-[clamp(34px,3.4vw,48px)] max-[520px]:size-7" />
        <span data-tauri-drag-region className="text-[clamp(23px,2.35vw,33px)] font-bold tracking-[-0.035em] max-[520px]:text-[19px]">Perfect Sync</span>
      </div>
      <div data-tauri-drag-region className="min-w-0 flex-1 self-stretch" />
      {windowError && <span role="alert" className="truncate text-[14px] text-warning">Window control unavailable</span>}
      {onJoinLobby && (
        <button type="button" disabled={busy} onClick={onJoinLobby} title="Join lobby" className="ring-focus flex h-10 shrink-0 items-center gap-2 rounded-lg px-3 text-[17px] text-ink-dim hover:bg-control hover:text-ink disabled:opacity-50 max-[520px]:px-2">
          <LinkSimple size={21} aria-hidden="true" />
          <span className="max-[520px]:sr-only">Join lobby</span>
        </button>
      )}
      {inTauri && <div className="flex shrink-0 items-center sm:ml-3">
        <button
          type="button"
          aria-label="Minimize"
          onClick={() => void winMinimize().catch(() => setWindowError(true))}
          className="ring-focus grid size-10 place-items-center rounded-lg text-ink-dim hover:bg-control hover:text-ink max-[520px]:size-8"
        >
          <Minus size={22} />
        </button>
        <button
          type="button"
          aria-label={isMaximized ? "Restore" : "Maximize"}
          title={isMaximized ? "Restore" : "Maximize"}
          onClick={() => void toggleMaximize().catch(() => setWindowError(true))}
          className="ring-focus grid size-10 place-items-center rounded-lg text-ink-dim hover:bg-control hover:text-ink max-[520px]:size-8"
        >
          {isMaximized ? <Copy size={18} /> : <Square size={18} />}
        </button>
        <button
          type="button"
          aria-label="Close"
          onClick={() => void winClose().catch(() => setWindowError(true))}
          className="ring-focus grid size-10 place-items-center rounded-lg text-ink-dim hover:bg-[#a62e31] hover:text-white max-[520px]:size-8"
        >
          <X size={25} />
        </button>
      </div>}
    </header>
  );
}
