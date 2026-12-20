import { useEffect, useRef, useState } from "react";
import { motion, useReducedMotion } from "motion/react";
import { ArrowLeft, DownloadSimple, X } from "@phosphor-icons/react";
import { listInstallOptions } from "../lib/bridge";
import { fileTrust, isTou, parseStableVersion, satisfiesRequirement, touBundleFiles } from "../lib/bundles";
import type { CatalogItem, ModInstallOption, ModInstallSelection, ProfileMod } from "../lib/types";
import { useModalFocus } from "../lib/useModalFocus";
import { TrustBadge } from "./TrustBadge";

interface BatchInstallReviewProps {
  open: boolean;
  profileId: string;
  profileName: string;
  items: CatalogItem[];
  catalog: CatalogItem[];
  installedMods: ProfileMod[];
  busy: boolean;
  onBack: () => void;
  onClose: () => void;
  onInstall: (selections: ModInstallSelection[]) => Promise<void>;
}

interface OptionState {
  options: ModInstallOption[];
  chosen?: ModInstallOption;
  approved?: boolean;
  loading?: boolean;
  fullyLoaded?: boolean;
  error?: string;
}

interface ReviewRow {
  item: CatalogItem;
  managed: boolean;
  installed?: ProfileMod;
  requiredBy: string[];
  requirements: string[];
  existingRequirements: { name: string; version: string }[];
}


function directRequirement(owner: CatalogItem, dependencyId: string): string | undefined {
  const versions = owner.dependencyVersions;
  if (!versions) return;
  return versions[dependencyId] ?? Object.entries(versions).find(
    ([id]) => id.toLowerCase() === dependencyId.toLowerCase(),
  )?.[1];
}

