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
  const primary = "ring-focus primary min-h-10 px-4 py-2 font-bold disabled:opacity-45";
  const secondary = "ring-focus control min-h-9 px-3 py-1.5 font-semibold disabled:opacity-45";
  const iconButton = "ring-focus grid size-9 shrink-0 place-items-center rounded-[5px] text-ink-dim enabled:hover:bg-hover enabled:hover:text-ink disabled:opacity-40";
  const picker = "ring-focus control h-9 min-w-0 px-2 text-sm disabled:opacity-45";

  return (
    <div className="fixed inset-0 z-40 flex items-center justify-center bg-black/60 p-2 sm:p-4" onClick={(event) => {
      if (event.target === event.currentTarget) close();
    }}>
      <motion.div
        ref={panelRef}
        initial={reduce ? false : { opacity: 0, y: 6 }}
        animate={{ opacity: 1, y: 0 }}
        transition={{ duration: 0.18, ease: [0.23, 1, 0.32, 1] }}
        role="dialog"
        aria-modal="true"
        aria-label={`Add a mod to ${profileName}`}
        tabIndex={-1}
        className={`panel scroll-region flex max-h-full w-full max-w-[1040px] flex-col overflow-y-auto px-4 text-[15px] sm:px-6 ${source === "Catalog" ? "h-[820px]" : ""}`}
      >
        <header className="flex shrink-0 flex-wrap items-center gap-3 border-b border-line py-4">
          <div className="min-w-0 flex-1">
            <h2 className="text-[23px] leading-tight font-bold">Add a mod</h2>
            <p className="truncate text-sm text-ink-muted" title={profileName}>to <bdi>{profileName}</bdi></p>
          </div>
          <div className="segment max-md:order-last max-md:w-full" role="group" aria-label="Mod source">
            {sources.map((type) => (
              <button
                key={type}
                type="button"
                disabled={controlsBusy}
                aria-pressed={source === type}
                onClick={() => changeSource(type)}
                className="ring-focus min-h-8 flex-1 px-2 whitespace-nowrap disabled:opacity-50 md:px-4"
              >{type}</button>
            ))}
          </div>
          <button type="button" disabled={controlsBusy} onClick={onBrowseMaps} aria-label="Browse LevelImposter maps" className={`${secondary} flex items-center gap-2`}>
            <MapTrifold size={19} aria-hidden="true" /> Browse maps
          </button>
          <button type="button" disabled={controlsBusy} onClick={onClose} aria-label="Close add mod panel" className={iconButton}><X size={23} aria-hidden="true" /></button>
        </header>
        {source === "Catalog" ? (
          <>
            <div className="shrink-0 space-y-2.5 border-b border-line py-3.5">
              <div className="flex flex-wrap items-center gap-2.5">
                {manage ? (
                  <p className="min-w-0 flex-1 text-ink-dim">Catalog changes apply to all profiles. Removing an entry won’t uninstall the mod.</p>
                ) : (
                  <>
                    <div className="relative min-w-0 basis-full sm:flex-1">
                      <MagnifyingGlass size={18} className="pointer-events-none absolute top-1/2 left-3 -translate-y-1/2 text-ink-muted" aria-hidden="true" />
                      <input
                        data-autofocus
                        ref={searchRef}
                        value={filters.query}
                        onChange={(event) => changeFilters({ query: event.target.value })}
                        placeholder="Search mods, authors, tags or dependencies"
                        aria-label="Search catalog"
                        disabled={controlsBusy}
                        className="ring-focus control h-9 w-full pr-9 pl-10 placeholder:text-ink-faint disabled:opacity-45"
                      />
                      {filters.query && <button type="button" disabled={controlsBusy} className={`${iconButton} absolute top-0 right-0`} aria-label="Clear catalog search" onClick={() => { changeFilters({ query: "" }); searchRef.current?.focus(); }}><X size={16} aria-hidden="true" /></button>}
                    </div>
                    <select className={`${picker} max-sm:flex-1`} aria-label="Sort catalog" disabled={controlsBusy} value={filters.sort} onChange={(event) => changeFilters({ sort: event.target.value })}>
                      <option value="">{filters.query.trim() ? "Best match" : "Catalog order"}</option>
                      <option value="name">Name A to Z</option>
                      <option value="recent">Recently released</option>
                      <option value="downloads">Most downloaded</option>
                    </select>
                    {hasFilters && <button type="button" className="ring-focus min-h-9 rounded-[5px] px-1 text-sm text-ink-dim hover:text-ink disabled:opacity-45" aria-label="Reset catalog filters" disabled={controlsBusy} onClick={resetFilters}>Reset</button>}
                  </>
                )}
                <button type="button" className={manage ? primary : secondary} disabled={controlsBusy} aria-pressed={manage} aria-label={manage ? "Finish managing catalog" : "Manage catalog order and entries"} onClick={() => {
                  setManage(!manage);
                  setRemoving(null);
                  setActionError(null);
                  if (listRef.current) listRef.current.scrollTop = 0;
                }}>{manage ? "Done" : "Manage"}</button>
              </div>
              {!manage && (
                <div className="flex flex-wrap items-center gap-2">
                  <div className="segment flex-wrap max-[880px]:w-full" role="group" aria-label="Who installs the mod">
                    {Object.entries(audiences).map(([value, label]) => (
                      <button
                        type="button"
                        key={value}
                        aria-pressed={filters.audience === value}
                        disabled={controlsBusy}
                        onClick={() => changeFilters({ audience: value })}
                        className="ring-focus min-h-[30px] px-2 text-sm whitespace-nowrap disabled:opacity-45 max-[880px]:grow max-[430px]:basis-[45%] sm:px-3"
                      >{label}</button>
                    ))}
                  </div>
                  {facets.map(({ key, label, options }) => (
                    <select key={key} className={`${picker} grow basis-32 ${filters[key] ? "font-bold" : ""}`} aria-label={label} disabled={controlsBusy} value={filters[key]} onChange={(event) => changeFilters({ [key]: event.target.value })}>
                      {Object.entries(options).map(([value, text]) => <option key={value} value={value}>{text}</option>)}
                    </select>
                  ))}
                </div>
              )}
              {byRelease && <p className="text-[13px] text-ink-muted">Latest stable releases as of {releaseSnapshotDate}. Downloads count all files in that release, not unique players.</p>}
            </div>
            {catalogError && <p role="alert" className="scroll-region max-h-24 shrink-0 overflow-y-auto border-b border-line py-2 text-sm wrap-anywhere text-warning">{catalog.length ? "Catalog may be out of date. " : "Catalog unavailable. "}{catalogError}</p>}
            <div ref={listRef} className="catalog-results scroll-region -mr-3 -ml-1 flex-[1_0_14rem] divide-y divide-line overflow-y-auto pr-3 pl-1 sm:-mr-5 sm:pr-5" aria-busy={controlsBusy}>
              {results.map(({ item, mod, provider, audience, requirements, release, recommended }, index) => {
                const installedHere = !!mod || !!provider;
                const chosen = !installedHere && selected.has(item.id);
                const confirmRemoval = removing === item.id;
                return (
                  <div key={item.id} className={`flex min-w-0 flex-wrap items-center gap-x-3 gap-y-2 py-3 ${chosen ? "bg-row" : "surface-row"}`}>
                    {!manage && (
                      installedHere ? <span className="grid size-8 shrink-0 place-items-center"><Check size={19} weight="bold" className="text-ink-muted" aria-hidden="true" /></span> : (
                        <label className="grid size-8 shrink-0 cursor-pointer place-items-center">
                          <input
                            type="checkbox"
                            disabled={controlsBusy}
                            checked={chosen}
                            aria-label={`Select ${item.name} for ${profileName}`}
                            onChange={() => onToggleCatalog(item.id)}
                            className="ring-focus size-[18px] cursor-pointer accent-accent disabled:opacity-45"
                          />
                        </label>
                      )
                    )}
                    <div className="min-w-0 grow basis-[min(21rem,75%)] wrap-anywhere">
                      <div className="flex min-w-0 flex-wrap items-center gap-x-3 gap-y-1">
                        <h3 className="min-w-0 text-[17px] leading-snug font-bold"><bdi>{item.name}</bdi></h3>
                        {audience === "client-only" ? <span className="text-[13px] text-ink-muted">Client only</span> : item.tags.length > 0 && <Pill tag={primaryTag(item.tags)} />}
                        <TrustBadge trust={item.trust ?? "flagged"} />
                      </div>
                      {!manage && item.summary && <p className="mt-0.5 text-sm leading-snug text-ink-dim">{item.summary}</p>}
                      <p className="mt-0.5 text-[13px] text-ink-muted">
                        <bdi className="font-mono">{item.repo}</bdi>
                        {item.latest && item.latest !== "latest" && !byRelease && ` · ${item.latest}`}
                        {byRelease && (release ? ` · ${release.tag} · ${release.publishedAt} · ${release.downloads.toLocaleString()} downloads` : " · No release data")}
                      </p>
                      {!manage && !installedHere && requirements.length > 0 && <p className="mt-0.5 text-sm">Requires {requirements.join(", ")}</p>}
                      {!manage && !installedHere && !!item.included?.length && <p className="mt-0.5 text-sm">Installs together: {item.included.join(", ")}.</p>}
                      {confirmRemoval && <p className="mt-1 text-warning">Remove from the catalog on this computer?</p>}
                    </div>
                    {manage ? (
                      <div className="ml-auto flex flex-wrap items-center justify-end gap-1.5">
                        {confirmRemoval ? (
                          <>
                            <button type="button" className={secondary} disabled={controlsBusy} onClick={() => setRemoving(null)}>Cancel</button>
                            <button type="button" className="ring-focus min-h-9 rounded-[5px] bg-control px-3 py-1.5 font-bold text-danger enabled:hover:bg-row disabled:opacity-45" disabled={controlsBusy} onClick={() => void runAction(async () => {
                              await onRemoveCatalog(item.id);
                              if (selected.has(item.id)) onToggleCatalog(item.id);
                            })}>{pending ? "Removing…" : "Remove"}</button>
                          </>
                        ) : (
                          <>
                            <button type="button" className={iconButton} disabled={controlsBusy || index === 0} onClick={() => void runAction(() => onMoveCatalog(item.id, "up"))} aria-label={`Move ${item.name} up`}><CaretUp size={16} weight="bold" /></button>
                            <button type="button" className={iconButton} disabled={controlsBusy || index === results.length - 1} onClick={() => void runAction(() => onMoveCatalog(item.id, "down"))} aria-label={`Move ${item.name} down`}><CaretDown size={16} weight="bold" /></button>
                            <button type="button" className={iconButton} disabled={controlsBusy} onClick={() => setRemoving(item.id)} aria-label={`Remove ${item.name} from catalog`}><TrashSimple size={18} className="text-danger" aria-hidden="true" /></button>
                          </>
                        )}
                      </div>
                    ) : installedHere ? (
                      <div className="ml-auto max-w-44 text-right text-sm wrap-anywhere text-ink-muted">
                        <span className={`text-[15px] font-bold ${provider || mod?.enabled ? "text-ink" : ""}`}>{provider ? "Included" : mod?.enabled ? "Installed" : "Disabled"}</span>
                        <p>{provider ? `With ${provider}` : mod?.version}</p>
                        {mod?.update && <p className="text-ink">Update: {mod.update}</p>}
                      </div>
                    ) : (
                      <div className="ml-auto flex flex-wrap items-center justify-end gap-2">
                        <button
                          type="button"
                          disabled={controlsBusy}
                          aria-label={`Review ${item.name} versions and files`}
                          className={recommended ? "ring-focus min-h-9 rounded-[5px] px-3 text-ink-dim enabled:hover:bg-control enabled:hover:text-ink disabled:opacity-45" : `${secondary} w-28`}
                          onClick={() => onReview(item)}
                        >{recommended ? "Versions" : "Review"}</button>
                        {recommended && (
                          <button
                            type="button"
                            disabled={controlsBusy}
                            aria-label={`Install ${item.name}`}
                            title={`Install the recommended release of ${item.name} and its required mods in ${profileName}`}
                            onClick={() => void runAction(() => onInstall(item))}
                            className={`${secondary} flex w-28 items-center justify-center gap-2`}
                          ><DownloadSimple size={18} aria-hidden="true" /> Install</button>
                        )}
                      </div>
                    )}
                  </div>
                );
              })}
              {!results.length && (
                <div className="flex flex-wrap items-center justify-between gap-3 py-5 text-ink-dim">
                  {catalog.length ? <p className="min-w-0 wrap-anywhere">No mods match {filters.query.trim() ? `“${filters.query.trim()}” and these filters` : "these filters"}.</p> : <p>No catalog entries to show. You can still choose a GitHub release or a local DLL.</p>}
                  {hasFilters && !manage && <button type="button" className={secondary} disabled={controlsBusy} onClick={resetFilters}>Show all mods</button>}
                </div>
              )}
            </div>
          </>
        ) : (
          <div className="shrink-0">
            {source === "GitHub" ? (
              <form id="github-mod" onSubmit={(event) => {
                event.preventDefault();
                if (target && !duplicate) void runAction(() => onAddUrl(url.trim().split(/[?#]/, 1)[0]));
              }}>
                <div className="grid items-center gap-4 py-5 md:grid-cols-2 md:gap-6">
                  <div>
                    <label htmlFor="mod-repo" className="flex items-center gap-2 text-[17px] font-bold"><GithubLogo size={21} aria-hidden="true" />GitHub repository or release URL</label>
                    <p id="mod-url-hint" className="mt-1 text-ink-dim">Enter owner/repository or paste an HTTPS link. You’ll review the exact file before installation.</p>
                  </div>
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
                    className="ring-focus control h-10 min-w-0 px-3 font-mono text-[13px] placeholder:text-ink-faint disabled:opacity-45"
                  />
                </div>
                <div id="mod-url-status" role="status" className="wrap-anywhere">
                  {url.trim() && !target && <p className="pb-4 text-warning">Use a github.com repository, release tag or release download link.</p>}
                  {target && (
                    <dl className="divide-y divide-line border-t border-line">
                      <div className="flex flex-wrap items-center justify-between gap-2 py-3">
                        <dt className="flex items-center gap-3 font-bold">Repository <TrustBadge trust={known?.item.trust ?? "flagged"} /></dt>
                        <dd className="font-mono text-sm"><bdi>{target.repo}</bdi></dd>
                      </div>
                      {target.requestedTag && <div className="flex flex-wrap justify-between gap-2 py-3"><dt className="font-bold">Tag</dt><dd className="font-mono text-sm"><bdi>{target.requestedTag}</bdi></dd></div>}
                      {target.requestedAsset && <div className="flex flex-wrap justify-between gap-2 py-3"><dt className="font-bold">File</dt><dd className="font-mono text-sm"><bdi>{target.requestedAsset}</bdi></dd></div>}
                    </dl>
                  )}
                  {duplicate && <p className="pb-4 text-warning">Already installed. Change its version from this profile’s mod list.</p>}
                </div>
                <p className="border-t border-line py-4 text-ink-dim">GitHub mods can appear in lobby codes. A catalog listing does not verify the publisher’s code.</p>
              </form>
            ) : (
              <>
                <div className="flex flex-wrap items-center justify-between gap-3 py-5">
                  <div className="min-w-0 grow basis-80">
                    <h3 className="flex items-center gap-2 text-[17px] font-bold"><FileArrowUp size={21} aria-hidden="true" />Install from this computer</h3>
                    <p className="mt-1 text-ink-dim">The file picker copies the DLL you choose into this profile. Cancel the picker to leave the profile unchanged.</p>
                  </div>
                  <p className="min-w-0 wrap-anywhere text-ink-muted md:max-w-[40%] md:text-right">Profile <bdi className="ml-2 font-bold text-ink">{profileName}</bdi></p>
                </div>
                <p className="flex items-start gap-2 border-y border-line py-4 text-warning"><Warning size={20} className="mt-0.5 shrink-0" aria-hidden="true" />A DLL runs code on your computer when you play. Only choose a file from a source you trust.</p>
                <p className="py-4 text-ink-dim">Local DLLs stay on this device and are not included in lobby codes. Other players will need their own copy if the mod is required.</p>
              </>
            )}
          </div>
        )}
        {actionError && <p role="alert" className="scroll-region max-h-24 shrink-0 overflow-y-auto border-t border-line py-2 text-sm wrap-anywhere text-danger">{actionError}</p>}
        <footer className="flex shrink-0 flex-wrap items-center justify-end gap-2.5 border-t border-line py-3">
          {source === "Catalog" && !manage && (
            <div className="mr-auto min-w-0 grow basis-64 text-[13px] text-ink-muted" role="status">
              <span className="block text-[15px] font-bold text-ink tabular-nums">{results.length}{results.length !== rows.length && ` of ${rows.length}`} {rows.length === 1 ? "mod" : "mods"}</span>
              {pending ? "Installing…" : unavailable.length ? (
                <button type="button" className="ring-focus min-h-6 rounded text-warning underline" disabled={controlsBusy} onClick={() => unavailable.forEach(onToggleCatalog)}>
                  Clear {unavailable.length} unavailable {unavailable.length === 1 ? "selection" : "selections"}
                </button>
              ) : selected.size ? `${selected.size} selected across all results` : "Install adds the recommended release, dependencies and BepInEx. Check mods to review together."}
            </div>
          )}
          {manage && <span role="status" className="mr-auto text-sm text-ink-muted">{pending ? "Saving catalog…" : "Changes save immediately."}</span>}
          <button type="button" className={secondary} disabled={controlsBusy} onClick={onClose}>Close</button>
          {source === "Catalog" && !manage && selected.size > 0 && <button type="button" className={primary} disabled={controlsBusy || !!unavailable.length} onClick={() => onReview()}>Review selection</button>}
          {source === "GitHub" && <button type="submit" form="github-mod" disabled={controlsBusy || !target || !!duplicate} className={primary}>{pending ? "Opening…" : "Choose release"}</button>}
          {source === "Local DLL" && <button type="button" className={primary} disabled={controlsBusy} onClick={() => void runAction(onAddLocal)}>{pending ? "Adding DLL…" : "Choose and install DLL"}</button>}
        </footer>
      </motion.div>
    </div>
  );
}
