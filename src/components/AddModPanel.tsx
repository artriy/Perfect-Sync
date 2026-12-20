import { useRef, useState } from "react";
import { motion, useReducedMotion } from "motion/react";
import { CaretDown, CaretUp, Check, FileArrowUp, GithubLogo, MagnifyingGlass, MapTrifold, Plus, TrashSimple, Warning, X } from "@phosphor-icons/react";
import { Pill, primaryTag } from "./Pill";
import { TrustBadge } from "./TrustBadge";
import { parseGithubUrl } from "../lib/github";
import type { CatalogItem } from "../lib/types";
import { useModalFocus } from "../lib/useModalFocus";

interface AddModPanelProps {
  open: boolean;
  profileId?: string;
  profileName: string;
  busy?: boolean;
  catalog: CatalogItem[];
  catalogError?: string | null;
  onClose: () => void;
  installedIds: string[];
  selectedIds: string[];
  onToggleCatalog: (id: string) => void;
  onReview: () => void;
  onBrowseMaps: () => void;
  onAddUrl: (url: string) => Promise<void>;
  onAddLocal: () => Promise<void>;
  onRemoveCatalog: (id: string) => Promise<void>;
  onMoveCatalog: (id: string, dir: "up" | "down") => Promise<void>;
}

const sources = ["Catalog", "GitHub", "Local DLL"] as const;
type Source = typeof sources[number];

export function AddModPanel(props: AddModPanelProps) {
  return props.open ? <ModSources key={props.profileId ?? props.profileName} {...props} /> : null;
}

