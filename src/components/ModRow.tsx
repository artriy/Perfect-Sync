import { useCallback, useId, useRef, useState } from "react";
import { createPortal } from "react-dom";
import {
  ArrowUp,
  CaretDown,
  CircleNotch,
  MapTrifold,
  TrashSimple,
} from "@phosphor-icons/react";
import { primaryTag } from "./Pill";
import { TAG_LABEL } from "../lib/palette";
import { TrustBadge } from "./TrustBadge";
import { Toggle } from "./Toggle";
import type { ProfileMod, Trust } from "../lib/types";
import { useModalFocus } from "../lib/useModalFocus";

interface ModRowProps {
  mod: ProfileMod;
  busy?: boolean;
  toggleBlocked?: boolean;
  togglePending?: boolean;
  onToggle: () => void;
  onRemove: () => Promise<void>;
  onPickRelease: () => void;
  onBrowseMaps?: () => void;
  trust?: Trust;
}

function errorMessage(error: unknown): string {
  if (error instanceof Error && error.message) return error.message;
  if (typeof error === "string" && error) return error;
  try {
    const value = String(error);
    return value && value !== "[object Object]" ? value : "The mod could not be removed.";
  } catch {
    return "The mod could not be removed.";
  }
}

export function ModRow({
  mod,
  busy = false,
  toggleBlocked = false,
  togglePending = false,
  trust,
  onToggle,
  onRemove,
  onPickRelease,
  onBrowseMaps,
}: ModRowProps) {
  const tag = mod.tags.length ? primaryTag(mod.tags) : null;
  const [confirmOpen, setConfirmOpen] = useState(false);
  const [removing, setRemoving] = useState(false);
  const [removeError, setRemoveError] = useState<string | null>(null);
  const removeInFlight = useRef(false);
  const confirmRef = useRef<HTMLDivElement>(null);
  const titleId = useId();
  const descriptionId = useId();
  const unavailable = busy || removing;
  const toggleUnavailable = toggleBlocked || removing;
  const levelImposter = mod.packageId.toLowerCase() === "digiworm0/levelimposter";

  const closeConfirm = useCallback(() => {
    if (removeInFlight.current) return;
    setConfirmOpen(false);
    setRemoveError(null);
  }, []);
  useModalFocus(confirmOpen, confirmRef, closeConfirm);

  const requestRemoval = () => {
    if (busy || mod.tags.includes("loader") || removeInFlight.current) return;
    setRemoveError(null);
    setConfirmOpen(true);
  };

  const confirmRemoval = async () => {
    if (busy || mod.tags.includes("loader") || removeInFlight.current) return;
    removeInFlight.current = true;
    setRemoving(true);
    setRemoveError(null);
    try {
      await onRemove();
      setConfirmOpen(false);
    } catch (error) {
      setRemoveError(errorMessage(error));
    } finally {
      removeInFlight.current = false;
      setRemoving(false);
    }
  };

  return (
    <>
      <div aria-busy={removing || togglePending} className="group-row flex min-h-[84px] flex-wrap items-center gap-3 py-3 first:rounded-t-xl last:rounded-b-xl">
        <div className="min-w-[min(10rem,100%)] flex-1 max-[620px]:basis-full">
          <div className="flex items-center gap-2">
            <span className={`truncate text-[17px] leading-6 font-bold tracking-[-0.015em] ${mod.enabled ? "text-ink" : "text-ink-muted"}`} title={mod.name}>{mod.name}</span>
            {trust && <TrustBadge trust={trust} compact />}
            {togglePending && <span role="status" className="flex items-center gap-1 text-[13px] text-ink-muted"><CircleNotch size={15} className="animate-spin" aria-hidden="true" /> Saving<span className="sr-only"> {mod.name}</span></span>}
          </div>
          <div className="mt-0.5 truncate text-[14px] leading-5 text-ink-dim" title={[mod.repo, mod.asset, mod.file].filter(Boolean).join(" · ")}>
            {mod.personal || mod.source === "file" ? "Device only · " : tag ? `${TAG_LABEL[tag]} · ` : ""}
            {mod.asset || mod.file || mod.repo || mod.packageId}
          </div>
        </div>
        <div className="ml-auto flex min-w-0 max-w-full flex-wrap items-center justify-end gap-2.5">
          {levelImposter && onBrowseMaps && (
            <button
              type="button"
              onClick={() => {
                if (!unavailable) onBrowseMaps();
              }}
              disabled={unavailable}
              aria-label="Add or manage LevelImposter maps"
              className="ring-focus control flex h-9 items-center gap-1.5 px-3 text-[15px] font-semibold disabled:opacity-50"
            >
              <MapTrifold size={14} weight="bold" /> Maps
            </button>
          )}

          {mod.source === "file" ? (
            <span className="w-32 text-center text-[15px] text-ink-muted">Local DLL</span>
          ) : (
            <button type="button" disabled={unavailable} onClick={onPickRelease}
              aria-label={`Choose version and file for ${mod.name}; current version ${mod.version}${mod.update ? `; update available ${mod.update}` : ""}`}
              title={`${mod.version}${mod.asset ? ` · ${mod.asset}` : ""}${mod.update ? ` · Update to ${mod.update}` : ""}`}
              className="ring-focus control flex h-9 w-[clamp(146px,13vw,192px)] min-w-0 items-center gap-1.5 px-2 text-[15px] font-semibold tabular-nums disabled:opacity-60">
              {mod.update && <ArrowUp size={15} className="shrink-0" weight="bold" aria-hidden="true" />}
              <span className="flex-1 truncate">{mod.version}</span>
              <CaretDown size={15} className="shrink-0" aria-hidden="true" />
            </button>
          )}

          {!mod.tags.includes("loader") && (
            <>
              <Toggle
                on={mod.enabled}
                onChange={() => {
                  if (!toggleUnavailable) onToggle();
                }}
                disabled={toggleUnavailable}
                label={`${mod.enabled ? "Disable" : "Enable"} ${mod.name}`}
              />

              <button
                type="button"
                onClick={requestRemoval}
                disabled={unavailable}
                aria-label={`Remove ${mod.name}`}
                title={`Remove ${mod.name}`}
                className="ring-focus -mx-1 grid size-9 shrink-0 place-items-center rounded-lg text-ink-muted enabled:hover:bg-danger/10 enabled:hover:text-danger disabled:opacity-50"
              >
                <TrashSimple size={19} aria-hidden="true" />
              </button>
            </>
          )}
        </div>
      </div>

      {confirmOpen &&
        createPortal(
          <div className="fixed inset-0 z-[70] grid grid-cols-1 place-items-center p-4">
            <button
              type="button"
              className="absolute inset-0 cursor-default bg-black/60"
              onClick={closeConfirm}
              disabled={removing}
              aria-label="Cancel mod removal"
              tabIndex={-1}
            />
            <div
              ref={confirmRef}
              role="alertdialog"
              aria-modal="true"
              aria-labelledby={titleId}
              aria-describedby={descriptionId}
              aria-busy={removing}
              tabIndex={-1}
              className="panel relative max-h-[calc(100dvh-2rem)] w-full max-w-md overflow-y-auto p-6 text-left"
            >
              <h2 id={titleId} className="text-[22px] font-bold">
                Remove this mod?
              </h2>
              <p id={descriptionId} className="mt-2 wrap-anywhere text-ink-dim">
                Remove <strong className="font-semibold text-ink">{mod.name}</strong> from this profile? You can add it again later.
              </p>
              {removeError && (
                <p role="alert" className="mt-3 wrap-anywhere text-danger">
                  {removeError}
                </p>
              )}
              <div className="mt-5 flex flex-wrap justify-end gap-2">
                <button
                  type="button"
                  data-autofocus
                  onClick={closeConfirm}
                  disabled={removing}
                  className="ring-focus control px-4 py-2 font-semibold disabled:opacity-50"
                >
                  Cancel
                </button>
                <button
                  type="button"
                  onClick={() => void confirmRemoval()}
                  disabled={removing || busy}
                  className="ring-focus rounded-lg bg-danger px-4 py-2 font-bold text-on-accent hover:bg-red-200 disabled:opacity-50"
                >
                  {removing ? "Removing…" : "Remove mod"}
                </button>
              </div>
            </div>
          </div>,
          document.body,
        )}
    </>
  );
}