function buildReview(items: CatalogItem[], catalog: CatalogItem[], installedMods: ProfileMod[]) {
  const byId = new Map(catalog.map((item) => [item.id.toLowerCase(), item]));
  const byRepo = new Map(catalog.map((item) => [item.repo.toLowerCase(), item]));
  const installed = new Map<string, ProfileMod>();
  const providers = new Map<string, string>();
  const enabled: CatalogItem[] = [];
  const errors: string[] = [];
  const notes: string[] = [];
  const rows = new Map<string, ReviewRow>();

  for (const mod of installedMods) {
    installed.set(mod.packageId.toLowerCase(), mod);
    if (mod.repo) installed.set(mod.repo.toLowerCase(), mod);
    if (!mod.enabled) continue;
    const entry = byRepo.get((mod.repo ?? mod.packageId).toLowerCase());
    if (!entry) continue;
    enabled.push(entry);
    for (const id of entry.provides ?? []) providers.set(id.toLowerCase(), mod.name);
  }

  const addRow = (item: CatalogItem, managed: boolean): ReviewRow => {
    const id = item.id.toLowerCase();
    const row: ReviewRow = {
      item,
      managed,
      installed: installed.get(id) ?? installed.get(item.repo.toLowerCase()),
      requiredBy: [],
      requirements: [],
      existingRequirements: [],
    };
    rows.set(id, row);
    return row;
  };

  for (const item of items) {
    const current = byId.get(item.id.toLowerCase());
    if (!current || current.repo.toLowerCase() !== item.repo.toLowerCase()) {
      errors.push(`${item.name} changed in the catalog. Go back and select it again.`);
      continue;
    }
    addRow(current, false);
    for (const provided of current.provides ?? []) {
      const id = provided.toLowerCase();
      providers.set(id, current.name);
      const copy = installed.get(id);
      if (copy?.enabled) notes.push(`${current.name} will supply ${copy.name} instead of the installed ${copy.version} copy.`);
    }
  }

  const visited = new Set<string>();
  const active = new Set<string>();
  const visit = (owner: CatalogItem) => {
    const ownerId = owner.id.toLowerCase();
    if (visited.has(ownerId)) return;
    if (active.has(ownerId)) {
      errors.push(`${owner.name} has a circular dependency. Go back and remove it.`);
      return;
    }
    active.add(ownerId);
    for (const dependency of owner.dependencies ?? []) {
      const id = dependency.toLowerCase();
      const item = byId.get(id);
      if (!item) {
        errors.push(`${owner.name} requires ${dependency}, which is missing from the catalog.`);
        continue;
      }
      const row = rows.get(id) ?? addRow(item, true);
      const requirement = directRequirement(owner, item.id);
      if (!row.requiredBy.includes(owner.name)) row.requiredBy.push(owner.name);
      if (requirement && !row.requirements.includes(requirement)) row.requirements.push(requirement);
      visit(item);
    }
    active.delete(ownerId);
    visited.add(ownerId);
  };

  for (const { item, managed } of rows.values()) {
    if (managed) continue;
    visit(item);
    for (const dependency of item.recommendedDependencies ?? []) {
      const id = dependency.toLowerCase();
      if (rows.has(id) || installed.get(id)?.enabled || providers.has(id)) continue;
      const name = byId.get(id)?.name ?? dependency;
      notes.push(`${item.name} recommends ${name}. ${installed.has(id) ? "It's turned off." : "Go back to add it, or continue without it."}`);
    }
  }

  for (const [id, row] of rows) {
    const { item, managed, installed: current, requirements } = row;
    const provider = providers.get(id);
    if (provider) {
      if (!managed) {
        errors.push(`${provider} already supplies ${item.name}. Go back and remove the separate ${item.name} selection.`);
      } else {
        notes.push(`${provider} supplies ${item.name} for ${row.requiredBy.join(", ")}.${requirements.length ? ` Check the bundled version against ${requirements.join(" and ")}.` : ""}`);
      }
      rows.delete(id);
      continue;
    }
    if (requirements.length > 1) {
      const bounds = requirements.flatMap((requirement) => requirement.split(","))
        .map((part) => part.trim().replace(/^(?:<=|>=|=)\s*/u, ""));
      if (bounds.every(parseStableVersion) && !bounds.some((version) =>
        requirements.every((requirement) => satisfiesRequirement(version, requirement)),
      )) {
        errors.push(`${row.requiredBy.join(", ")} need incompatible versions of ${item.name}: ${requirements.join(" and ")}. Go back and choose one of these mods.`);
        continue;
      }
    }
    if (managed && current) {
      const compatible = requirements.every((requirement) => satisfiesRequirement(current.version, requirement));
      if (current.enabled && compatible) {
        notes.push(`${row.requiredBy.join(", ")} will use the installed ${current.name} ${current.version}.`);
        rows.delete(id);
        continue;
      }
      if (!compatible && !current.managed) {
        errors.push(`${row.requiredBy.join(", ")} needs ${item.name} ${requirements.join(" and ")}. Change the pinned ${current.version} version in this profile first.`);
        rows.delete(id);
        continue;
      }
    }
    for (const owner of enabled) {
      const version = directRequirement(owner, item.id);
      if (version) row.existingRequirements.push({ name: owner.name, version });
    }
  }
  if (rows.size > 64) errors.push("Go back and select fewer mods. A batch can contain at most 64 files, including dependencies.");
  return { rows: [...rows.values()], errors, notes };
}

function formatSize(bytes: number): string {
  if (bytes <= 0) return "size unknown";
  if (bytes < 1048576) return `${Math.max(1, Math.round(bytes / 1024))} KB`;
  return `${(bytes / 1048576).toFixed(1)} MB`;
}

function needsApproval(item: CatalogItem, state: OptionState): boolean {
  const selected = state.chosen;
  if (!selected) return false;
  if (!item.trust || item.trust === "flagged" || selected.preferred === false || fileTrust(item.repo, selected.assetName) === "flagged") return true;
  return selected.preferred === undefined &&
    state.options.find((option) => option.tag === selected.tag)?.assetName !== selected.assetName;
}

