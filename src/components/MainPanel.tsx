import { useCallback, useEffect, useRef, useState } from "react";
import { AnimatePresence, motion, useReducedMotion } from "motion/react";
import { ArrowsClockwise, CaretDown, DotsThree, GameController, PencilSimple, Plus, ShareNetwork, Stack, TrashSimple, Warning } from "@phosphor-icons/react";
import { ModRow } from "./ModRow";
import { LaunchBar } from "./LaunchBar";
import type { GameInstance, GameStatus, Profile, Trust, UnmanagedPlugin } from "../lib/types";
import { useModalFocus } from "../lib/useModalFocus";
import { displayPath } from "../lib/displayPath";

import { isTou, isTouProvider, touBundleFiles } from "../lib/bundles";
import { ProfileMark } from "./ProfileMark";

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
    <section aria-label="Active profile" className="active-profile flex min-h-0 min-w-0 flex-1 flex-col overflow-hidden max-[720px]:overflow-visible">
      <header className="profile-header border-b border-white/10 px-[var(--gutter)] pt-5 pb-4">
        <div className="flex min-w-0 items-center gap-3 max-[520px]:flex-wrap">
          <ProfileMark color={profile.crewColor} size={52} />
          <div className="min-w-0 flex-1 max-[520px]:min-w-32">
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
              className="glass w-full max-w-[36rem] rounded-lg px-2 py-1 text-[24px] font-semibold text-ink focus:outline-none disabled:opacity-60"
            />
          ) : (
            <button
              type="button"
              disabled={busy}
              onClick={beginRename}
              aria-label={`Rename profile ${profile.name}`}
              title="Rename profile"
              className="ring-focus group flex max-w-full items-center gap-2 rounded-lg text-left text-[clamp(23px,2.5vw,31px)] tracking-[-0.025em] leading-tight font-semibold text-ink hover:text-white disabled:cursor-not-allowed disabled:opacity-60"
            >
              <span className="truncate">{profile.name}</span>
              <PencilSimple
                size={17}
                aria-hidden="true"
                className="shrink-0 text-ink-faint opacity-0 transition-opacity group-hover:opacity-100 group-focus-visible:opacity-100"
              />
            </button>
          )}
            <p className="mt-0.5 text-[13px] text-ink-muted">{enabled} of {userMods.length} mods enabled</p>
          </div>
          <button type="button" disabled={busy} onClick={props.onShare} className="ring-focus glass flex h-9 items-center gap-2 rounded-lg px-3 text-[13.5px] font-medium text-ink disabled:opacity-50">
            <ShareNetwork size={16} aria-hidden="true" /> Share lobby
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
            className="ring-focus glass grid h-9 w-9 shrink-0 place-items-center rounded-lg text-ink-dim transition-colors hover:text-ink disabled:cursor-not-allowed disabled:opacity-50"
          >
            <DotsThree size={18} weight="bold" />
          </button>
          <AnimatePresence>
            {menuOpen && (
              <motion.div
                initial={reduce ? false : { opacity: 0, y: -6, scale: 0.98 }}
                animate={{ opacity: 1, y: 0, scale: 1 }}
                exit={reduce ? { opacity: 0 } : { opacity: 0, y: -6, scale: 0.98 }}
                transition={{ duration: 0.14, ease: [0.16, 1, 0.3, 1] }}
                className="glass-strong absolute right-0 z-30 mt-2 w-44 origin-top-right rounded-xl p-1.5"
              >
                <button
                  type="button"
                  disabled={busy}
                  onClick={beginRename}
                  className="ring-focus flex w-full items-center gap-2 rounded-lg px-2.5 py-2 text-left text-[13px] text-ink-dim hover:bg-white/10 hover:text-ink disabled:cursor-not-allowed disabled:opacity-50"
                >
                  <PencilSimple size={15} /> Rename profile
                </button>
                <button type="button" disabled={busy} onClick={() => { setMenuOpen(false); props.onManageGameInstances(); }} className="ring-focus flex w-full items-center gap-2 rounded-lg px-2.5 py-2 text-left text-[13px] text-ink-dim hover:bg-white/10">
                  <GameController size={15} /> Game setup
                </button>
                <button
                  type="button"
                  disabled={editsBlocked}
                  onClick={() => {
                    setMenuOpen(false);
                    setDeleteOpen(true);
                  }}
                  className="ring-focus flex w-full items-center gap-2 rounded-lg px-2.5 py-2 text-left text-[13px] text-[#ff8a8a] hover:bg-[rgba(226,59,59,0.15)] disabled:cursor-not-allowed disabled:opacity-50"
                >
                  <TrashSimple size={15} /> Delete profile
                </button>
              </motion.div>
            )}
          </AnimatePresence>
        </div>
        </div>
        <div className="mt-4 flex min-w-0 flex-wrap items-center gap-x-3 gap-y-1.5">
          <label className="glass relative flex min-w-0 items-center gap-2 rounded-lg px-3 text-[13px] text-ink-dim">
            <GameController size={17} className="shrink-0 text-accent-2" aria-hidden="true" />
            <select
              aria-label="Original Among Us source for this profile"
              value={selectedGame?.id ?? ""}
              disabled={props.quickActionsBlocked || !!props.pendingModIds.size || !props.gameInstances.length}
              onChange={(event) => props.onSelectGameInstance(event.target.value)}
              aria-busy={props.gameInstancePending}
              className="ring-focus h-9 min-w-0 max-w-[clamp(180px,29vw,400px)] appearance-none truncate bg-transparent pr-5 font-medium"
              title={selectedGame ? `${selectedGame.name} · ${selectedGame.store} · ${selectedGame.arch} · ${selectedGame.runtime}` : "Choose an original game"}
            >
              {!selectedGame && <option value="" disabled>Choose original game</option>}
              {props.gameInstances.map((instance) => (
                <option key={instance.id} value={instance.id}>
                  {instance.name} · {instance.arch} · {instance.runtime}
                </option>
              ))}
            </select>
            <CaretDown size={12} weight="bold" className="pointer-events-none absolute right-3" aria-hidden="true" />
          </label>
          {selectedGame ? (
            <div className="min-w-32 flex-1 truncate text-[12.5px] text-ink-faint" title={displayPath(selectedGame.path)}>
              {props.gameInstancePending ? <span role="status">Saving game selection…</span> : (
                <><span className="text-ink-dim">{selectedGame.build ?? "Build unknown"}</span> · {displayPath(selectedGame.path)}</>
              )}
            </div>
          ) : <span className="text-[13px] text-ink-muted">Assign a game before installing mods.</span>}
        </div>
      </header>
      <div key={profile.id} className="scroll-region flex min-h-0 flex-1 flex-col overflow-y-auto px-[var(--gutter)] pb-5 max-[720px]:overflow-visible">
      {(props.unmanagedPlugins.length > 0 || props.unmanagedError) && (
        <button
          type="button"
          disabled={editsBlocked || props.unmanagedLoading}
          onClick={props.onReviewUnmanaged}
          className="ring-focus mt-3 flex min-w-0 items-center gap-3 rounded-2xl border border-[rgba(255,193,92,0.24)] bg-[rgba(255,193,92,0.075)] px-3.5 py-3 text-left transition-colors hover:bg-[rgba(255,193,92,0.11)] disabled:cursor-not-allowed disabled:opacity-60"
        >
          <Warning size={19} weight="fill" className="shrink-0 text-[#ffd9a8]" aria-hidden="true" />
          <span className="min-w-0 flex-1">
            <span className="block text-[13.5px] font-semibold text-[#ffe2b7]">
              {props.unmanagedError
                ? "Could not verify the game’s plugin folder"
                : `${props.unmanagedPlugins.length} extra ${props.unmanagedPlugins.length === 1 ? "plugin needs" : "plugins need"} review before launch`}
            </span>
            <span
              className="mt-0.5 block truncate text-[12px] text-[#d8c4aa]"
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
          <span className="shrink-0 text-[12.5px] font-semibold text-[#ffe2b7]">
            {props.unmanagedError ? "Retry" : "Review"}
          </span>
        </button>
      )}
        {props.refreshWarning && (
          <div role="status" className="mt-4 flex items-start gap-2 rounded-lg border border-amber-300/20 bg-amber-200/5 px-3 py-2 text-[13px] text-amber-100">
            <span className="min-w-0 flex-1 break-words [overflow-wrap:anywhere]">{props.refreshWarning}</span>
            <button type="button" disabled={busy} onClick={props.onCheckUpdates} className="ring-focus rounded px-2 font-semibold underline">Retry</button>
          </div>
        )}
        <div className="flex flex-wrap items-center gap-2 pt-5 pb-3">
          <h2 className="mr-auto text-[18px] font-semibold tracking-[-0.01em]">Mods</h2>
          {updates > 0 && (
            <button type="button" disabled={editsBlocked || !selectedGame} onClick={props.onReviewUpdates} className="ring-focus flex h-9 items-center gap-1.5 rounded-lg px-3 text-[13px] font-medium text-accent hover:bg-white/8 disabled:opacity-50">
              <ArrowsClockwise size={16} weight="bold" aria-hidden="true" /> Review {updates} update{updates === 1 ? "" : "s"}
            </button>
          )}
          <button type="button" disabled={editsBlocked || !selectedGame} onClick={props.onAddMod} className="ring-focus flex h-9 items-center gap-1.5 rounded-lg border border-[#ae99ff]/35 bg-[#9f84ff]/15 px-3.5 text-[14px] font-semibold text-[#e2daff] hover:bg-[#9f84ff]/25 disabled:opacity-50">
            <Plus size={16} weight="bold" aria-hidden="true" /> Add mod
          </button>
        </div>
        {!userMods.length && (
          <div className="grid flex-1 place-items-center py-5 text-center">
            <div className="max-w-sm">
              <Stack size={34} className="mx-auto text-accent" aria-hidden="true" />
              <h3 className="mt-3 text-[18px] font-medium">No mods in this profile yet</h3>
              <p className="mt-1 text-sm text-ink-muted">{selectedGame ? "Add a mod from the catalog or a file. Join lobby creates a separate profile from a friend’s code." : "Choose your game folder to get started. Perfect Sync leaves the original files alone."}</p>
            </div>
          </div>
        )}
        {!!userMods.length && (
          <div className="mod-list rounded-xl border border-white/10">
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
          <details className="mt-3 text-[13px] text-ink-muted">
            <summary className="ring-focus w-fit cursor-pointer rounded py-2 font-medium hover:text-ink">Loader and dependencies</summary>
            <ul className="divide-y divide-white/8 rounded-lg border border-white/8 px-4">
              {supplied.map((mod) => (
                <li key={mod.packageId} className="flex items-baseline justify-between gap-3 py-2">
                  <span className="min-w-0 break-words">{mod.name} · {mod.tags.includes("loader") ? "Loader" : "Dependency"}{!mod.enabled && " · Disabled"}</span>
                  <span className="truncate font-mono text-[12px]">{mod.version}</span>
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
            className="fixed inset-0 z-[60] grid place-items-center bg-[rgba(6,4,18,0.68)] p-6"
            style={{ backdropFilter: "blur(2px)" }}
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
              className="glass-strong relative max-h-[calc(100dvh-3rem)] w-[420px] max-w-full overflow-y-auto rounded-3xl p-6"
            >
              <h2 id="delete-profile-title" className="text-[18px] font-semibold text-ink">
                Delete profile?
              </h2>
              <p id="delete-profile-description" className="mt-2 break-words text-[13.5px] leading-relaxed text-ink-dim">
                Delete “<strong className="font-semibold text-ink">{profile.name}</strong>” and its saved mod selection? This cannot be undone. Other profiles and the original game stay in place.
              </p>
              {deleteError && <p role="alert" className="mt-3 text-sm text-red-200 [overflow-wrap:anywhere]">{deleteError}</p>}
              <div className="mt-5 flex justify-end gap-2.5">
                <button
                  type="button"
                  data-autofocus
                  disabled={deleting}
                  onClick={closeDelete}
                  className="ring-focus glass rounded-xl px-4 py-2.5 text-[13.5px] text-ink disabled:cursor-not-allowed disabled:opacity-50"
                >
                  Cancel
                </button>
                <button
                  type="button"
                  disabled={deleting || busy}
                  onClick={() => void confirmDelete()}
                  className="ring-focus rounded-xl bg-[#e23b3b] px-4 py-2.5 text-[13.5px] font-semibold text-white hover:bg-[#ef5151] disabled:cursor-not-allowed disabled:opacity-50"
                >
                  {deleting ? "Deleting…" : "Delete profile"}
                </button>
              </div>
            </motion.div>
          </motion.div>
        )}
      </AnimatePresence>
    </section>
  );
}

