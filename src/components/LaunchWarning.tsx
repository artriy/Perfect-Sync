import { useRef, useState } from "react";
import { motion, useReducedMotion } from "motion/react";
import { Warning } from "@phosphor-icons/react";
import { useModalFocus } from "../lib/useModalFocus";

interface LaunchWarningProps {
  open: boolean;
  profileName?: string;
  instanceName?: string;
  onInstall: () => void | Promise<void>;
  onLaunchAnyway: () => void | Promise<void>;
  onCancel: () => void;
}

export function LaunchWarning(props: LaunchWarningProps) {
  if (!props.open) return null;
  return <LaunchDecision key={JSON.stringify([props.profileName, props.instanceName])} {...props} />;
}

function LaunchDecision({ profileName, instanceName, onInstall, onLaunchAnyway, onCancel }: LaunchWarningProps) {
  const reduce = useReducedMotion();
  const dialogRef = useRef<HTMLDivElement>(null);
  const [pending, setPending] = useState<"modded" | "vanilla" | null>(null);
  const [error, setError] = useState("");
  const close = () => {
    if (!pending) onCancel();
  };
  useModalFocus(true, dialogRef, close);

  const launch = async (mode: "modded" | "vanilla") => {
    if (pending) return;
    setPending(mode);
    setError("");
    try {
      await (mode === "modded" ? onInstall() : onLaunchAnyway());
    } catch (reason: unknown) {
      setError(reason instanceof Error ? reason.message : String(reason));
    } finally {
      setPending(null);
    }
  };

  return (
    <motion.div
      className="fixed inset-0 z-[58] grid place-items-center bg-[rgba(6,4,18,0.72)] p-4"
      initial={reduce ? false : { opacity: 0 }}
      animate={{ opacity: 1 }}
      transition={{ duration: 0.14 }}
      onMouseDown={(event) => {
        if (event.target === event.currentTarget) close();
      }}
    >
      <div
        ref={dialogRef}
        role="alertdialog"
        aria-modal="true"
        aria-labelledby="launch-warning-title"
        aria-describedby="launch-warning-description"
        aria-busy={pending !== null}
        tabIndex={-1}
        className="glass-strong flex max-h-[calc(100dvh-2rem)] w-[540px] max-w-full flex-col overflow-hidden rounded-2xl text-sm text-ink"
      >
        <header className="flex shrink-0 items-center gap-2.5 border-b border-white/10 px-5 py-4">
          <Warning size={22} weight="fill" className="shrink-0 text-[#ffd9a8]" aria-hidden="true" />
          <h2 id="launch-warning-title" className="text-xl font-semibold">Mods aren't ready to launch</h2>
        </header>
        <div className="scroll-region min-h-0 space-y-3 overflow-y-auto px-5 py-4 [overflow-wrap:anywhere]">
          {(profileName || instanceName) && (
            <div className="flex flex-wrap items-baseline gap-x-3">
              <span className="font-semibold text-accent">{profileName}</span>
              <span className="text-[13px] text-ink-muted">{instanceName}</span>
            </div>
          )}
          <p id="launch-warning-description">
            Perfect Sync couldn't verify the BepInEx loader and mods in this profile's copy of Among Us.
          </p>
          <p className="text-ink-muted">
            Prepare the profile and launch with mods, or play without mods in a separate vanilla copy. Neither changes your original game.
          </p>
          {error && <p role="alert" className="text-[#ffabab]">{error}</p>}
        </div>
        <footer className="flex shrink-0 flex-wrap justify-end gap-2 border-t border-white/10 px-5 py-3.5">
          <button type="button" data-autofocus onClick={close} disabled={!!pending} className="ring-focus glass mr-auto rounded-lg px-4 py-2 disabled:opacity-45">
            Cancel
          </button>
          <button type="button" disabled={!!pending} onClick={() => void launch("vanilla")} className="ring-focus glass rounded-lg px-4 py-2 disabled:opacity-45">
            {pending === "vanilla" ? "Launching…" : "Launch vanilla"}
          </button>
          <button type="button" disabled={!!pending} onClick={() => void launch("modded")} className="ring-focus accent-grad rounded-lg px-4 py-2 font-semibold text-[#0d0820] disabled:opacity-45">
            {pending === "modded" ? "Preparing…" : "Prepare & launch"}
          </button>
        </footer>
      </div>
    </motion.div>
  );
}