async function loadOptions(row: ReviewRow, profileId: string, previous?: OptionState): Promise<OptionState> {
  try {
    let fullyLoaded = !!previous;
    let releases = await listInstallOptions(row.item.repo, profileId, fullyLoaded ? 50 : 10);
    const compatible = (option: ModInstallOption) =>
      row.requirements.every((requirement) => satisfiesRequirement(option.tag, requirement));
    const current = row.managed ? row.installed : undefined;
    const keepVersion = current && row.requirements.every((requirement) => satisfiesRequirement(current.version, requirement));
    const matchesInstalled = (option: ModInstallOption) =>
      option.tag === current?.version && option.assetName === current?.asset;
    if (!fullyLoaded && (!releases.some(compatible) || (keepVersion && !releases.some(matchesInstalled)))) {
      releases = await listInstallOptions(row.item.repo, profileId, 50);
      fullyLoaded = true;
    }
    const options = releases.filter(compatible);
    if (!options.length) {
      const reason = releases.length && row.requirements.length
        ? `No listed release satisfies ${row.requirements.join(" and ")}. Go back and change the selection.`
        : "No compatible release files were found for this game.";
      return { options, error: reason, fullyLoaded };
    }
    const chosen = previous
      ? options.find((option) => option.tag === previous.chosen?.tag && option.assetName === previous.chosen?.assetName)
      : keepVersion ? options.find(matchesInstalled) : options[0];
    return {
      options,
      chosen,
      fullyLoaded,
      approved: !!previous?.approved && chosen?.size === previous.chosen?.size,
    };
  } catch (reason: unknown) {
    return {
      ...previous,
      options: previous?.options ?? [],
      loading: false,
      error: reason instanceof Error ? reason.message : String(reason),
    };
  }
}

export function BatchInstallReview(props: BatchInstallReviewProps) {
  if (!props.open) return null;
  const { profileId, items, catalog, installedMods } = props;
  const scope = JSON.stringify([
    profileId,
    items.map(({ id, repo }) => [id, repo]),
    catalog.map(({ id, name, repo, trust, dependencies, provides, dependencyVersions, recommendedDependencies, included }) =>
      [id, name, repo, trust, dependencies, provides, dependencyVersions, recommendedDependencies, included]),
    installedMods.map(({ packageId, repo, enabled, managed, version, asset, file }) =>
      [packageId, repo, enabled, managed, version, asset, file]),
  ]);
  return <InstallReview key={scope} {...props} />;
}

