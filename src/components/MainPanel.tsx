import { useCallback, useEffect, useRef, useState } from "react";
import { runtimeName } from "../lib/gamePath";
import { AnimatePresence, motion, useReducedMotion } from "motion/react";
import { ArrowsClockwise, CaretDown, DotsThree, GameController, PencilSimple, Plus, ShareNetwork, Stack, TrashSimple, Warning } from "@phosphor-icons/react";
import { ModRow } from "./ModRow";
import { LaunchBar } from "./LaunchBar";
import type { GameInstance, GameStatus, Profile, Trust, UnmanagedPlugin } from "../lib/types";
import { useModalFocus } from "../lib/useModalFocus";
import { displayPath } from "../lib/displayPath";

import { isTou, isTouProvider, touBundleFiles } from "../lib/bundles";

interface MainPanelProps {
  profile: Profile;
  game: GameStatus;
  gameInstances: GameInstance[];
  busy: boolean;
  quickActionsBlocked: boolean;
  gameInstancePending: boolean;
  pendingModIds: ReadonlySet<string>;
  sessionError?: string;
  refreshWarning: string | null;
  onCheckUpdates: () => void;
  onCheckSession: () => void;
  onVanilla: () => void;
  unmanagedPlugins: readonly UnmanagedPlugin[];
  unmanagedLoading: boolean;
  unmanagedError: string | null;
  onToggle: (modId: string) => void;
  onRemove: (modId: string) => Promise<void>;
  onPickRelease: (modId: string) => void;
  onShare: () => void;
  onReviewUpdates: () => void;
  onRename: (name: string) => void;
  onDelete: () => Promise<void>;
  onLaunch: () => void;
  onStop: () => void;
  onAddMod: () => void;
  onSetup: () => void;
  onSelectGameInstance: (id: string) => void;
  onBrowseMaps: () => void;
  onManageGameInstances: () => void;
  onReviewUnmanaged: () => void;
  trustOf: (id: string) => Trust;
}

