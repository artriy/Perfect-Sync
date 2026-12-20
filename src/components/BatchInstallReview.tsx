import { useEffect, useRef, useState } from "react";
import { motion, useReducedMotion } from "motion/react";
import { ArrowLeft, DownloadSimple, X } from "@phosphor-icons/react";
import { listInstallOptions } from "../lib/bridge";
import { fileTrust, isTou, satisfiesRequirement, touBundleFiles } from "../lib/bundles";
import { buildReview, type ReviewRow } from "../lib/installReview";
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
  reviewReason?: string;
  busy: boolean;
  onClose: () => void;
  onInstall: (selections: ModInstallSelection[]) => Promise<void>;
}

interface OptionState {
  options: ModInstallOption[];
  chosen?: ModInstallOption;
  approved?: boolean;
  loading?: boolean;
  fullyLoaded?: boolean;
  olderFiles?: number;
  error?: string;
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
      olderFiles: previous?.options.length ? Math.max(0, options.length - previous.options.length) : undefined,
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

function FileChoice({ label, name, value, choices, disabled, onChoose }: {
  label: string;
  name: string;
  value?: string;
  choices: Iterable<string>;
  disabled: boolean;
  onChoose: (value: string) => void;
}) {
  return (
    <label className="min-w-0">
      <span className="mb-1 block text-[13px] text-ink-dim">{label}</span>
      <span className="relative block">
        <select
          value={value ?? ""}
          onChange={(event) => onChoose(event.target.value)}
          disabled={disabled}
          aria-label={name}
          className="peer absolute inset-0 size-full cursor-pointer opacity-0 disabled:cursor-not-allowed"
        >
          {!value && <option value="" disabled>Choose a version</option>}
          {Array.from(choices, (choice) => <option key={choice} value={choice}>{choice}</option>)}
        </select>
        <span aria-hidden="true" className="control pointer-events-none flex min-h-9 items-center justify-between gap-3 px-3 py-2 font-mono text-[13px] after:mb-1 after:size-2 after:shrink-0 after:rotate-45 after:border-r after:border-b peer-hover:bg-hover peer-focus-visible:outline-2 peer-focus-visible:outline-offset-2 peer-focus-visible:outline-accent peer-disabled:opacity-45">
          <bdi>{value ?? "Choose a version"}</bdi>
        </span>
      </span>
    </label>
  );
}

function InstallReview({
  profileId,
  profileName,
  items,
  catalog,
  installedMods,
  reviewReason,
  busy,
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
      className="fixed inset-0 z-50 grid grid-cols-1 place-items-center bg-black/60 p-4"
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
        aria-labelledby="install-review-title"
        aria-describedby="install-review-description"
        aria-busy={locked}
        tabIndex={-1}
        className="panel flex max-h-[calc(100dvh-2rem)] w-[820px] min-w-0 max-w-full flex-col overflow-y-auto text-[15px] wrap-anywhere"
      >
        <header className="mx-5 flex shrink-0 items-center gap-3 border-b border-line py-4">
          <DownloadSimple size={24} className="shrink-0" aria-hidden="true" />
          <h2 id="install-review-title" className="flex-1 text-[23px] leading-tight font-bold">Review your mods</h2>
          <button type="button" onClick={close} disabled={locked} aria-label="Close install review" className="ring-focus grid size-9 shrink-0 place-items-center rounded-md text-ink-dim hover:bg-control hover:text-ink disabled:opacity-45">
            <X size={22} aria-hidden="true" />
          </button>
        </header>
        <div className="scroll-region min-h-0 overflow-y-auto px-5 [@media(max-height:440px)]:shrink-0">
          <div className="space-y-1.5 border-b border-line py-4 text-ink-dim">
            <p id="install-review-description">
              Install in <strong className="text-ink"><bdi>{profileName}</bdi></strong>. Perfect Sync adds the BepInEx loader if needed.
            </p>
            {!errors.length && <p className="text-sm">Mods run code on your computer. Catalog labels describe the source, not a safety check of the files.</p>}
            {reviewReason && <p role="status" className="text-warning">{reviewReason}</p>}
            {!errors.length && notes.map((note) => <p key={note} className="text-sm text-warning">{note}</p>)}
          </div>
          {errors.length > 0 ? (
            <div role="alert" className="space-y-2 py-4 text-danger">
              {errors.map((message) => <p key={message}>{message}</p>)}
            </div>
          ) : (
            <ul className="divide-y divide-line" aria-label="Mods and required files">
                {rows.map((row) => {
                  const { item, managed, installed, requiredBy, requirements, existingRequirements } = row;
                  const state = states[item.id];
                  const option = state?.chosen;
                  const tags = new Set(state?.options.map((candidate) => candidate.tag));
                  const assets = state?.options.filter((candidate) => candidate.tag === option?.tag).map((candidate) => candidate.assetName);
                  const included = option && isTou(item.repo) ? touBundleFiles(option.tag) : item.included;
                  const trust = state && needsApproval(item, state) ? "flagged" : item.trust ?? "flagged";
                  return (
                    <li key={item.id} className="grid gap-x-5 gap-y-2 py-4 md:grid-cols-[minmax(0,1fr)_minmax(0,1.6fr)]">
                      <div className="space-y-1">
                        <div className="flex flex-wrap items-center gap-x-2 gap-y-1">
                          <h3 className="text-lg leading-tight font-bold"><bdi>{item.name}</bdi></h3>
                          <TrustBadge trust={trust} />
                          {managed && <span className="text-[13px] font-semibold text-ink-dim">Required</span>}
                        </div>
                        <p className="font-mono text-[13px] text-ink-muted"><bdi>{item.repo}</bdi></p>
                        {requiredBy.length > 0 && (
                          <p className="text-sm text-ink-dim">
                            Needed by {requiredBy.join(", ")}{requirements.length ? ` · ${requirements.join(" and ")}` : ""}
                          </p>
                        )}
                        {installed && (
                          <p className="text-sm text-warning">
                            {installed.enabled ? "Replaces" : "Replaces and turns on"} the installed copy (<bdi>{installed.version}</bdi>).
                            {installed.file && <> <bdi className="font-mono text-[13px]">{installed.file}</bdi></>}
                          </p>
                        )}
                      </div>
                      {!state || (state.loading && !state.options.length) ? (
                        <p role="status" className="self-center text-ink-muted md:text-right">Finding releases…</p>
                      ) : (
                        <>
                          <div className="space-y-2">
                            {state.options.length > 0 && (
                              <div className="grid gap-3 sm:grid-cols-[minmax(0,1fr)_minmax(0,2fr)]">
                                <FileChoice
                                  label="Version"
                                  name={`${item.name} version`}
                                  value={option?.tag}
                                  choices={tags}
                                  disabled={locked || !!state.loading}
                                  onChoose={(tag) => {
                                    const first = state.options.find((candidate) => candidate.tag === tag);
                                    if (first) choose(item.id, first);
                                  }}
                                />
                                <FileChoice
                                  label={option ? `Mod file · ${formatSize(option.size)}` : "Mod file"}
                                  name={`${item.name} mod file`}
                                  value={option?.assetName}
                                  choices={assets ?? []}
                                  disabled={locked || !!state.loading || !option}
                                  onChoose={(name) => {
                                    const asset = state.options.find((candidate) => candidate.tag === option?.tag && candidate.assetName === name);
                                    if (asset) choose(item.id, asset);
                                  }}
                                />
                              </div>
                            )}
                            {state.error && <p className="text-sm text-danger" role="alert">{state.options.length ? "Could not load older versions: " : ""}{state.error}</p>}
                            {state.olderFiles !== undefined && !state.error && !state.loading && (
                              <p role="status" className="text-sm text-ink-dim">
                                {state.olderFiles ? "Older files are available under Version." : "No older compatible files for this game."}
                              </p>
                            )}
                            {(!state.fullyLoaded || state.error) && (
                              <button
                                type="button"
                                onClick={() => void refresh(row)}
                                disabled={locked || state.loading}
                                className="ring-focus ml-auto block min-h-9 rounded-md px-2 text-sm font-semibold text-ink-dim hover:bg-control hover:text-ink disabled:opacity-45"
                              >
                                {state.loading ? "Loading…" : state.error ? "Retry" : "Load older versions"}
                                <span className="sr-only"> for {item.name}</span>
                              </button>
                            )}
                          </div>
                          {state.options.length > 0 && (
                            <>
                              {!option && <p role="alert" className="col-span-full text-sm text-warning">No file selected. Choose a version to review its file.</p>}
                              {option && existingRequirements.map(({ name, version }) => !satisfiesRequirement(option.tag, version) && (
                                <p key={name} className="col-span-full text-sm text-warning">Conflict: {name} needs {item.name} {version}. This version may stop it from working.</p>
                              ))}
                              {!!included?.length && (
                                <p className="col-span-full text-sm text-ink-dim">
                                  {isTou(item.repo) ? "Bundle includes the server config, cosmetics and " : "Includes "}{included.join(", ")}
                                </p>
                              )}
                              {option && trust === "flagged" && (
                                <label className="col-span-full flex min-h-9 cursor-pointer items-center justify-between gap-4 text-warning">
                                  <span>I trust <bdi>{item.repo}</bdi> and allow this unverified file to run code on my computer: <bdi className="font-mono text-[13px]">{option.tag} / {option.assetName}</bdi>.</span>
                                  <input
                                    type="checkbox"
                                    disabled={locked || state.loading}
                                    checked={!!state.approved}
                                    onChange={(event) => {
                                      const approved = event.target.checked;
                                      setStates((current) => ({ ...current, [item.id]: { ...current[item.id], approved } }));
                                    }}
                                    className="ring-focus size-5 shrink-0 accent-accent"
                                  />
                                </label>
                              )}
                            </>
                          )}
                        </>
                      )}
                    </li>
                  );
                })}
            </ul>
          )}
        </div>
        <footer className="mx-5 shrink-0 border-t border-line py-4">
          {(error || conflicts.length > 0) && (
            <div role="alert" tabIndex={0} className="ring-focus scroll-region mb-2 max-h-20 overflow-y-auto text-sm text-danger">
              {error && <p>{error}</p>}
              {conflicts.map((message) => <p key={message}>{message}</p>)}
            </div>
          )}
          <div className="flex flex-wrap items-center justify-end gap-2">
            <p role="status" className="mr-auto text-sm text-ink-dim max-sm:w-full">{status}</p>
            <button type="button" onClick={close} disabled={locked} className="ring-focus control flex min-h-9 items-center gap-2 px-4 py-2 font-medium disabled:opacity-45">
              <ArrowLeft size={17} aria-hidden="true" /> Back
            </button>
            <button type="button" onClick={() => void install()} disabled={!ready || locked} className="ring-focus primary min-h-9 px-4 py-2 font-bold disabled:cursor-not-allowed disabled:opacity-45">
              {pending ? "Installing…" : errors.length ? "Install mods" : `Install ${rows.length} mod${rows.length === 1 ? "" : "s"}`}
            </button>
          </div>
        </footer>
      </div>
    </motion.div>
  );
}
