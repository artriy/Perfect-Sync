import { useRef, useState } from "react";
import { motion, useReducedMotion } from "motion/react";
import { Warning } from "@phosphor-icons/react";
import type { MainMod } from "../lib/mainMods";
import { useModalFocus } from "../lib/useModalFocus";

interface MainModWarningProps {
  mods: readonly MainMod[];
  profileName?: string;
  actionLabel: string;
  onCancel: () => void;
  onConfirm: () => void;
}

export function MainModWarning(props: MainModWarningProps) {
  const scope = JSON.stringify([props.profileName, props.actionLabel, props.mods]);
  return <ConflictReview key={scope} {...props} />;
}

function ConflictReview({ mods, profileName, actionLabel, onCancel, onConfirm }: MainModWarningProps) {
  const reduce = useReducedMotion();
  const dialogRef = useRef<HTMLDivElement>(null);
  const [acknowledged, setAcknowledged] = useState(false);
  useModalFocus(true, dialogRef, onCancel);

  return (
    <motion.div
      className="fixed inset-0 z-[80] grid grid-cols-1 place-items-center bg-black/60 p-4"
      initial={reduce ? false : { opacity: 0 }}
      animate={{ opacity: 1 }}
      transition={{ duration: 0.14 }}
      onMouseDown={(event) => {
        if (event.target === event.currentTarget) onCancel();
      }}
    >
      <div
        ref={dialogRef}
        role="alertdialog"
        aria-modal="true"
        aria-labelledby="main-mod-warning-title"
        aria-describedby="main-mod-warning-description"
        tabIndex={-1}
        className="panel flex max-h-[calc(100dvh-2rem)] w-[560px] max-w-full flex-col overflow-y-auto wrap-anywhere"
      >
        <header className="flex shrink-0 items-center gap-3 border-b border-line px-5 py-4">
          <Warning size={23} className="shrink-0 text-warning" aria-hidden="true" />
          <h2 id="main-mod-warning-title" className="text-[22px] font-bold">Main mods may conflict</h2>
        </header>
        <div className="scroll-region min-h-0 [@media(max-height:510px)]:shrink-0 overflow-y-auto px-5 py-4 [overflow-wrap:anywhere]">
          {profileName && <p className="mb-2 font-semibold text-accent">{profileName}</p>}
          <p id="main-mod-warning-description" className="text-ink-muted">
            These mods change the same parts of Among Us. Running them together can stop the game from starting or break a lobby.
          </p>
          <ul className="my-3 divide-y divide-line border-y border-line" aria-label="Main mods in this combination">
            {mods.map((mod) => (
              <li key={mod.id} className="flex flex-wrap items-baseline justify-between gap-x-3 py-2">
                <span className="font-semibold">{mod.name}</span>
                <span className="font-mono text-xs text-ink-muted">{mod.id}</span>
              </li>
            ))}
          </ul>
          <p className="text-ink-muted">Use one main mod per profile to avoid this conflict.</p>
          <label className="mt-3 flex cursor-pointer items-start gap-2.5 py-1 font-medium">
            <input
              type="checkbox"
              checked={acknowledged}
              onChange={(event) => setAcknowledged(event.target.checked)}
              className="ring-focus mt-0.5 h-4 w-4 shrink-0 accent-accent"
            />
            I understand the risk and want to keep this combination.
          </label>
        </div>
        <footer className="flex shrink-0 flex-wrap justify-end gap-2 border-t border-line px-5 py-4">
          <button type="button" data-autofocus onClick={onCancel} className="ring-focus control px-4 py-2">
            Cancel
          </button>
          <button
            type="button"
            disabled={!acknowledged}
            onClick={onConfirm}
            className="ring-focus primary px-4 py-2 disabled:opacity-45"
          >
            {actionLabel}
          </button>
        </footer>
      </div>
    </motion.div>
  );
}
