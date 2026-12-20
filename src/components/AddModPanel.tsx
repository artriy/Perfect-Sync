import { useMemo, useRef, useState } from "react";
import { motion, useReducedMotion } from "motion/react";
import { CaretDown, CaretUp, Check, DownloadSimple, FileArrowUp, GithubLogo, MagnifyingGlass, MapTrifold, TrashSimple, Warning, X } from "@phosphor-icons/react";
import { Pill, primaryTag } from "./Pill";
import { TrustBadge } from "./TrustBadge";
import { parseGithubUrl } from "../lib/github";
import { filterCatalog, indexCatalog, initialFilters, releaseSnapshotDate } from "../lib/catalogDiscovery";
import type { CatalogItem, ProfileMod } from "../lib/types";
import { useModalFocus } from "../lib/useModalFocus";

interface AddModPanelProps {
  open: boolean;
  profileId?: string;
  profileName: string;
  busy?: boolean;
  catalog: CatalogItem[];
  catalogError?: string | null;
  onClose: () => void;
  installedMods: ProfileMod[];
  selectedIds: string[];
  onToggleCatalog: (id: string) => void;
  onReview: (item?: CatalogItem) => void;
  onInstall: (item: CatalogItem) => Promise<void>;
  onBrowseMaps: () => void;
  onAddUrl: (url: string) => Promise<void>;
  onAddLocal: () => Promise<void>;
  onRemoveCatalog: (id: string) => Promise<void>;
  onMoveCatalog: (id: string, dir: "up" | "down") => Promise<void>;
}

const sources = ["Catalog", "GitHub", "Local DLL"] as const;
type Source = typeof sources[number];

const audiences = { "": "All mods", "host-only": "Host only", "all-client": "Everyone", "client-only": "Client only" };
const facets = [
  { key: "category", label: "Mod category", options: { "": "All categories", role: "Roles", map: "Maps", cosmetic: "Cosmetics", library: "Libraries", utility: "Other tools" } },
  { key: "trust", label: "Trust level", options: { "": "All trust levels", trusted: "Trusted", community: "Community", flagged: "Unverified" } },
  { key: "status", label: "Profile status", options: { "": "Any status", available: "Not installed", installed: "Installed", enabled: "Enabled", disabled: "Disabled", updates: "Has update", selected: "Selected" } },
] as const;

export function AddModPanel(props: AddModPanelProps) {
  return props.open ? <ModSources key={props.profileId ?? props.profileName} {...props} /> : null;
}