function InstallReview({
  profileId,
  profileName,
  items,
  catalog,
  installedMods,
  busy,
  onBack,
  onClose,
  onInstall,
}: BatchInstallReviewProps) {
  const reduce = useReducedMotion();
  const modalRef = useRef<HTMLDivElement>(null);
  const [{ rows, errors, notes }] = useState(() => buildReview(items, catalog, installedMods));
  const [states, setStates] = useState<Record<string, OptionState>>({});
  const [pending, setPending] = useState(false);
  const [error, setError] = useState("");
  const locked = busy || pending;
  const close = () => {
    if (!locked) onClose();
  };
  useModalFocus(true, modalRef, close);

  useEffect(() => {
    if (errors.length) return;
    let cancelled = false;
    let next = 0;
    const loadNext = async () => {
      while (!cancelled && next < rows.length) {
        const row = rows[next++];
        const state = await loadOptions(row, profileId);
        if (cancelled) return;
        setStates((current) => ({ ...current, [row.item.id]: state }));
      }
    };
    for (let worker = 0; worker < Math.min(4, rows.length); worker++) void loadNext();
    return () => {
      cancelled = true;
    };
  }, [errors, profileId, rows]);

  const refresh = async (row: ReviewRow) => {
    const id = row.item.id;
    const previous = states[id];
    if (locked || previous.loading) return;
    setError("");
    setStates((current) => ({ ...current, [id]: { ...previous, loading: true, error: undefined } }));
    const state = await loadOptions(row, profileId, previous);
    setStates((current) => ({ ...current, [id]: state }));
  };

  const choose = (id: string, chosen: ModInstallOption) => {
    setError("");
    setStates((current) => ({
      ...current,
      [id]: { ...current[id], chosen, approved: false },
    }));
  };

  const selections: ModInstallSelection[] = [];
  const files = new Map<string, string>();
  const conflicts: string[] = [];
  let awaitingApproval = 0;
  let loading = false;
  for (const { item, managed } of rows) {
    const state = states[item.id];
    if (!state || state.loading) {
      loading = true;
      continue;
    }
    const option = state.chosen;
    if (!option) continue;
    if (needsApproval(item, state) && !state.approved) awaitingApproval++;
    if (option.assetName.toLowerCase().endsWith(".dll")) {
      const file = option.assetName.toLowerCase();
      const owner = files.get(file) ?? installedMods.find((mod) =>
        mod.file?.toLowerCase() === file && mod.packageId.toLowerCase() !== item.id.toLowerCase(),
      )?.name;
      if (owner) conflicts.push(`${owner} and ${item.name} both use ${option.assetName}. Choose a different file or remove one mod.`);
      files.set(file, item.name);
    }
    selections.push({ id: item.id, repo: item.repo, name: item.name, tag: option.tag, assetName: option.assetName, managed });
  }

  const ready = !errors.length && !conflicts.length && !awaitingApproval && !!rows.length && selections.length === rows.length;
  const install = async () => {
    if (!ready || locked) return;
    setPending(true);
    setError("");
    try {
      await onInstall(selections);
    } catch (reason: unknown) {
      setError(reason instanceof Error ? reason.message : String(reason));
    } finally {
      setPending(false);
    }
  };

  const dependencies = rows.filter((row) => row.managed).length;
  const status = errors.length || conflicts.length ? "Resolve conflicts"
    : loading ? "Loading releases…"
    : awaitingApproval ? `${awaitingApproval} awaiting approval`
    : !ready ? "Review the file choices"
    : `${items.length} selected${dependencies ? ` + ${dependencies} required` : ""}`;

  return (
    <motion.div
      className="fixed inset-0 z-50 grid place-items-center bg-[rgba(6,4,18,0.72)] p-4"
      initial={reduce ? false : { opacity: 0 }}
      animate={{ opacity: 1 }}
      transition={{ duration: 0.14 }}
      onMouseDown={(event) => {
        if (event.target === event.currentTarget) close();
      }}
    >
      <div
        ref={modalRef}
        role="dialog"
        aria-modal="true"
        aria-labelledby="install-review-title"
        aria-describedby="install-review-description"
        aria-busy={locked}
        tabIndex={-1}
        className="glass-strong flex max-h-[calc(100dvh-2rem)] w-[770px] max-w-full flex-col overflow-hidden rounded-2xl text-sm text-ink"
      >
        <header className="flex shrink-0 items-start gap-3 border-b border-white/10 px-5 py-4">
          <DownloadSimple size={23} weight="bold" className="mt-1 shrink-0 text-accent" aria-hidden="true" />
          <div className="min-w-0 flex-1">
            <h2 id="install-review-title" className="text-xl font-semibold">Review your mods</h2>
            <p id="install-review-description" className="mt-0.5 line-clamp-2 text-[13px] text-ink-muted [overflow-wrap:anywhere]" title={profileName}>
              Install in <strong className="font-semibold text-accent">{profileName}</strong>. Perfect Sync adds the BepInEx loader if needed.
            </p>
          </div>
          <button type="button" onClick={close} disabled={locked} aria-label="Close install review" className="ring-focus grid h-9 w-9 shrink-0 place-items-center rounded-lg text-ink-muted hover:bg-white/10 hover:text-ink disabled:opacity-45">
            <X size={17} aria-hidden="true" />
          </button>
        </header>
        <div className="scroll-region min-h-0 overflow-y-auto [overflow-wrap:anywhere]">
          {errors.length > 0 ? (
            <div role="alert" className="space-y-2 px-5 py-4 text-[#ffabab]">
              {errors.map((message) => <p key={message}>{message}</p>)}
            </div>
          ) : (
            <>
              <div className="space-y-1.5 border-b border-white/10 px-5 py-3 text-[13px] text-ink-muted">
                <p>Mods run code on your computer. Catalog labels describe the source, not a safety check of the files.</p>
                {notes.map((note) => <p key={note} className="text-[#ffd9a8]">{note}</p>)}
              </div>
              <ul className="divide-y divide-white/10" aria-label="Mods and required files">
                {rows.map((row) => {
                  const { item, managed, installed, requiredBy, requirements, existingRequirements } = row;
                  const state = states[item.id];
                  const option = state?.chosen;
                  const tags = new Set(state?.options.map((candidate) => candidate.tag));
                  const assets = state?.options.filter((candidate) => candidate.tag === option?.tag);
                  const included = option && isTou(item.repo) ? touBundleFiles(option.tag) : item.included;
                  const trust = state && needsApproval(item, state) ? "flagged" : item.trust ?? "flagged";
                  return (
                    <li key={item.id} className={`space-y-2 px-5 py-3.5 ${managed ? "bg-accent/[0.04]" : ""}`}>
                      <div className="flex flex-wrap items-center gap-x-2.5 gap-y-1">
                        {managed && <span className="text-xs font-semibold text-accent">Required</span>}
                        <h3 className="text-[15px] font-semibold">{item.name}</h3>
                        <TrustBadge trust={trust} />
                        <bdi className="ml-auto font-mono text-xs text-ink-muted">{item.repo}</bdi>
                      </div>
                      {requiredBy.length > 0 && (
                        <p className="text-[13px] text-ink-muted">
                          Needed by {requiredBy.join(", ")}{requirements.length ? ` · ${requirements.join(" and ")}` : ""}
                        </p>
                      )}
                      {installed && (
                        <p className="text-[13px] text-[#ffd9a8]">
                          {installed.enabled ? "Replaces" : "Replaces and turns on"} the installed copy ({installed.version}).
                        </p>
                      )}
                      {!state || (state.loading && !state.options.length) ? (
                        <p className="text-[13px] text-ink-muted">Finding releases…</p>
                      ) : (
                        <>
                          {state.options.length > 0 && (
                            <>
                              <div className="grid min-w-0 gap-3 sm:grid-cols-[minmax(0,1fr)_minmax(0,2fr)]">
                                <label className="min-w-0">
                                  <span className="mb-1 block text-xs font-medium text-ink-muted">Version</span>
                                  <select
                                    value={option?.tag ?? ""}
                                    onChange={(event) => {
                                      const first = state.options.find((candidate) => candidate.tag === event.target.value);
                                      if (first) choose(item.id, first);
                                    }}
                                    disabled={locked || state.loading}
                                    aria-label={`${item.name} version`}
                                    className="ring-focus glass w-full min-w-0 rounded-lg px-2.5 py-2 font-mono text-[13px] text-ink disabled:opacity-45"
                                  >
                                    {!option && <option value="" disabled>Choose a version</option>}
                                    {Array.from(tags, (tag) => <option key={tag} value={tag}>{tag}</option>)}
                                  </select>
                                </label>
                                <label className="min-w-0">
                                  <span className="mb-1 block text-xs font-medium text-ink-muted">Mod file{option && ` · ${formatSize(option.size)}`}</span>
                                  <select
                                    value={option?.assetName ?? ""}
                                    onChange={(event) => {
                                      const asset = assets?.find((candidate) => candidate.assetName === event.target.value);
                                      if (asset) choose(item.id, asset);
                                    }}
                                    disabled={locked || state.loading || !option}
                                    aria-label={`${item.name} mod file`}
                                    className="ring-focus glass w-full min-w-0 rounded-lg px-2.5 py-2 font-mono text-[13px] text-ink disabled:opacity-45"
                                  >
                                    {assets?.map((candidate) => <option key={candidate.assetName} value={candidate.assetName}>{candidate.assetName}</option>)}
                                  </select>
                                </label>
                              </div>
                              {!option && <p role="alert" className="text-[13px] text-[#ffd9a8]">No file selected. Choose a version to review its file.</p>}
                              {option && existingRequirements.map(({ name, version }) => !satisfiesRequirement(option.tag, version) && (
                                <p key={name} className="text-[13px] text-[#ffd9a8]">Conflict: {name} needs {item.name} {version}. This version may stop it from working.</p>
                              ))}
                              {!!included?.length && (
                                <p className="text-[13px] text-ink-muted">
                                  {isTou(item.repo) ? "Bundle includes the server config, cosmetics and " : "Includes "}{included.join(", ")}
                                </p>
                              )}
                              {option && trust === "flagged" && (
                                <label className="flex cursor-pointer items-start gap-2.5 py-1 text-[13px] text-[#ffd9a8]">
                                  <input
                                    type="checkbox"
                                    disabled={locked || state.loading}
                                    checked={!!state.approved}
                                    onChange={(event) => {
                                      const approved = event.target.checked;
                                      setStates((current) => ({ ...current, [item.id]: { ...current[item.id], approved } }));
                                    }}
                                    className="ring-focus mt-0.5 h-4 w-4 shrink-0 accent-accent"
                                  />
                                  <span>I trust <bdi>{item.repo}</bdi> and allow this unverified file to run code on my computer: <bdi className="font-mono">{option.tag} / {option.assetName}</bdi>.</span>
                                </label>
                              )}
                            </>
                          )}
                          {state.error && <p className="text-[13px] text-[#ffabab]" role="alert">{state.options.length ? "Could not load older versions: " : ""}{state.error}</p>}
                          {(!state.fullyLoaded || state.error) && (
                            <button
                              type="button"
                              onClick={() => void refresh(row)}
                              disabled={locked || state.loading}
                              className="ring-focus rounded-lg py-1 text-[13px] font-semibold text-accent hover:underline disabled:opacity-45"
                            >
                              {state.loading ? "Loading…" : state.error ? "Retry" : "Load older versions"}
                              <span className="sr-only"> for {item.name}</span>
                            </button>
                          )}
                        </>
                      )}
                    </li>
                  );
                })}
              </ul>
            </>
          )}
        </div>
        <footer className="shrink-0 border-t border-white/10 px-5 py-3.5">
          {(error || conflicts.length > 0) && (
            <div role="alert" className="scroll-region mb-2 max-h-20 overflow-y-auto text-[13px] text-[#ffabab] [overflow-wrap:anywhere]">
              {error && <p>{error}</p>}
              {conflicts.map((message) => <p key={message}>{message}</p>)}
            </div>
          )}
          <div className="flex flex-wrap items-center justify-end gap-3">
            <button type="button" onClick={onBack} disabled={locked} className="ring-focus glass mr-auto flex items-center gap-1.5 rounded-lg px-4 py-2 disabled:opacity-45">
              <ArrowLeft size={15} aria-hidden="true" /> Back
            </button>
            <p role="status" className="text-[13px] text-ink-muted">{status}</p>
            <button type="button" onClick={() => void install()} disabled={!ready || locked} className="ring-focus accent-grad rounded-lg px-4 py-2 font-semibold text-[#0d0820] disabled:cursor-not-allowed disabled:opacity-45">
              {pending ? "Installing…" : errors.length ? "Install mods" : `Install ${rows.length} mod${rows.length === 1 ? "" : "s"}`}
            </button>
          </div>
        </footer>
      </div>
    </motion.div>
  );
}
