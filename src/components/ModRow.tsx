import { useCallback, useId, useRef, useState } from "react";
import { createPortal } from "react-dom";
import {
  ArrowUp,
  CaretDown,
  CircleNotch,
  GearSix,
  MapTrifold,
  PuzzlePiece,
  Sparkle,
  TrashSimple,
  UsersThree,
  type Icon,
} from "@phosphor-icons/react";
import { primaryTag } from "./Pill";
import { TAG_STYLE } from "../lib/palette";
import { TrustBadge } from "./TrustBadge";
import { Toggle } from "./Toggle";
import type { ModTag, ProfileMod, Trust } from "../lib/types";
import { useModalFocus } from "../lib/useModalFocus";

const ICON: Partial<Record<ModTag, Icon>> = {
  role: UsersThree,
  "all-client": UsersThree,
  "host-only": UsersThree,
  map: MapTrifold,
  cosmetic: Sparkle,
  library: PuzzlePiece,
  loader: GearSix,
};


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
  const style = TAG_STYLE[tag ?? "library"];
  const Glyph = (tag && ICON[tag]) || PuzzlePiece;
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
      <div aria-busy={removing || togglePending} className="surface-row flex min-w-0 flex-wrap items-center gap-3 px-3.5 py-3.5">
        <span className="grid h-10 w-10 shrink-0 place-items-center rounded-xl" style={{ backgroundColor: style.bg, color: style.fg }} aria-hidden="true">
          <Glyph size={21} weight="duotone" />
        </span>
        <div className="min-w-[min(10rem,100%)] flex-1">
          <div className="flex items-center gap-2">
            <span className={`truncate text-[15.5px] font-medium ${mod.enabled ? "text-ink" : "text-ink-muted"}`} title={mod.name}>{mod.name}</span>
            {trust && <TrustBadge trust={trust} compact />}
          </div>
          <div className="mt-0.5 truncate text-[12.5px] text-ink-faint" title={[mod.repo, mod.asset, mod.file].filter(Boolean).join(" · ")}>
            {mod.personal || mod.source === "file" ? "Device only · " : tag ? `${style.label} · ` : ""}
            {mod.asset || mod.file || mod.repo || mod.packageId}
          </div>
        </div>
        <div className="ml-auto flex min-w-0 max-w-full flex-wrap items-center justify-end gap-2">
          {togglePending ? (
            <span role="status" className="flex items-center gap-1 text-[12px] text-ink-muted"><CircleNotch size={14} className="animate-spin" aria-hidden="true" /> Saving<span className="sr-only"> {mod.name}</span></span>
          ) : !mod.enabled ? <span className="text-[12px] text-ink-faint">Off</span> : null}

          {levelImposter && onBrowseMaps && (
            <button
              type="button"
              onClick={() => {
                if (!unavailable) onBrowseMaps();
              }}
              disabled={unavailable}
              aria-label="Add or manage LevelImposter maps"
              className="ring-focus glass-2 flex items-center gap-1.5 rounded-lg px-2.5 py-1.5 text-[12.5px] font-semibold text-ink-dim transition-colors hover:text-ink disabled:opacity-50"
            >
              <MapTrifold size={14} weight="bold" /> Maps
            </button>
          )}

          {mod.source === "file" ? (
            <span className="w-28 truncate text-center text-[13px] text-ink-muted">Local DLL</span>
          ) : (
            <button type="button" disabled={unavailable} onClick={onPickRelease}
              aria-label={`Choose version and file for ${mod.name}; current version ${mod.version}${mod.update ? `; update available ${mod.update}` : ""}`}
              title={`${mod.version}${mod.asset ? ` · ${mod.asset}` : ""}${mod.update ? ` · Update to ${mod.update}` : ""}`}
              className="ring-focus glass flex h-9 w-[clamp(104px,11vw,156px)] min-w-0 items-center gap-1.5 rounded-lg px-2.5 font-mono text-[12.5px] text-ink-dim disabled:opacity-60">
              {mod.update && <ArrowUp size={14} className="shrink-0 text-accent" weight="bold" aria-hidden="true" />}
              <span className="flex-1 truncate text-left">{mod.version}</span>
              <CaretDown size={12} weight="bold" className="shrink-0 text-ink-faint" aria-hidden="true" />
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
                className="ring-focus grid h-8 w-8 shrink-0 place-items-center rounded-lg text-ink-faint transition-colors hover:bg-white/10 hover:text-[#ff8a8a] disabled:cursor-not-allowed disabled:opacity-50"
              >
                <TrashSimple size={16} aria-hidden="true" />
              </button>
            </>
          )}
        </div>
      </div>

      {confirmOpen &&
        createPortal(
          <div className="fixed inset-0 z-[70] grid place-items-center p-4">
            <button
              type="button"
              className="absolute inset-0 cursor-default bg-[rgba(6,4,18,0.62)]"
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
              className="glass-strong relative max-h-[calc(100dvh-2rem)] w-full max-w-md overflow-y-auto rounded-2xl p-6 text-left"
            >
              <h2 id={titleId} className="text-[18px] font-semibold text-ink">
                Remove this mod?
              </h2>
              <p id={descriptionId} className="mt-2 break-words text-[13px] text-ink-dim [overflow-wrap:anywhere]">
                Remove <strong className="font-semibold text-ink">{mod.name}</strong> from this profile? You can add it again later.
              </p>
              {removeError && (
                <p role="alert" className="mt-3 break-words text-[12.5px] text-[#ff9b9b] [overflow-wrap:anywhere]">
                  {removeError}
                </p>
              )}
              <div className="mt-5 flex flex-wrap justify-end gap-2">
                <button
                  type="button"
                  data-autofocus
                  onClick={closeConfirm}
                  disabled={removing}
                  className="ring-focus glass-2 rounded-xl px-4 py-2 text-[13px] font-semibold text-ink disabled:opacity-50"
                >
                  Cancel
                </button>
                <button
                  type="button"
                  onClick={() => void confirmRemoval()}
                  disabled={removing || busy}
                  className="ring-focus rounded-xl bg-[rgba(255,100,100,0.2)] px-4 py-2 text-[13px] font-semibold text-[#ffb0b0] hover:bg-[rgba(255,100,100,0.28)] disabled:cursor-not-allowed disabled:opacity-50"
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
