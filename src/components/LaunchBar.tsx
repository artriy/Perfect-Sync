import { ArrowClockwise, CircleNotch, GameController, Play, Stop, Wrench } from "@phosphor-icons/react";
import type { GameStatus } from "../lib/types";

interface LaunchBarProps {
  profileName: string;
  assigned: boolean;
  game: GameStatus;
  error?: string;
  busy: boolean;
  onLaunch: () => void;
  onVanilla: () => void;
  onStop: () => void;
  onSetup: () => void;
  onAssign: () => void;
  onCheck: () => void;
}

const STATUS: Record<GameStatus, string> = {
  checking: "Checking game status…",
  unknown: "Game status unknown",
  starting: "Waiting for the game…",
  running: "Game running",
  stopping: "Waiting for the game to close…",
  stopped: "Game closed",
};

export function LaunchBar({ profileName, assigned, game, error, busy, onLaunch, onVanilla, onStop, onSetup, onAssign, onCheck }: LaunchBarProps) {
  const running = game === "running";
  const waiting = game === "starting" || game === "checking" || game === "stopping";
  const action = !assigned ? "Choose game" : game === "unknown" ? "Check again" : running ? "Stop" : "Launch";
  const Icon = !assigned ? GameController : game === "unknown" ? ArrowClockwise : running ? Stop : waiting ? CircleNotch : Play;
  return (
    <footer className="launch-bar flex min-w-0 shrink-0 flex-wrap items-center justify-end gap-2.5 border-t border-line bg-surface pt-4 max-[720px]:pb-4">
      <div role="status" className="min-w-36 flex-1 max-[840px]:basis-full">
        <div className={`text-[17px] font-bold leading-6 ${!assigned || game === "unknown" ? "text-warning" : running ? "text-crew-mint" : "text-ink"}`}>
          {!assigned ? "No game assigned" : busy && game === "stopped" ? "Saving changes…" : STATUS[game]}
        </div>
        <p className="mt-0.5 truncate text-[14px] text-ink-muted" title={error}>
          {!assigned ? "Select the original installation" : error ?? (running ? "Stop before editing mods" : "Uses a separate game copy")}
        </p>
      </div>
      {assigned && game === "stopped" && (
        <>
          <button type="button" disabled={busy} onClick={onSetup} title="Verify and prepare this profile without launching" className="ring-focus flex min-h-10 items-center gap-2 rounded-lg px-2 text-[15px] font-medium text-ink-dim enabled:hover:bg-control enabled:hover:text-ink disabled:opacity-50">
            <Wrench size={18} aria-hidden="true" /> Prepare mods
          </button>
          <button type="button" disabled={busy} onClick={onVanilla} title="Launch without mods. Keep this profile’s selections." className="ring-focus control min-h-10 px-4 text-[15px] font-semibold disabled:opacity-50">
            Play vanilla
          </button>
        </>
      )}
      <button
        type="button"
        onClick={!assigned ? onAssign : game === "unknown" ? onCheck : running ? onStop : onLaunch}
        disabled={busy || (assigned && waiting)}
        aria-label={assigned && (game === "stopped" || running) ? `${action} ${profileName}` : action}
        className={`ring-focus flex min-h-11 min-w-0 items-center justify-center gap-2 rounded-lg px-6 text-[18px] font-bold disabled:opacity-60 max-[480px]:w-full sm:min-w-36 ${running ? "bg-danger text-on-accent enabled:hover:bg-red-200" : "primary"}`}
      >
        <Icon size={19} weight="fill" className={assigned && waiting ? "animate-spin" : undefined} aria-hidden="true" />
        {assigned && waiting ? game === "stopping" ? "Stopping" : game === "starting" ? "Starting" : "Checking" : action}
      </button>
    </footer>
  );
}