function ModSources({
  profileName,
  busy,
  catalog,
  catalogError,
  installedMods,
  selectedIds,
  onClose,
  onToggleCatalog,
  onReview,
  onInstall,
  onBrowseMaps,
  onAddUrl,
  onAddLocal,
  onRemoveCatalog,
  onMoveCatalog,
}: AddModPanelProps) {
  const reduce = useReducedMotion();
  const panelRef = useRef<HTMLDivElement>(null);
  const searchRef = useRef<HTMLInputElement>(null);
  const listRef = useRef<HTMLDivElement>(null);
  const urlRef = useRef<HTMLInputElement>(null);
  const pendingRef = useRef(false);
  const [source, setSource] = useState<Source>("Catalog");
  const [url, setUrl] = useState("");
  const [filters, setFilters] = useState(initialFilters);
  const [manage, setManage] = useState(false);
  const [removing, setRemoving] = useState<string | null>(null);
  const [pending, setPending] = useState(false);
  const [actionError, setActionError] = useState<string | null>(null);
  const controlsBusy = busy || pending;

  const close = () => {
    if (busy || pendingRef.current) return;
    if (removing) setRemoving(null);
    else if (manage) setManage(false);
    else onClose();
  };
  useModalFocus(true, panelRef, close);

  const runAction = async (action: () => Promise<void>) => {
    if (busy || pendingRef.current) return;
    pendingRef.current = true;
    setPending(true);
    setActionError(null);
    try {
      await action();
      setRemoving(null);
    } catch (reason) {
      setActionError(reason instanceof Error ? reason.message : String(reason));
    } finally {
      pendingRef.current = false;
      setPending(false);
    }
  };

  const changeSource = (next: Source) => {
    setSource(next);
    setActionError(null);
    setManage(false);
    setRemoving(null);
    if (next === "GitHub") window.requestAnimationFrame(() => urlRef.current?.focus());
    if (next === "Catalog") window.requestAnimationFrame(() => searchRef.current?.focus());
  };
  const changeFilters = (next: Partial<typeof initialFilters>) => {
    setFilters((current) => ({ ...current, ...next }));
    if (listRef.current) listRef.current.scrollTop = 0;
  };
  const resetFilters = () => {
    changeFilters(initialFilters);
    searchRef.current?.focus();
  };
  const { rows, installed } = useMemo(() => indexCatalog(catalog, installedMods), [catalog, installedMods]);
  const selected = new Set(selectedIds);
  const unavailable = selectedIds.filter((id) => !rows.some((row) => row.item.id === id && !row.mod && !row.provider));
  const results = manage ? rows : filterCatalog(rows, filters, selected);
  const hasFilters = Object.values(filters).some(Boolean);
  const byRelease = !manage && (filters.sort === "downloads" || filters.sort === "recent");
  const target = source === "GitHub" ? parseGithubUrl(url) : null;
  const known = target && rows.find(({ item }) => item.repo.toLowerCase() === target.repo.toLowerCase());
  const duplicate = target && (installed.has(target.repo.toLowerCase()) || known?.mod || known?.provider);
  const primary = "ring-focus accent-grad rounded-lg px-4 py-2.5 text-sm font-semibold text-[#0d0820] disabled:opacity-45";
  const secondary = "ring-focus glass rounded-lg px-3 py-2 text-[13px] font-semibold text-ink hover:bg-white/10 disabled:opacity-45";
  const iconButton = "ring-focus grid size-8 shrink-0 place-items-center rounded-lg text-ink-muted hover:bg-white/10 hover:text-ink disabled:opacity-40";
  const picker = "ring-focus glass min-w-0 rounded-lg px-2 py-2 text-[13px] font-medium disabled:opacity-45";

  return (
    <div className="fixed inset-0 z-40 flex items-center justify-center bg-black/55 p-4" onClick={(event) => {
      if (event.target === event.currentTarget) close();
    }}>
      <motion.div
        ref={panelRef}
        initial={reduce ? false : { opacity: 0, y: 6 }}
        animate={{ opacity: 1, y: 0 }}
        transition={{ duration: 0.14 }}
        role="dialog"
        aria-modal="true"
        aria-label={`Add a mod to ${profileName}`}
        tabIndex={-1}
        className="catalog-panel glass-strong flex h-[690px] max-h-full w-[880px] min-w-0 max-w-full flex-col overflow-hidden rounded-2xl text-sm text-ink"
      >
        <header className="shrink-0 border-b border-white/10 px-5 pt-4">
          <div className="flex items-center gap-3">
            <h2 className="shrink-0 text-[22px] font-semibold">Add a mod</h2>
            <p className="min-w-0 flex-1 truncate text-ink-muted" title={profileName}>to <bdi className="font-semibold text-accent">{profileName}</bdi></p>
            <button type="button" disabled={controlsBusy} onClick={onClose} aria-label="Close add mod panel" className={iconButton}><X size={17} weight="bold" /></button>
          </div>
          <div className="mt-2 flex flex-wrap items-center gap-x-4" role="group" aria-label="Mod source">
            {sources.map((type) => (
              <button
                key={type}
                type="button"
                disabled={controlsBusy}
                aria-pressed={source === type}
                onClick={() => changeSource(type)}
                className={`ring-focus flex items-center gap-1.5 border-b-2 px-1 py-2.5 font-medium disabled:opacity-50 ${source === type ? "border-accent text-accent" : "border-transparent text-ink-muted hover:text-ink"}`}
              >
                {type === "GitHub" && <GithubLogo size={16} />}
                {type === "Local DLL" && <FileArrowUp size={16} />}
                {type}
              </button>
            ))}
            <button type="button" disabled={controlsBusy} onClick={onBrowseMaps} aria-label="Browse LevelImposter maps" className="ring-focus ml-auto flex items-center gap-1.5 rounded-lg px-2 py-2 text-[13px] font-semibold text-ink-muted hover:bg-white/10 hover:text-ink disabled:opacity-45">
              <MapTrifold size={16} /> Browse maps
            </button>
          </div>
        </header>
        {source === "Catalog" ? (
          <>
            <div className="shrink-0 space-y-2.5 border-b border-white/10 bg-black/10 px-5 py-3">
              <div className="flex flex-wrap items-center gap-2.5">
                {manage ? (
                  <p className="flex-1 text-[13px] text-ink-muted">Catalog changes apply to all profiles. Removing an entry won’t uninstall the mod.</p>
                ) : (
                  <>
                    <div className="catalog-search glass flex min-w-0 basis-full items-center gap-2 rounded-lg px-3 sm:flex-1">
                      <MagnifyingGlass size={16} className="shrink-0 text-ink-muted" aria-hidden="true" />
                      <input
                        data-autofocus
                        ref={searchRef}
                        value={filters.query}
                        onChange={(event) => changeFilters({ query: event.target.value })}
                        placeholder="Search mods, authors, tags or dependencies"
                        aria-label="Search catalog"
                        disabled={controlsBusy}
                        className="min-w-0 flex-1 bg-transparent py-2 text-ink outline-none placeholder:text-ink-faint"
                      />
                      {filters.query && <button type="button" className={iconButton} aria-label="Clear catalog search" onClick={() => { changeFilters({ query: "" }); searchRef.current?.focus(); }}><X size={14} /></button>}
                    </div>
                    <select className={picker} aria-label="Sort catalog" disabled={controlsBusy} value={filters.sort} onChange={(event) => changeFilters({ sort: event.target.value })}>
                      <option value="">{filters.query.trim() ? "Best match" : "Catalog order"}</option>
                      <option value="name">Name A to Z</option>
                      <option value="recent">Recently released</option>
                      <option value="downloads">Most downloaded</option>
                    </select>
                  </>
                )}
                <button type="button" className={secondary} disabled={controlsBusy} aria-pressed={manage} aria-label={manage ? "Finish managing catalog" : "Manage catalog order and entries"} onClick={() => {
                  setManage(!manage);
                  setRemoving(null);
                  setActionError(null);
                  if (listRef.current) listRef.current.scrollTop = 0;
                }}>{manage ? "Done" : "Manage"}</button>
              </div>
              {!manage && (
                <div className="flex flex-wrap items-center gap-2">
                  <div className="flex flex-wrap items-center gap-0.5 rounded-lg bg-black/20 p-0.5" role="group" aria-label="Who installs the mod">
                    {Object.entries(audiences).map(([value, label]) => (
                      <button
                        type="button"
                        key={value}
                        aria-pressed={filters.audience === value}
                        disabled={controlsBusy}
                        onClick={() => changeFilters({ audience: value })}
                        className={`ring-focus rounded-md px-1.5 py-1.5 text-[13px] font-medium sm:px-2.5 ${filters.audience === value ? "bg-accent/20 text-accent" : "text-ink-muted hover:bg-white/10 hover:text-ink"}`}
                      >{label}</button>
                    ))}
                  </div>
                  {facets.map(({ key, label, options }) => (
                    <select key={key} className={`${picker} ${filters[key] ? "text-accent" : "text-ink-dim"}`} aria-label={label} disabled={controlsBusy} value={filters[key]} onChange={(event) => changeFilters({ [key]: event.target.value })}>
                      {Object.entries(options).map(([value, text]) => <option key={value} value={value}>{text}</option>)}
                    </select>
                  ))}
                  <span role="status" className="ml-auto whitespace-nowrap text-[13px] tabular-nums text-ink-muted">{results.length}{results.length !== rows.length && ` of ${rows.length}`} {rows.length === 1 ? "mod" : "mods"}</span>
                  {hasFilters && <button type="button" className="ring-focus rounded px-1 py-1.5 text-[13px] font-semibold text-accent hover:underline" aria-label="Reset catalog filters" onClick={resetFilters}>Reset</button>}
                </div>
              )}
              {byRelease && <p className="text-xs text-ink-muted">Latest stable releases as of {releaseSnapshotDate}. Downloads count all files in that release, not unique players.</p>}
            </div>
            {catalogError && <p role="alert" className="scroll-region max-h-24 shrink-0 overflow-y-auto bg-amber-200/5 px-5 py-2 text-[13px] wrap-anywhere text-amber-200">{catalog.length ? "Catalog may be out of date. " : "Catalog unavailable. "}{catalogError}</p>}
            <div ref={listRef} className="catalog-results scroll-region flex-1 divide-y divide-white/10 overflow-y-auto" aria-busy={controlsBusy}>
              {results.map(({ item, mod, provider, audience, requirements, release, recommended }, index) => {
                const installedHere = !!mod || !!provider;
                const chosen = !installedHere && selected.has(item.id);
                const confirmRemoval = removing === item.id;
                return (
                  <div key={item.id} className={`flex min-w-0 flex-wrap items-center gap-x-3 gap-y-2 px-5 py-3.5 ${chosen ? "bg-accent/10" : "hover:bg-white/[0.025]"}`}>
                    {!manage && (
                      installedHere ? <span className="grid size-7 shrink-0 place-items-center"><Check size={17} weight="bold" className="text-crew-mint" aria-hidden="true" /></span> : (
                        <label className="grid size-7 shrink-0 cursor-pointer place-items-center">
                          <input
                            type="checkbox"
                            disabled={controlsBusy}
                            checked={chosen}
                            aria-label={`Select ${item.name} for ${profileName}`}
                            onChange={() => onToggleCatalog(item.id)}
                            className="ring-focus size-4 cursor-pointer accent-accent"
                          />
                        </label>
                      )
                    )}
                    <div className="min-w-0 flex-1 basis-[min(280px,70%)]">
                      <div className="flex min-w-0 flex-wrap items-center gap-2">
                        <h3 className="min-w-0 text-[15px] font-semibold wrap-anywhere"><bdi>{item.name}</bdi></h3>
                        {audience === "client-only" ? <span className="rounded-full bg-accent-2/15 px-2.5 py-[3px] text-[11px] font-medium leading-none text-accent-2">Client only</span> : item.tags.length > 0 && <Pill tag={primaryTag(item.tags)} />}
                        <TrustBadge trust={item.trust ?? "flagged"} />
                      </div>
                      <p className="mt-0.5 text-xs wrap-anywhere text-ink-muted">
                        <bdi className="font-mono">{item.repo}</bdi>
                        {item.latest && item.latest !== "latest" && !byRelease && ` · ${item.latest}`}
                        {byRelease && (release ? ` · ${release.tag} · ${release.publishedAt} · ${release.downloads.toLocaleString()} downloads` : " · No release data")}
                      </p>
                      {!manage && item.summary && <p className="mt-1 text-[13px] leading-snug wrap-anywhere text-ink-dim">{item.summary}</p>}
                      {!manage && !installedHere && requirements.length > 0 && <p className="mt-1 text-xs wrap-anywhere text-accent">Requires {requirements.join(", ")}</p>}
                      {!manage && !installedHere && !!item.included?.length && <p className="mt-1 text-[13px] leading-snug wrap-anywhere text-accent">Installs together: {item.included.join(", ")}.</p>}
                      {confirmRemoval && <p className="mt-1 text-[13px] text-amber-200">Remove from the catalog on this computer?</p>}
                    </div>
                    {manage ? (
                      <div className="flex shrink-0 items-center gap-1">
                        {confirmRemoval ? (
                          <>
                            <button type="button" className={secondary} disabled={controlsBusy} onClick={() => setRemoving(null)}>Cancel</button>
                            <button type="button" className="ring-focus rounded-lg bg-red-300/10 px-3 py-2 font-semibold text-red-200 disabled:opacity-45" disabled={controlsBusy} onClick={() => void runAction(async () => {
                              await onRemoveCatalog(item.id);
                              if (selected.has(item.id)) onToggleCatalog(item.id);
                            })}>{pending ? "Removing…" : "Remove"}</button>
                          </>
                        ) : (
                          <>
                            <button type="button" className={iconButton} disabled={controlsBusy || index === 0} onClick={() => void runAction(() => onMoveCatalog(item.id, "up"))} aria-label={`Move ${item.name} up`}><CaretUp size={16} weight="bold" /></button>
                            <button type="button" className={iconButton} disabled={controlsBusy || index === results.length - 1} onClick={() => void runAction(() => onMoveCatalog(item.id, "down"))} aria-label={`Move ${item.name} down`}><CaretDown size={16} weight="bold" /></button>
                            <button type="button" className={iconButton} disabled={controlsBusy} onClick={() => setRemoving(item.id)} aria-label={`Remove ${item.name} from catalog`}><TrashSimple size={16} className="text-red-200" /></button>
                          </>
                        )}
                      </div>
                    ) : installedHere ? (
                      <div className="ml-auto max-w-44 text-right text-[13px] wrap-anywhere text-ink-muted">
                        <span className={`font-semibold ${provider || mod?.enabled ? "text-crew-mint" : "text-ink-muted"}`}>{provider ? "Included" : mod?.enabled ? "Installed" : "Disabled"}</span>
                        <p>{provider ? `With ${provider}` : mod?.version}</p>
                        {mod?.update && <p className="text-accent">Update: {mod.update}</p>}
                      </div>
                    ) : (
                      <div className="ml-auto flex shrink-0 items-center gap-2">
                        <button
                          type="button"
                          disabled={controlsBusy}
                          aria-label={`Review ${item.name} versions and files`}
                          className={recommended ? "ring-focus rounded-lg px-2 py-2 text-[13px] font-medium text-ink-muted hover:bg-white/10 hover:text-ink disabled:opacity-45" : `${secondary} w-24`}
                          onClick={() => onReview(item)}
                        >{recommended ? "Versions" : "Review"}</button>
                        {recommended && (
                          <button
                            type="button"
                            disabled={controlsBusy}
                            aria-label={`Install ${item.name}`}
                            title={`Install the recommended release of ${item.name} and its required mods in ${profileName}`}
                            onClick={() => void runAction(() => onInstall(item))}
                            className="ring-focus flex w-24 items-center justify-center gap-1.5 rounded-lg border border-accent/30 bg-accent/15 py-2 text-[13px] font-semibold text-[#e2daff] hover:bg-accent/25 disabled:opacity-45"
                          ><DownloadSimple size={16} weight="bold" aria-hidden="true" /> Install</button>
                        )}
                      </div>
                    )}
                  </div>
                );
              })}
              {!results.length && (
                <div className="px-6 py-10 text-center text-ink-muted">
                  {catalog.length ? <p className="mb-3 wrap-anywhere">No mods match {filters.query.trim() ? `“${filters.query.trim()}” and these filters` : "these filters"}.</p> : <p className="mb-3">No catalog entries to show. You can still choose a GitHub release or a local DLL.</p>}
                  {hasFilters && !manage && <button type="button" className={secondary} onClick={resetFilters}>Show all mods</button>}
                </div>
              )}
            </div>
          </>
        ) : (
          <div className="scroll-region flex-1 overflow-y-auto px-6 py-6">
            {source === "GitHub" ? (
              <form id="github-mod" onSubmit={(event) => {
                event.preventDefault();
                if (target && !duplicate) void runAction(() => onAddUrl(url.trim().split(/[?#]/, 1)[0]));
              }}>
                <label htmlFor="mod-repo" className="block text-base font-semibold">GitHub repository or release URL</label>
                <p id="mod-url-hint" className="mt-1 text-ink-muted">Enter owner/repository or paste an HTTPS link. You’ll review the exact file before installation.</p>
                <input
                  ref={urlRef}
                  id="mod-repo"
                  aria-label="GitHub repository or release URL"
                  aria-describedby="mod-url-hint mod-url-status"
                  aria-invalid={!!url.trim() && !target}
                  placeholder="https://github.com/owner/repository"
                  value={url}
                  disabled={controlsBusy}
                  spellCheck={false}
                  autoComplete="off"
                  onChange={(event) => { setUrl(event.target.value); setActionError(null); }}
                  className="ring-focus glass mt-4 w-full rounded-lg px-3 py-2.5 font-mono text-[13px] placeholder:text-ink-faint"
                />
                <div id="mod-url-status" role="status" className="mt-3 text-[13px] wrap-anywhere">
                  {url.trim() && !target && <p className="text-amber-200">Use a github.com repository, release tag or release download link.</p>}
                  {target && <div className="flex flex-wrap items-center gap-2"><bdi className="font-mono">{target.repo}</bdi><TrustBadge trust={known?.item.trust ?? "flagged"} /></div>}
                  {target?.requestedTag && <p className="mt-1">Tag: <bdi className="font-mono">{target.requestedTag}</bdi></p>}
                  {target?.requestedAsset && <p className="mt-1">File: <bdi className="font-mono">{target.requestedAsset}</bdi></p>}
                  {duplicate && <p className="mt-2 text-amber-200">Already installed. Change its version from this profile’s mod list.</p>}
                </div>
                <p className="mt-5 border-t border-white/10 pt-4 text-ink-muted">GitHub mods can appear in lobby codes. A catalog listing does not verify the publisher’s code.</p>
              </form>
            ) : (
              <>
                <h3 className="text-base font-semibold">Install from this computer</h3>
                <p className="mt-2 wrap-anywhere text-ink-muted">The file picker will copy the DLL you choose into <bdi className="font-semibold text-ink">{profileName}</bdi>. Cancel the picker to leave the profile unchanged.</p>
                <p className="mt-4 flex items-start gap-2 border-y border-white/10 py-4 text-amber-200"><Warning size={18} className="mt-0.5 shrink-0" />A DLL runs code on your computer when you play. Only choose a file from a source you trust.</p>
                <p className="mt-4 text-ink-muted">Local DLLs stay on this device and are not included in lobby codes. Other players will need their own copy if the mod is required.</p>
              </>
            )}
          </div>
        )}
        {actionError && <p role="alert" className="scroll-region max-h-24 shrink-0 overflow-y-auto bg-red-300/10 px-5 py-2 text-[13px] wrap-anywhere text-red-200">{actionError}</p>}
        <footer className="flex shrink-0 flex-wrap items-center justify-end gap-2 border-t border-white/10 px-5 py-3">
          {source === "Catalog" && !manage && (
            <div className="mr-auto min-w-0 text-[13px] text-ink-muted" role="status">
              {unavailable.length ? (
                <button type="button" className="ring-focus rounded text-amber-200 underline" disabled={controlsBusy} onClick={() => unavailable.forEach(onToggleCatalog)}>
                  Clear {unavailable.length} unavailable {unavailable.length === 1 ? "selection" : "selections"}
                </button>
              ) : selected.size ? `${selected.size} selected across all results` : "Install adds the recommended release, dependencies and BepInEx. Check mods to review together."}
            </div>
          )}
          {manage && <span role="status" className="mr-auto text-[13px] text-ink-muted">{pending ? "Saving catalog…" : "Changes save immediately."}</span>}
          <button type="button" className={secondary} disabled={controlsBusy} onClick={onClose}>Close</button>
          {source === "Catalog" && !manage && selected.size > 0 && <button type="button" className={primary} disabled={controlsBusy || !!unavailable.length} onClick={() => onReview()}>Review selection</button>}
          {source === "GitHub" && <button type="submit" form="github-mod" disabled={controlsBusy || !target || !!duplicate} className={primary}>{pending ? "Opening…" : "Choose release"}</button>}
          {source === "Local DLL" && <button type="button" className={primary} disabled={controlsBusy} onClick={() => void runAction(onAddLocal)}>{pending ? "Adding DLL…" : "Choose and install DLL"}</button>}
        </footer>
      </motion.div>
    </div>
  );
}