function ModSources({
  profileName,
  busy,
  catalog,
  catalogError,
  installedIds,
  selectedIds,
  onClose,
  onToggleCatalog,
  onReview,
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
  const [query, setQuery] = useState("");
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
  const search = (value: string) => {
    setQuery(value);
    if (listRef.current) listRef.current.scrollTop = 0;
  };
  const installed = new Set(installedIds.map((id) => id.toLowerCase()));
  const isInstalled = (item: CatalogItem) => installed.has(item.id.toLowerCase()) || installed.has(item.repo.toLowerCase());
  const selected = new Set(selectedIds);
  const unavailable = selectedIds.filter((id) => !catalog.some((item) => item.id === id && !isInstalled(item)));
  const terms = query.trim().toLowerCase().split(/\s+/);
  const results = manage || !query.trim() ? catalog : catalog.filter((item) => {
    const text = `${item.name} ${item.repo} ${item.summary} ${item.tags.join(" ")} ${item.included?.join(" ") ?? ""}`.toLowerCase();
    return terms.every((term) => text.includes(term));
  });
  const target = source === "GitHub" ? parseGithubUrl(url) : null;
  const known = target && catalog.find((item) => item.repo.toLowerCase() === target.repo.toLowerCase());
  const duplicate = target && (installed.has(target.repo.toLowerCase()) || (known && isInstalled(known)));
  const primary = "ring-focus accent-grad rounded-lg px-4 py-2.5 text-sm font-semibold text-[#0d0820] disabled:opacity-45";
  const secondary = "ring-focus glass rounded-lg px-3 py-2 text-[13px] font-semibold text-ink hover:bg-white/10 disabled:opacity-45";
  const iconButton = "ring-focus grid size-8 shrink-0 place-items-center rounded-lg text-ink-muted hover:bg-white/10 hover:text-ink disabled:opacity-40";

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
        className="glass-strong flex h-[650px] max-h-full w-[760px] min-w-0 max-w-full flex-col overflow-hidden rounded-2xl text-sm text-ink"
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
            <div className="flex shrink-0 items-center gap-3 border-b border-white/10 px-5 py-3">
              {manage ? (
                <p className="flex-1 text-[13px] text-ink-muted">Catalog changes apply to all profiles. Removing an entry won’t uninstall the mod.</p>
              ) : (
                <div className="glass flex min-w-0 flex-1 items-center gap-2 rounded-lg px-3 focus-within:border-accent">
                  <MagnifyingGlass size={16} className="shrink-0 text-ink-muted" />
                  <input
                    data-autofocus
                    ref={searchRef}
                    value={query}
                    onChange={(event) => search(event.target.value)}
                    placeholder="Search names, repositories or tags"
                    aria-label="Search catalog"
                    className="min-w-0 flex-1 bg-transparent py-2 text-ink outline-none placeholder:text-ink-faint"
                  />
                  {query && <button type="button" className={iconButton} aria-label="Clear catalog search" onClick={() => { search(""); searchRef.current?.focus(); }}><X size={14} /></button>}
                </div>
              )}
              <span role="status" className="shrink-0 text-[13px] text-ink-muted">{results.length} {results.length === 1 ? "mod" : "mods"}</span>
              <button type="button" className={secondary} disabled={controlsBusy} aria-pressed={manage} aria-label={manage ? "Finish managing catalog" : "Manage catalog order and entries"} onClick={() => {
                setManage(!manage);
                setRemoving(null);
                setActionError(null);
              }}>{manage ? "Done" : "Manage"}</button>
            </div>
            {catalogError && <p role="alert" className="scroll-region max-h-24 shrink-0 overflow-y-auto bg-amber-200/5 px-5 py-2 text-[13px] wrap-anywhere text-amber-200">{catalog.length ? "Catalog may be out of date. " : "Catalog unavailable. "}{catalogError}</p>}
            <div ref={listRef} className="scroll-region flex-1 divide-y divide-white/10 overflow-y-auto" aria-busy={controlsBusy}>
              {results.map((item, index) => {
                const installedHere = isInstalled(item);
                const chosen = !installedHere && selected.has(item.id);
                const confirmRemoval = removing === item.id;
                return (
                  <div key={item.id} className={`flex min-w-0 items-center gap-4 px-5 py-3 ${chosen ? "bg-accent/10" : "hover:bg-white/[0.025]"}`}>
                    <div className="min-w-0 flex-1">
                      <div className="flex min-w-0 flex-wrap items-center gap-2">
                        <h3 className="min-w-0 text-[15px] font-semibold wrap-anywhere"><bdi>{item.name}</bdi></h3>
                        {item.tags.length > 0 && <Pill tag={primaryTag(item.tags)} />}
                        <TrustBadge trust={item.trust ?? "flagged"} />
                      </div>
                      <p className="mt-0.5 font-mono text-xs wrap-anywhere text-ink-muted"><bdi>{item.repo}</bdi>{item.latest && item.latest !== "latest" && ` · ${item.latest}`}</p>
                      {!manage && item.summary && <p className="mt-1 text-[13px] leading-snug wrap-anywhere text-ink-muted">{item.summary}</p>}
                      {!manage && !!item.included?.length && <p className="mt-1 text-[13px] leading-snug wrap-anywhere text-accent">Installs together: {item.included.join(", ")}.</p>}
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
                    ) : (
                      <button
                        type="button"
                        disabled={controlsBusy || installedHere}
                        aria-pressed={chosen}
                        aria-label={installedHere ? `${item.name} is already installed` : chosen ? `Remove ${item.name} from selection` : `Select ${item.name} for ${profileName}`}
                        onClick={() => onToggleCatalog(item.id)}
                        className={`ring-focus flex w-26 shrink-0 items-center justify-center gap-1 rounded-lg border py-2 text-[13px] font-semibold disabled:opacity-60 ${chosen ? "border-accent/50 text-accent" : "border-white/15 enabled:hover:bg-white/10"}`}
                      >
                        {installedHere ? "Installed" : chosen ? <><Check size={15} weight="bold" /> Selected</> : <><Plus size={15} weight="bold" /> Select</>}
                      </button>
                    )}
                  </div>
                );
              })}
              {!results.length && (
                <div className="px-6 py-10 text-center text-ink-muted">
                  {catalog.length ? <p className="mb-3 wrap-anywhere">No matches for “{query.trim()}”. Try a shorter name or a tag like “map”.</p> : <p className="mb-3">No catalog entries to show. You can still choose a GitHub release or a local DLL.</p>}
                  {query && !manage && <button type="button" className={secondary} onClick={() => { search(""); searchRef.current?.focus(); }}>Clear search</button>}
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
                  {target && <div className="flex flex-wrap items-center gap-2"><bdi className="font-mono">{target.repo}</bdi><TrustBadge trust={known?.trust ?? "flagged"} /></div>}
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
              ) : selected.size ? `${selected.size} selected across all results` : "Select mods to review versions and dependencies."}
            </div>
          )}
          {manage && <span role="status" className="mr-auto text-[13px] text-ink-muted">{pending ? "Saving catalog…" : "Changes save immediately."}</span>}
          <button type="button" className={secondary} disabled={controlsBusy} onClick={onClose}>Close</button>
          {source === "Catalog" && !manage && <button type="button" className={primary} disabled={controlsBusy || !selected.size || !!unavailable.length} onClick={onReview}>Review selection</button>}
          {source === "GitHub" && <button type="submit" form="github-mod" disabled={controlsBusy || !target || !!duplicate} className={primary}>{pending ? "Opening…" : "Choose release"}</button>}
          {source === "Local DLL" && <button type="button" className={primary} disabled={controlsBusy} onClick={() => void runAction(onAddLocal)}>{pending ? "Adding DLL…" : "Choose and install DLL"}</button>}
        </footer>
      </motion.div>
    </div>
  );
}
