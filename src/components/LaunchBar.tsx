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
    <footer className="launch-bar flex min-w-0 flex-wrap items-center gap-2.5 border-t border-white/10 px-[var(--gutter)] py-4 max-[720px]:sticky max-[720px]:bottom-0 max-[720px]:z-20">
      <div role="status" className="min-w-32 flex-1 max-[620px]:basis-full">
        <div className="flex items-center gap-2 text-[14px] font-medium text-ink">
          <span aria-hidden="true" className={`h-2 w-2 shrink-0 rounded-full ${!assigned || game === "unknown" ? "bg-amber-300" : running ? "bg-emerald-300" : waiting || busy ? "bg-accent" : "bg-ink-faint"}`} />
          {!assigned ? "No game assigned" : busy && game === "stopped" ? "Saving changes…" : STATUS[game]}
        </div>
        <p className="mt-0.5 truncate text-[12.5px] text-ink-faint" title={error}>
          {!assigned ? "Select the original installation" : error ?? (running ? "Stop before editing mods" : "Uses a separate game copy")}
        </p>
      </div>
      {assigned && game === "stopped" && (
        <>
          <button type="button" disabled={busy} onClick={onSetup} title="Verify and prepare this profile without launching" className="ring-focus flex min-h-10 items-center gap-1.5 rounded-lg px-2 text-[13.5px] font-medium text-ink-dim hover:bg-white/8 disabled:opacity-50">
            <Wrench size={16} aria-hidden="true" /> Prepare mods
          </button>
          <button type="button" disabled={busy} onClick={onVanilla} title="Launch without mods. Keep this profile’s selections." className="ring-focus glass flex min-h-10 items-center rounded-lg px-3.5 text-[13.5px] font-medium text-ink-dim hover:text-ink disabled:opacity-50">
            Play vanilla
          </button>
        </>
      )}
      <button
        type="button"
        onClick={!assigned ? onAssign : game === "unknown" ? onCheck : running ? onStop : onLaunch}
        disabled={busy || (assigned && waiting)}
        aria-label={assigned && (game === "stopped" || running) ? `${action} ${profileName}` : action}
        className={`ring-focus flex min-h-12 min-w-0 items-center justify-center gap-2.5 rounded-xl px-6 text-[16px] font-semibold transition-[filter] hover:brightness-110 disabled:opacity-60 sm:min-w-40 ${running ? "border border-red-300/35 bg-red-400/15 text-red-200" : "accent-grad text-[#101226]"}`}
      >
        <Icon size={19} weight="fill" className={assigned && waiting ? "animate-spin" : undefined} aria-hidden="true" />
        {assigned && waiting ? game === "stopping" ? "Stopping" : game === "starting" ? "Starting" : "Checking" : action}
      </button>
    </footer>
  );
}
