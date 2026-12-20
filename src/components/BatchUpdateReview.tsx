import { useRef, useState } from "react";
import { motion, useReducedMotion } from "motion/react";
import { ArrowsClockwise, X } from "@phosphor-icons/react";
import { fileTrust, isTou, satisfiesRequirement, touBundleFiles } from "../lib/bundles";
import type { CatalogItem, Profile, ProfileMod } from "../lib/types";
import { useModalFocus } from "../lib/useModalFocus";
import { TrustBadge } from "./TrustBadge";

interface BatchUpdateReviewProps {
  open: boolean;
  profile: Profile;
  catalog: CatalogItem[];
  busy: boolean;
  onClose: () => void;
  onApply: (packageIds: string[]) => void | Promise<void>;
  onPickRelease?: (mod: ProfileMod) => void;
}

export function BatchUpdateReview(props: BatchUpdateReviewProps) {
  if (!props.open) return null;
  const scope = JSON.stringify([props.profile.id, props.profile.gameInstanceId]);
  return <UpdateReview key={scope} {...props} />;
}

function UpdateReview({ profile, catalog, busy, onClose, onApply, onPickRelease }: BatchUpdateReviewProps) {
  const reduce = useReducedMotion();
  const modalRef = useRef<HTMLDivElement>(null);
  const [pending, setPending] = useState(false);
  const [error, setError] = useState("");
  const locked = busy || pending;
  const close = () => {
    if (!locked) onClose();
  };
  useModalFocus(true, modalRef, close);

  const byRepo = new Map(catalog.map((entry) => [entry.repo.toLowerCase(), entry]));
  const updates = profile.mods.filter((mod) => !mod.managed && mod.update).map((mod) => {
    const repo = mod.repo ?? mod.packageId;
    const entry = byRepo.get(repo.toLowerCase());
    const trust = entry?.trust === "flagged" || !entry ? "flagged" : fileTrust(repo, mod.updateAsset);
    const key = JSON.stringify([mod.packageId, repo, mod.version, mod.asset, mod.enabled, mod.update, mod.updateAsset, trust]);
    return { mod, repo, entry, trust, key };
  });
  const [selection, setSelection] = useState(() => {
    const initial = new Map<string, boolean>();
    for (const { mod, trust, key } of updates) {
      if (mod.updateAsset && trust !== "flagged") initial.set(key, true);
    }
    return initial;
  });
  const chosen = updates.filter(({ key }) => selection.has(key));
  if (chosen.length !== selection.size) {
    setSelection(new Map(chosen.map(({ key }) => [key, selection.get(key) === true])));
  }
  const needsApproval = chosen.some(({ key }) => !selection.get(key));
  const conflicts = new Map<string, string>();
  const owners = new Map<string, string>();
  const enabled = new Set<string>();
  for (const mod of profile.mods) {
    if (mod.enabled) enabled.add((mod.repo ?? mod.packageId).toLowerCase());
  }
  for (const { mod, key, repo } of chosen) {
    enabled.add(repo.toLowerCase());
    const file = mod.updateAsset?.toLowerCase();
    if (!file?.endsWith(".dll")) continue;
    const owner = owners.get(file) ?? profile.mods.find((other) => other !== mod && other.file?.toLowerCase() === file)?.name;
    if (owner) conflicts.set(key, `${owner} also uses ${mod.updateAsset}. Deselect this update to continue.`);
    owners.set(file, mod.name);
  }
  const canApply = !locked && chosen.length > 0 && chosen.length <= 64 && !needsApproval && !conflicts.size;

  const apply = async () => {
    if (!canApply) return;
    setError("");
    setPending(true);
    try {
      await onApply(chosen.map(({ mod }) => mod.packageId));
    } catch (reason: unknown) {
      setError(reason instanceof Error ? reason.message : String(reason));
    } finally {
      setPending(false);
    }
  };

  return (
    <motion.div
      className="fixed inset-0 z-[55] grid grid-cols-1 place-items-center bg-black/60 p-4"
      initial={reduce ? false : { opacity: 0 }}
      animate={{ opacity: 1 }}
      transition={{ duration: 0.16 }}
      onMouseDown={(event) => {
        if (event.target === event.currentTarget) close();
      }}
    >
      <div
        ref={modalRef}
        role="dialog"
        aria-modal="true"
        aria-labelledby="update-review-title"
        aria-describedby="update-review-description"
        aria-busy={locked}
        tabIndex={-1}
        className="panel flex max-h-[calc(100dvh-2rem)] w-[820px] min-w-0 max-w-full flex-col overflow-y-auto text-[15px] wrap-anywhere"
      >
        <header className="mx-5 flex shrink-0 items-center gap-3 border-b border-line py-4">
          <ArrowsClockwise size={24} className="shrink-0" aria-hidden="true" />
          <h2 id="update-review-title" className="flex-1 text-[23px] leading-tight font-bold">Review updates</h2>
          <button type="button" onClick={close} disabled={locked} aria-label="Close update review" className="ring-focus grid size-9 shrink-0 place-items-center rounded-md text-ink-dim hover:bg-control hover:text-ink disabled:opacity-45">
            <X size={22} aria-hidden="true" />
          </button>
        </header>
        <div className="scroll-region min-h-0 overflow-y-auto px-5 [@media(max-height:440px)]:shrink-0">
          <div className="space-y-1.5 border-b border-line py-4 text-ink-dim">
            <p id="update-review-description">
              Apply the selected versions to <strong className="text-ink"><bdi>{profile.name}</bdi></strong>.
            </p>
            {updates.length > 0 && (
              <p className="text-sm">
                Mods run code on your computer. Catalog labels describe the source, not a safety check of the files. Perfect Sync adds the BepInEx loader if needed.
              </p>
            )}
          </div>
          {updates.length === 0 ? (
            <p role="status" className="py-5 text-ink-muted">No updates are available for review. Close this window to return to the profile.</p>
          ) : (
            <ul className="divide-y divide-line" aria-label="Available updates">
                {updates.map(({ mod, repo, key, trust, entry }) => {
                  const checked = selection.has(key);
                  const bundled = isTou(repo) && mod.update ? touBundleFiles(mod.update) : entry?.included;
                  const requirements = catalog.filter((owner) =>
                    owner.dependencyVersions?.[entry?.id ?? mod.packageId] && enabled.has(owner.repo.toLowerCase()),
                  );
                  return (
                    <li key={key} className="space-y-3 py-4">
                      <label className={`flex items-center gap-4 ${mod.updateAsset ? "cursor-pointer" : ""}`}>
                        <input
                          type="checkbox"
                          className="ring-focus order-last size-5 shrink-0 accent-accent"
                          disabled={locked || !mod.updateAsset}
                          checked={checked}
                          onChange={(event) => {
                            const next = new Map(selection);
                            if (event.target.checked) next.set(key, trust !== "flagged");
                            else next.delete(key);
                            setSelection(next);
                            setError("");
                          }}
                        />
                        <span className="min-w-0 flex-1 space-y-2">
                          <span className="grid items-start gap-x-5 gap-y-3 md:grid-cols-[minmax(0,1fr)_minmax(0,1.6fr)]">
                            <span>
                              <span className="flex flex-wrap items-center gap-x-2 gap-y-1">
                                <strong className="text-lg leading-tight"><bdi>{mod.name}</bdi></strong>
                                <TrustBadge trust={trust} />
                              </span>
                              <bdi className="mt-1 block font-mono text-[13px] text-ink-muted">{repo}</bdi>
                            </span>
                            <span className="grid grid-cols-[minmax(0,1fr)_auto_minmax(0,1fr)] items-start gap-x-3 font-mono text-[13px]">
                              <span className="text-ink-muted">
                                <span className="sr-only">Installed: </span>
                                <bdi className="block text-sm">{mod.version}</bdi>
                                <bdi className="mt-1 block">{mod.asset ?? mod.file}</bdi>
                                {mod.file && mod.asset && mod.file !== mod.asset && <span className="mt-1 block">DLL: <bdi>{mod.file}</bdi></span>}
                              </span>
                              <span aria-hidden="true" className="font-sans text-base text-ink-muted">→</span>
                              <span>
                                <span className="sr-only">Update to: </span>
                                <bdi className="block text-sm font-bold">{mod.update}</bdi>
                                <bdi className="mt-1 block">{mod.updateAsset}</bdi>
                              </span>
                            </span>
                          </span>
                          {!!bundled?.length && (
                            <span className="block text-sm text-ink-dim">
                              {isTou(repo) ? "Bundle includes the server config, cosmetics and " : "Included in this update: "}{bundled.join(", ")}
                            </span>
                          )}
                          {requirements.map((owner) => {
                            const requirement = owner.dependencyVersions?.[entry?.id ?? mod.packageId];
                            return requirement && mod.update && !satisfiesRequirement(mod.update, requirement) && (
                              <span key={owner.id} className="block text-sm text-warning">
                                Conflict: {owner.name} needs {mod.name} {requirement}. This update may stop it from working.
                              </span>
                            );
                          })}
                          {conflicts.has(key) && <span className="block text-sm text-danger">{conflicts.get(key)}</span>}
                          {!!entry?.dependencies?.length && (
                            <span className="block text-sm text-ink-dim">
                              Requires {entry.dependencies.map((id) => {
                                const name = catalog.find((dependency) => dependency.id === id)?.name ?? id;
                                const requirement = entry.dependencyVersions?.[id];
                                return requirement ? `${name} ${requirement}` : name;
                              }).join(", ")}.
                            </span>
                          )}
                          {!mod.enabled && <span className="block text-sm text-warning">This mod is off. Updating turns it on.</span>}
                        </span>
                      </label>
                      {checked && trust === "flagged" && (
                        <label className="flex min-h-9 cursor-pointer items-center justify-between gap-4 text-warning">
                          <span>I trust <bdi>{repo}</bdi> and allow this unverified file to run code on my computer: <bdi className="font-mono text-[13px]">{mod.update} / {mod.updateAsset}</bdi>.</span>
                          <input
                            type="checkbox"
                            disabled={locked}
                            checked={selection.get(key) === true}
                            onChange={(event) => setSelection(new Map(selection).set(key, event.target.checked))}
                            className="ring-focus size-5 shrink-0 accent-accent"
                          />
                        </label>
                      )}
                      {!mod.updateAsset && (
                        <div className="flex flex-wrap items-center justify-end gap-3">
                          <p className="mr-auto text-sm text-warning">The update file isn't confirmed. Choose the release manually.</p>
                          {onPickRelease && (
                            <button type="button" disabled={locked} onClick={() => onPickRelease(mod)} className="ring-focus control min-h-9 px-4 py-2 font-semibold disabled:opacity-45">
                              Choose release<span className="sr-only"> for {mod.name}</span>
                            </button>
                          )}
                        </div>
                      )}
                    </li>
                  );
                })}
            </ul>
          )}
        </div>
        <footer className="mx-5 shrink-0 border-t border-line py-4">
          {(error || chosen.length > 64) && (
            <p role="alert" tabIndex={0} className="ring-focus scroll-region mb-2 max-h-20 overflow-y-auto text-sm text-danger">
              {error || "Select at most 64 updates at a time."}
            </p>
          )}
          <div className="flex flex-wrap items-center justify-end gap-2">
            <p className="mr-auto text-sm text-ink-dim max-sm:w-full" aria-live="polite">
              {chosen.length} of {updates.length} selected{conflicts.size ? " · Resolve file conflicts" : needsApproval && " · Confirm unverified files"}
            </p>
            <button type="button" onClick={close} disabled={locked} className="ring-focus control min-h-9 px-4 py-2 font-medium disabled:opacity-45">
              Cancel
            </button>
            <button type="button" onClick={() => void apply()} disabled={!canApply} className="ring-focus primary min-h-9 px-4 py-2 font-bold disabled:cursor-not-allowed disabled:opacity-45">
              {pending ? "Applying updates…" : `Apply ${chosen.length} update${chosen.length === 1 ? "" : "s"}`}
            </button>
          </div>
        </footer>
      </div>
    </motion.div>
  );
}