export function MainPanel(props: MainPanelProps) {
  const { profile, game, busy } = props;
  const reduce = useReducedMotion();
  const selectedGame = props.gameInstances.find((instance) => instance.id === profile.gameInstanceId);
  const town = profile.mods.find((mod) => mod.enabled && isTou(mod.packageId));
  const visible = profile.mods.filter((mod) => !town || !isTouProvider(mod.packageId));
  const userMods = visible.filter((mod) => !mod.managed);
  const supplied = visible.filter((mod) => mod.managed);
  const updates = userMods.filter((mod) => mod.update).length;
  const enabled = userMods.filter((mod) => mod.enabled).length;
  const editsBlocked = busy || (!!selectedGame && game !== "stopped");
  const [deleteError, setDeleteError] = useState<string | null>(null);

  const [menuOpen, setMenuOpen] = useState(false);
  const [renaming, setRenaming] = useState(false);
  const [draft, setDraft] = useState(profile.name);
  const menuRef = useRef<HTMLDivElement>(null);
  const [deleteOpen, setDeleteOpen] = useState(false);
  const [deleting, setDeleting] = useState(false);
  const deletePendingRef = useRef(false);
  const deleteDialogRef = useRef<HTMLDivElement>(null);

  useEffect(() => {
    setDeleteError(null);
    setDraft(profile.name.slice(0, 80));
    setRenaming(false);
    setMenuOpen(false);
    setDeleteOpen(false);
    setDeleting(false);
    deletePendingRef.current = false;
  }, [profile.id, profile.name]);

  useEffect(() => {
    if (!menuOpen) return;
    const onDoc = (e: MouseEvent) => {
      if (menuRef.current && !menuRef.current.contains(e.target as Node)) setMenuOpen(false);
    };
    document.addEventListener("mousedown", onDoc);
    return () => document.removeEventListener("mousedown", onDoc);
  }, [menuOpen]);

  useEffect(() => {
    if (!busy) return;
    setMenuOpen(false);
    setRenaming(false);
  }, [busy]);

  const closeDelete = useCallback(() => {
    if (!deletePendingRef.current) setDeleteOpen(false);
  }, []);

  useModalFocus(deleteOpen, deleteDialogRef, closeDelete);

  const beginRename = () => {
    if (busy) return;
    setMenuOpen(false);
    setDraft(profile.name.slice(0, 80));
    setRenaming(true);
  };

  const commitRename = () => {
    const name = draft.trim().slice(0, 80);
    setRenaming(false);
    if (!busy && name && name !== profile.name) props.onRename(name);
  };

  const confirmDelete = async () => {
    if (busy || deletePendingRef.current) return;
    deletePendingRef.current = true;
    setDeleting(true);
    try {
      await props.onDelete();
      setDeleteOpen(false);
    } catch (error) {
      setDeleteError(error instanceof Error ? error.message : String(error));
    } finally {
      deletePendingRef.current = false;
      setDeleting(false);
    }
  };

  return (
    <main aria-label="Active profile" className="active-profile -my-1 flex min-h-0 min-w-0 flex-1 flex-col overflow-hidden py-1 max-[720px]:overflow-visible">
      <header className="flex min-h-10 min-w-0 shrink-0 flex-wrap items-center gap-2.5 max-[720px]:mt-4">
        <div className="min-w-0 flex-1 max-[520px]:basis-full">
          {renaming ? (
            <input
              value={draft}
              maxLength={80}
              disabled={busy}
              autoFocus
              onChange={(e) => setDraft(e.target.value.slice(0, 80))}
              onKeyDown={(e) => {
                if (e.key === "Enter") commitRename();
                if (e.key === "Escape") { e.preventDefault(); setRenaming(false); }
              }}
              onBlur={commitRename}
              aria-label="Profile name"
              className="control h-10 w-full max-w-[36rem] px-2 text-[26px] leading-8 font-bold tracking-[-0.02em] disabled:opacity-60"
            />
          ) : (
            <button
              type="button"
              disabled={busy}
              onClick={beginRename}
              aria-label={`Rename profile ${profile.name}`}
              title={`Rename profile ${profile.name}`}
              className="ring-focus group flex h-10 max-w-full items-center gap-2.5 rounded text-left text-[26px] leading-8 font-bold tracking-[-0.02em] disabled:opacity-60"
            >
              <span className="truncate">{profile.name}</span>
              <PencilSimple
                size={17}
                aria-hidden="true"
                className="shrink-0 text-ink-muted group-hover:text-ink"
              />
            </button>
          )}
        </div>
        <button type="button" disabled={busy} onClick={props.onShare} className="ring-focus control flex h-10 items-center gap-2 px-3.5 text-[16px] font-semibold disabled:opacity-50">
          <ShareNetwork size={19} aria-hidden="true" /> Share lobby
        </button>
        <div className="relative" ref={menuRef}
          onKeyDown={(event) => {
            if (event.key === "Escape" && menuOpen) {
              event.preventDefault();
              setMenuOpen(false);
              menuRef.current?.querySelector("button")?.focus();
            }
          }}
          onBlur={(event) => { if (!event.currentTarget.contains(event.relatedTarget)) setMenuOpen(false); }}
        >
          <button
            type="button"
            aria-label="More profile actions"
            aria-expanded={menuOpen}
            disabled={busy}
            onClick={() => setMenuOpen((o) => !o)}
            className="ring-focus control grid size-10 shrink-0 place-items-center disabled:opacity-50"
          >
            <DotsThree size={23} weight="bold" />
          </button>
          <AnimatePresence>
            {menuOpen && (
              <motion.div
                initial={reduce ? false : { opacity: 0, y: -6, scale: 0.98 }}
                animate={{ opacity: 1, y: 0, scale: 1 }}
                exit={reduce ? { opacity: 0 } : { opacity: 0, y: -6, scale: 0.98 }}
                transition={{ duration: 0.14, ease: [0.16, 1, 0.3, 1] }}
                className="panel absolute right-0 z-30 mt-2 w-52 origin-top-right p-1.5 text-[16px]"
              >
                <button
                  type="button"
                  disabled={busy}
                  onClick={beginRename}
                  className="ring-focus flex w-full items-center gap-2.5 rounded-lg px-3 py-2.5 text-left hover:bg-control disabled:opacity-50"
                >
                  <PencilSimple size={15} /> Rename profile
                </button>
                <button type="button" disabled={busy} onClick={() => { setMenuOpen(false); props.onManageGameInstances(); }} className="ring-focus flex w-full items-center gap-2.5 rounded-lg px-3 py-2.5 text-left hover:bg-control">
                  <GameController size={15} /> Game setup
                </button>
                <button
                  type="button"
                  disabled={editsBlocked}
                  onClick={() => {
                    setMenuOpen(false);
                    menuRef.current?.querySelector("button")?.focus();
                    setDeleteOpen(true);
                  }}
                  className="ring-focus flex w-full items-center gap-2.5 rounded-lg px-3 py-2.5 text-left text-danger hover:bg-danger/10 disabled:opacity-50"
                >
                  <TrashSimple size={15} /> Delete profile
                </button>
              </motion.div>
            )}
          </AnimatePresence>
        </div>
      </header>
      <div key={profile.id} className="scroll-region -mr-4 -ml-1 flex flex-1 flex-col overflow-y-auto pt-4 pr-4 pb-2 pl-1 max-[720px]:overflow-visible">
        <div className="group-surface group-row flex min-h-[76px] shrink-0 flex-wrap items-center justify-between gap-x-5 gap-y-3 py-3">
          <div className="flex min-w-[min(14rem,100%)] flex-1 items-center gap-3.5 max-[610px]:basis-full">
            <GameController size={27} className="shrink-0 text-ink-dim" aria-hidden="true" />
            <div className="min-w-0">
              <h2 className="flex flex-wrap items-center gap-x-2 text-[17px] leading-6 font-bold">
                Among Us
                {selectedGame?.build && <span className="text-[14px] font-normal tracking-normal wrap-anywhere text-ink-muted">{selectedGame.build}</span>}
              </h2>
              {selectedGame ? (
                <p className="mt-1 truncate text-[14px] leading-5 text-ink-muted" title={displayPath(selectedGame.path)}>
                  {props.gameInstancePending ? <span role="status">Saving game selection…</span> : displayPath(selectedGame.path)}
                </p>
              ) : <p className="mt-1 text-[14px] leading-5 text-ink-muted">Assign a game before installing mods.</p>}
            </div>
          </div>
          <label className="control relative flex min-w-[min(204px,100%)] max-w-full items-center text-[15px] max-[610px]:w-full">
            <select
              aria-label="Original Among Us source for this profile"
              value={selectedGame?.id ?? ""}
              disabled={props.quickActionsBlocked || !!props.pendingModIds.size || !props.gameInstances.length}
              onChange={(event) => props.onSelectGameInstance(event.target.value)}
              aria-busy={props.gameInstancePending}
              className="ring-focus h-10 min-w-0 max-w-[clamp(204px,29vw,400px)] flex-auto appearance-none truncate rounded-lg bg-transparent pr-9 pl-3 font-semibold disabled:opacity-60 max-[610px]:max-w-full"
              title={selectedGame ? `${selectedGame.name} · ${selectedGame.store} · ${selectedGame.arch} · ${runtimeName(selectedGame.runtime)}` : "Choose an original game"}
            >
              {!selectedGame && <option value="" disabled>Choose original game</option>}
              {props.gameInstances.map((instance) => (
                <option key={instance.id} value={instance.id}>
                  {instance.name} · {instance.arch} · {runtimeName(instance.runtime)}
                </option>
              ))}
            </select>
            <CaretDown size={12} weight="bold" className="pointer-events-none absolute right-3" aria-hidden="true" />
          </label>
        </div>
      {(props.unmanagedPlugins.length > 0 || props.unmanagedError) && (
        <button
          type="button"
          disabled={editsBlocked || props.unmanagedLoading}
          onClick={props.onReviewUnmanaged}
          className="ring-focus mt-3 flex min-w-0 shrink-0 items-center gap-3 rounded-lg border border-warning/40 bg-warning/5 px-3.5 py-3 text-left hover:bg-warning/10 disabled:opacity-60"
        >
          <Warning size={21} className="shrink-0 text-warning" aria-hidden="true" />
          <span className="min-w-0 flex-1">
            <span className="block text-[16px] font-semibold text-warning">
              {props.unmanagedError
                ? "Could not verify the game’s plugin folder"
                : `${props.unmanagedPlugins.length} extra ${props.unmanagedPlugins.length === 1 ? "plugin needs" : "plugins need"} review before launch`}
            </span>
            <span
              className="mt-0.5 block truncate text-[14px] text-ink-dim"
              title={props.unmanagedError ?? props.unmanagedPlugins.map((plugin) => plugin.path).join(", ")}
            >
              {props.unmanagedError ?? (
                <>
                  {props.unmanagedPlugins.slice(0, 3).map((plugin) => plugin.name).join(", ")}
                  {props.unmanagedPlugins.length > 3 ? ` and ${props.unmanagedPlugins.length - 3} more` : ""}
                </>
              )}
            </span>
          </span>
          <span className="shrink-0 text-[15px] font-semibold text-warning">
            {props.unmanagedError ? "Retry" : "Review"}
          </span>
        </button>
      )}
        {props.refreshWarning && (
          <div role="status" className="mt-4 flex shrink-0 items-center gap-2 rounded-lg border border-warning/40 bg-warning/5 px-3 py-2 text-[15px] text-warning">
            <span className="min-w-0 flex-1 break-words [overflow-wrap:anywhere]">{props.refreshWarning}</span>
            <button type="button" disabled={busy} onClick={props.onCheckUpdates} className="ring-focus rounded px-2 font-semibold underline">Retry</button>
          </div>
        )}
        <div className="section-heading mt-6 shrink-0">
          <h2>Mods</h2>
          <span className="text-[15px] text-ink-muted">{enabled} of {userMods.length} enabled</span>
          <div className="ml-auto flex flex-wrap items-center justify-end gap-2">
            {updates > 0 && (
              <button type="button" disabled={editsBlocked || !selectedGame} onClick={props.onReviewUpdates} className="ring-focus flex min-h-10 items-center gap-2 rounded-lg px-3 text-[15px] font-medium text-ink-dim enabled:hover:bg-control enabled:hover:text-ink disabled:opacity-50">
                <ArrowsClockwise size={18} aria-hidden="true" /> Review {updates} update{updates === 1 ? "" : "s"}
              </button>
            )}
            <button type="button" disabled={editsBlocked || !selectedGame} onClick={props.onAddMod} className="ring-focus control flex h-10 items-center gap-2 px-4 text-[16px] font-semibold disabled:opacity-50">
              <Plus size={18} weight="bold" aria-hidden="true" /> Add mod
            </button>
          </div>
        </div>
        {!userMods.length && (
          <div className="grid shrink-0 grow place-items-center py-8 text-center">
            <div className="max-w-sm">
              <Stack size={34} className="mx-auto text-accent" aria-hidden="true" />
              <h3 className="mt-3 text-[18px] font-medium">No mods in this profile yet</h3>
              <p className="mt-1 text-ink-muted">{selectedGame ? "Choose Add mod to install from the catalog, GitHub or a local file." : "Choose your game folder to get started. Perfect Sync leaves the original files alone."}</p>
            </div>
          </div>
        )}
        {!!userMods.length && (
          <div className="mod-list group-surface shrink-0">
            {userMods.map((mod) => (
              <ModRow
                key={mod.packageId}
                mod={mod}
                trust={mod.source === "file" ? "flagged" : props.trustOf(mod.repo ?? mod.packageId)}
                busy={editsBlocked || !selectedGame}
                toggleBlocked={props.quickActionsBlocked || props.gameInstancePending || !selectedGame}
                togglePending={props.pendingModIds.has(mod.packageId)}
                onToggle={() => props.onToggle(mod.packageId)}
                onRemove={() => props.onRemove(mod.packageId)}
                onPickRelease={() => props.onPickRelease(mod.packageId)}
                onBrowseMaps={mod.packageId.toLowerCase() === "digiworm0/levelimposter" ? props.onBrowseMaps : undefined}
              />
            ))}
          </div>
        )}
        {(supplied.length > 0 || town) && (
          <details className="group mt-2 shrink-0 text-[15px] text-ink-muted">
            <summary className="ring-focus flex min-h-10 w-fit max-w-full list-none items-center gap-1.5 rounded-lg px-3 font-medium hover:bg-row hover:text-ink">
              <CaretDown size={14} weight="bold" className="shrink-0 -rotate-90 group-open:rotate-0" aria-hidden="true" />
              Loader and dependencies
            </summary>
            <ul className="group-disclosure mx-4 text-[14px]">
              {supplied.map((mod) => (
                <li key={mod.packageId} className="flex items-baseline justify-between gap-3 py-2">
                  <span className="min-w-0 wrap-anywhere">{mod.name} · {mod.tags.includes("loader") ? "Loader" : "Dependency"}{!mod.enabled && " · Disabled"}</span>
                  <span className="max-w-1/2 wrap-anywhere text-right font-mono text-[13px]">{mod.version}</span>
                </li>
              ))}
              {town && <li className="py-2 [overflow-wrap:anywhere]">Included with {town.name}: {touBundleFiles(town.version).slice(1).join(", ")}</li>}
            </ul>
          </details>
        )}
      </div>
      <LaunchBar
        profileName={profile.name}
        game={game}
        error={props.sessionError}
        assigned={!!selectedGame}
        busy={busy}
        onLaunch={props.onLaunch}
        onVanilla={props.onVanilla}
        onCheck={props.onCheckSession}
        onAssign={props.onManageGameInstances}
        onStop={props.onStop}
        onSetup={props.onSetup}
      />

      <AnimatePresence>
        {deleteOpen && (
          <motion.div
            className="fixed inset-0 z-[60] grid grid-cols-1 place-items-center bg-black/60 p-4"
            initial={{ opacity: 0 }}
            animate={{ opacity: 1 }}
            exit={{ opacity: 0 }}
            transition={{ duration: 0.16 }}
            onMouseDown={(event) => {
              if (event.target === event.currentTarget) closeDelete();
            }}
          >
            <motion.div
              ref={deleteDialogRef}
              role="alertdialog"
              aria-modal="true"
              aria-labelledby="delete-profile-title"
              aria-describedby="delete-profile-description"
              aria-busy={deleting}
              tabIndex={-1}
              initial={reduce ? { opacity: 0 } : { opacity: 0, y: 10, scale: 0.97 }}
              animate={{ opacity: 1, y: 0, scale: 1 }}
              exit={reduce ? { opacity: 0 } : { opacity: 0, y: 6, scale: 0.98 }}
              transition={{ duration: 0.18, ease: [0.16, 1, 0.3, 1] }}
              className="panel relative max-h-[calc(100dvh-3rem)] w-[460px] max-w-full overflow-y-auto p-6"
            >
              <h2 id="delete-profile-title" className="text-[22px] font-bold">
                Delete profile?
              </h2>
              <p id="delete-profile-description" className="mt-2 wrap-anywhere text-ink-dim">
                Delete “<strong className="font-semibold text-ink">{profile.name}</strong>” and its saved mod selection? This cannot be undone. Other profiles and the original game stay in place.
              </p>
              {deleteError && <p role="alert" className="mt-3 text-sm text-red-200 [overflow-wrap:anywhere]">{deleteError}</p>}
              <div className="mt-5 flex justify-end gap-2.5">
                <button
                  type="button"
                  data-autofocus
                  disabled={deleting}
                  onClick={closeDelete}
                  className="ring-focus control px-4 py-2 font-semibold disabled:opacity-50"
                >
                  Cancel
                </button>
                <button
                  type="button"
                  disabled={deleting || busy}
                  onClick={() => void confirmDelete()}
                  className="ring-focus rounded-lg bg-danger px-4 py-2 font-bold text-on-accent hover:bg-red-200 disabled:opacity-50"
                >
                  {deleting ? "Deleting…" : "Delete profile"}
                </button>
              </div>
            </motion.div>
          </motion.div>
        )}
      </AnimatePresence>
    </main>
  );
}

