import { useEffect, useRef, useState } from "react";
import { motion, useReducedMotion } from "motion/react";
import { Check, DownloadSimple, MagnifyingGlass, MapTrifold, TrashSimple, Warning, X } from "@phosphor-icons/react";
import { fetchLevelImposterBanner, inTauri, listLevelImposterMaps, searchLevelImposterMaps } from "../lib/bridge";
import type { LevelImposterMap } from "../lib/types";
import { useModalFocus } from "../lib/useModalFocus";

interface MapBrowserPanelProps {
  open: boolean;
  profileId: string;
  profileName: string;
  levelImposterInstalled: boolean;
  busy: boolean;
  onClose: () => void;
  onInstall: (maps: LevelImposterMap[]) => Promise<void>;
  onRemove: (mapIds: string[]) => Promise<void>;
}

const MAX_SELECTION = 32;
const MAX_BANNERS = 3;
const visibleBanners = new Map<HTMLImageElement, IntersectionObserver>();
let loadingBanners = 0;

async function loadBanner(image: HTMLImageElement) {
  const url = image.dataset.banner;
  if (!url || !/^https:\/\/firebasestorage\.googleapis\.com\/v0\/b\/levelimposter-347807\.appspot\.com\/o\/maps%2F/i.test(url)) return;
  loadingBanners++;
  try {
    const src = inTauri ? await fetchLevelImposterBanner(url) : url;
    if (!image.isConnected) return;
    image.src = src;
    await image.decode();
    image.style.opacity = "1";
  } catch {
    image.hidden = true;
  } finally {
    loadingBanners--;
    loadVisibleBanners();
  }
}

function loadVisibleBanners() {
  for (const [image, observer] of visibleBanners) {
    if (loadingBanners >= MAX_BANNERS) break;
    visibleBanners.delete(image);
    observer.unobserve(image);
    if (image.isConnected) void loadBanner(image);
  }
}

export function MapBrowserPanel(props: MapBrowserPanelProps) {
  return props.open ? <ProfileMaps key={props.profileId} {...props} /> : null;
}

function ProfileMaps({
  profileId,
  profileName,
  levelImposterInstalled,
  busy,
  onClose,
  onInstall,
  onRemove,
}: MapBrowserPanelProps) {
  const reduce = useReducedMotion();
  const modalRef = useRef<HTMLDivElement>(null);
  const searchRef = useRef<HTMLInputElement>(null);
  const resultsRef = useRef<HTMLDivElement>(null);
  const pendingRef = useRef(false);
  const [view, setView] = useState<"Browse" | "Installed" | "Selected">("Browse");
  const [query, setQuery] = useState("");
  const [results, setResults] = useState<LevelImposterMap[] | null>(null);
  const [installedIds, setInstalledIds] = useState<Set<string> | null>(null);
  const [selectedMaps, setSelectedMaps] = useState<LevelImposterMap[]>([]);
  const [removingId, setRemovingId] = useState<string | null>(null);
  const [pending, setPending] = useState(false);
  const [searchAttempt, setSearchAttempt] = useState(0);
  const [listAttempt, setListAttempt] = useState(0);
  const [searchError, setSearchError] = useState<string | null>(null);
  const [listError, setListError] = useState<string | null>(null);
  const [actionError, setActionError] = useState<string | null>(null);
  const controlsBusy = busy || pending;
  const canChange = !controlsBusy && installedIds !== null;
  const term = query.trim();
  const close = () => {
    if (busy || pendingRef.current) return;
    if (removingId) setRemovingId(null);
    else if (view === "Selected") setView("Browse");
    else onClose();
  };
  useModalFocus(true, modalRef, close);

  useEffect(() => {
    let active = true;
    setListError(null);
    void listLevelImposterMaps(profileId)
      .then((ids) => {
        if (!active) return;
        const installed = new Set(ids.map((id) => id.toLowerCase()));
        setInstalledIds(installed);
        setSelectedMaps((current) => current.filter((map) => !installed.has(map.id)));
      })
      .catch((reason: unknown) => {
        if (active) setListError(reason instanceof Error ? reason.message : String(reason));
      });
    return () => { active = false; };
  }, [profileId, listAttempt]);

  useEffect(() => {
    let active = true;
    setResults(null);
    setSearchError(null);
    const timeout = window.setTimeout(() => {
      void searchLevelImposterMaps(term)
        .then((maps) => {
          if (!active) return;
          const unique = new Map<string, LevelImposterMap>();
          for (const map of maps) {
            const id = map.id.toLowerCase();
            if (!unique.has(id)) unique.set(id, id === map.id ? map : { ...map, id });
          }
          setResults([...unique.values()]);
          if (resultsRef.current) resultsRef.current.scrollTop = 0;
        })
        .catch((reason: unknown) => {
          if (active) setSearchError(reason instanceof Error ? reason.message : String(reason));
        });
    }, term ? 300 : 0);
    return () => {
      active = false;
      window.clearTimeout(timeout);
    };
  }, [term, searchAttempt]);

  useEffect(() => {
    const root = resultsRef.current;
    if (!root || !results?.length) return;
    const images = root.querySelectorAll<HTMLImageElement>("img[data-banner]");
    let active = true;
    const observer = new IntersectionObserver((entries) => {
      if (!active) return;
      for (const entry of entries) {
        const image = entry.target as HTMLImageElement;
        if (entry.isIntersecting) visibleBanners.set(image, observer);
        else visibleBanners.delete(image);
      }
      loadVisibleBanners();
    }, { root });
    for (const image of images) observer.observe(image);
    return () => {
      active = false;
      observer.disconnect();
      for (const image of images) visibleBanners.delete(image);
    };
  }, [results]);

  const changeMaps = async (removeId?: string) => {
    if (!canChange || pendingRef.current || (!removeId && !selectedMaps.length)) return;
    pendingRef.current = true;
    setPending(true);
    setActionError(null);
    try {
      if (removeId) {
        await onRemove([removeId]);
        setRemovingId(null);
        setInstalledIds(null);
        setListAttempt((value) => value + 1);
      } else {
        await onInstall(selectedMaps);
      }
    } catch (reason) {
      const detail = reason instanceof Error ? reason.message : String(reason);
      setActionError(`${removeId ? "Map removal" : "Map download"} failed: ${detail}`);
    } finally {
      pendingRef.current = false;
      setPending(false);
    }
  };

  const selected = new Set(selectedMaps.map((map) => map.id));
  const available = results?.filter((map) => !installedIds?.has(map.id)) ?? [];
  const remaining = MAX_SELECTION - selected.size;
  const additions = available.filter((map) => !selected.has(map.id)).slice(0, remaining);
  const clearResults = additions.length === 0 && available.some((map) => selected.has(map.id));
  const toggle = (map: LevelImposterMap) => {
    setActionError(null);
    setSelectedMaps((current) => {
      if (current.some((entry) => entry.id === map.id)) return current.filter((entry) => entry.id !== map.id);
      if (current.length >= MAX_SELECTION || installedIds?.has(map.id)) return current;
      return [...current, map];
    });
  };
  const clearSearch = () => {
    setQuery("");
    searchRef.current?.focus();
  };
  const knownMaps = new Map(results?.map((map) => [map.id, map]));
  const primary = "ring-focus accent-grad flex items-center gap-2 rounded-lg px-4 py-2.5 text-sm font-semibold text-[#0d0820] disabled:opacity-45";
  const secondary = "ring-focus glass rounded-lg px-3 py-2 text-[13px] font-semibold text-ink hover:bg-white/10 disabled:opacity-45";
  const iconButton = "ring-focus grid size-8 shrink-0 place-items-center rounded-lg text-ink-muted hover:bg-white/10 hover:text-ink disabled:opacity-40";

  return (
    <div className="fixed inset-0 z-50 flex items-center justify-center bg-black/55 p-4" onClick={(event) => {
      if (event.target === event.currentTarget) close();
    }}>
      <motion.div
        ref={modalRef}
        role="dialog"
        aria-modal="true"
        aria-label={`Browse LevelImposter maps for ${profileName}`}
        tabIndex={-1}
        initial={reduce ? false : { opacity: 0, y: 6 }}
        animate={{ opacity: 1, y: 0 }}
        transition={{ duration: 0.14 }}
        className="glass-strong flex h-[670px] max-h-full w-[820px] min-w-0 max-w-full flex-col overflow-hidden rounded-2xl text-sm text-ink"
      >
        <header className="shrink-0 border-b border-white/10 px-5 pt-4">
          <div className="flex min-w-0 items-center gap-3">
            <MapTrifold size={22} className="shrink-0 text-accent" />
            <h2 className="shrink-0 text-[21px] font-semibold">Community maps</h2>
            <p className="min-w-0 flex-1 truncate text-ink-muted" title={profileName}>for <bdi className="font-semibold text-accent">{profileName}</bdi></p>
            <button type="button" onClick={onClose} disabled={controlsBusy} aria-label="Close map browser" className={iconButton}><X size={17} weight="bold" /></button>
          </div>
          <div role="group" aria-label="Map lists" className="mt-2 flex flex-wrap items-center gap-x-5">
            {(["Browse", "Installed", "Selected"] as const).map((name) => (
              <button
                key={name}
                type="button"
                aria-pressed={view === name}
                disabled={controlsBusy}
                onClick={() => { setView(name); setRemovingId(null); }}
                className={`ring-focus border-b-2 px-1 py-2.5 font-medium disabled:opacity-50 ${name === view ? "border-accent text-accent" : "border-transparent text-ink-muted hover:text-ink"}`}
              >
                {name}{name === "Installed" && installedIds ? ` (${installedIds.size})` : name === "Selected" ? ` (${selected.size})` : ""}
              </button>
            ))}
            <span className="ml-auto text-[13px] text-ink-muted">LevelImposter</span>
          </div>
        </header>
        {listError ? (
          <div className="flex shrink-0 items-center gap-3 bg-red-300/10 px-5 py-2">
            <p role="alert" className="scroll-region max-h-24 flex-1 overflow-y-auto text-[13px] wrap-anywhere text-red-200">Could not read installed maps: {listError}</p>
            <button type="button" className={secondary} disabled={controlsBusy} onClick={() => setListAttempt((value) => value + 1)}>Retry installed maps</button>
          </div>
        ) : !installedIds && <p role="status" className="px-5 py-2 text-[13px] text-ink-muted">Checking installed maps…</p>}
        <div className={view === "Browse" ? "flex min-h-0 flex-1 flex-col" : "hidden"}>
          <div className="flex shrink-0 items-center gap-3 px-5 pt-3">
            <div className="glass flex min-w-0 flex-1 items-center gap-2 rounded-lg px-3 focus-within:border-accent">
              <MagnifyingGlass size={16} className="shrink-0 text-ink-muted" />
              <input
                ref={searchRef}
                data-autofocus
                value={query}
                onChange={(event) => setQuery(event.target.value)}
                onKeyDown={(event) => {
                  if (event.key === "Enter" && !event.nativeEvent.isComposing && searchError) setSearchAttempt((value) => value + 1);
                }}
                maxLength={128}
                placeholder="Search by map or creator"
                aria-label="Search LevelImposter maps"
                className="min-w-0 flex-1 bg-transparent py-2 text-ink outline-none placeholder:text-ink-faint"
              />
              {query && <button type="button" onClick={clearSearch} className={iconButton} aria-label="Clear map search"><X size={14} /></button>}
            </div>
            <button type="button" className={secondary} disabled={!canChange || (!additions.length && !clearResults)} onClick={() => {
              if (clearResults) {
                setSelectedMaps(selectedMaps.filter((map) => !knownMaps.has(map.id)));
              } else {
                setSelectedMaps([...selectedMaps, ...additions]);
              }
            }}>{clearResults ? "Clear results" : additions.length ? `Select ${additions.length} results` : "Select results"}</button>
          </div>
          <div className="flex shrink-0 flex-wrap items-center justify-between gap-2 border-b border-white/10 px-5 py-2 text-[13px] text-ink-muted">
            <span role="status">{results ? `${results.length} ${term ? "results" : "top maps"}` : searchError ? "Search unavailable" : "Searching community maps…"}</span>
            <span>Searches go to LevelImposter’s search service.</span>
          </div>
          <div ref={resultsRef} className="scroll-region flex-1 divide-y divide-white/10 overflow-y-auto" aria-busy={!results && !searchError}>
            {searchError && (
              <div className="px-5 py-6">
                <p role="alert" className="wrap-anywhere text-red-200">Could not load maps: {searchError}</p>
                <p className="mt-1 text-ink-muted">Check your connection or try a shorter search. You can still manage installed maps.</p>
                <button type="button" className={`${secondary} mt-3`} onClick={() => setSearchAttempt((value) => value + 1)}>Retry search</button>
              </div>
            )}
            {results?.map((map) => {
              const installed = installedIds?.has(map.id);
              const checked = selected.has(map.id);
              return (
                <button
                  key={map.id}
                  type="button"
                  onClick={() => toggle(map)}
                  disabled={!canChange || installed || (!checked && !remaining)}
                  aria-pressed={checked}
                  aria-label={`${installed ? "Installed" : checked ? "Selected" : "Select"} ${map.name} by ${map.authorName || "Unknown creator"}`}
                  className={`ring-focus flex w-full min-w-0 items-center gap-4 px-5 py-3 text-left focus-visible:-outline-offset-3 disabled:opacity-65 ${checked ? "bg-accent/10" : "enabled:hover:bg-white/[0.045]"}`}
                >
                  <span className="relative grid h-16 w-28 shrink-0 place-items-center overflow-hidden rounded-lg bg-white/[0.06] text-ink-faint max-[540px]:hidden">
                    <MapTrifold size={23} />
                    {map.thumbnailUrl && <img key={map.thumbnailUrl} data-banner={map.thumbnailUrl} alt="" referrerPolicy="no-referrer" className="absolute inset-0 h-full w-full object-cover opacity-0" />}
                  </span>
                  <span className="min-w-0 flex-1">
                    <bdi className="block truncate text-[15px] font-semibold" title={map.name}>{map.name}</bdi>
                    <span className="block truncate text-[13px] text-ink-muted" title={map.authorName}>by <bdi>{map.authorName || "Unknown creator"}</bdi></span>
                    {map.description && <span className="mt-0.5 line-clamp-2 text-[13px] leading-snug wrap-anywhere text-ink-muted" title={map.description}>{map.description}</span>}
                  </span>
                  {installed ? <span className="text-[13px] font-medium text-ink-muted">Installed</span> : <span className={`grid size-5 shrink-0 place-items-center rounded border ${checked ? "border-accent bg-accent text-[#0d0820]" : "border-white/40"}`}>{checked && <Check size={14} weight="bold" />}</span>}
                </button>
              );
            })}
            {results?.length === 0 && (
              <div className="px-5 py-10 text-center text-ink-muted">
                <p className="wrap-anywhere">{term ? `No maps matched “${term}”. Try part of a name or the creator.` : "No top maps to show. Try searching by name."}</p>
                {term && <button type="button" className={`${secondary} mt-3`} onClick={clearSearch}>Show top maps</button>}
              </div>
            )}
          </div>
        </div>
        {view === "Installed" && (
          <section className="scroll-region flex-1 divide-y divide-white/10 overflow-y-auto" aria-label="Installed LevelImposter maps">
            {installedIds?.size === 0 && <p className="px-5 py-10 text-center text-ink-muted">No maps installed in this profile. Browse maps to add one.</p>}
            {installedIds && [...installedIds].map((id) => {
              const map = knownMaps.get(id);
              const confirmRemoval = removingId === id;
              return (
                <div key={id} className="flex min-w-0 items-center gap-3 px-5 py-3">
                  <div className="min-w-0 flex-1 wrap-anywhere">
                    {map && <p className="font-semibold"><bdi>{map.name}</bdi> <span className="font-normal text-ink-muted">by {map.authorName || "Unknown creator"}</span></p>}
                    <p className="font-mono text-xs text-ink-muted">{id}</p>
                    {confirmRemoval && <p className="mt-1 text-amber-200">Remove this map from <bdi>{profileName}</bdi>?{levelImposterInstalled && " LevelImposter will stay installed."}</p>}
                  </div>
                  {confirmRemoval && <button type="button" className={secondary} disabled={controlsBusy} onClick={() => setRemovingId(null)}>Cancel</button>}
                  <button type="button" className="ring-focus flex shrink-0 items-center gap-1.5 rounded-lg px-3 py-2 text-[13px] font-semibold text-red-200 hover:bg-red-300/10 disabled:opacity-45" disabled={!canChange} aria-label={`${confirmRemoval ? "Confirm removal of" : "Remove"} ${map?.name || id}`} onClick={() => {
                    if (confirmRemoval) void changeMaps(id);
                    else { setActionError(null); setRemovingId(id); }
                  }}><TrashSimple size={16} />{confirmRemoval ? pending ? "Removing…" : "Confirm removal" : "Remove"}</button>
                </div>
              );
            })}
          </section>
        )}
        {view === "Selected" && (
          <section className="scroll-region flex-1 divide-y divide-white/10 overflow-y-auto" aria-label="Selected maps">
            {selected.size ? (
              <div className="space-y-2 px-5 py-3">
                <p className="wrap-anywhere text-ink-muted">These map IDs will be added to <bdi className="font-semibold text-ink">{profileName}</bdi> and included in its lobby codes.</p>
                {!levelImposterInstalled && <p className="flex items-start gap-2 text-amber-200"><Warning size={18} weight="fill" className="mt-0.5 shrink-0" />This also installs DigiWorm0/LevelImposter and required dependencies such as Reactor. Versions are chosen at download time, not pinned here. Mods run code on your computer. Continue only if you trust these sources.</p>}
              </div>
            ) : <p className="px-5 py-10 text-center text-ink-muted">No maps selected. Browse maps and choose up to {MAX_SELECTION}.</p>}
            {selectedMaps.map((map) => (
              <div key={map.id} className="flex min-w-0 items-center gap-3 px-5 py-3">
                <div className="min-w-0 flex-1 wrap-anywhere">
                  <p className="font-semibold"><bdi>{map.name}</bdi> <span className="font-normal text-ink-muted">by <bdi>{map.authorName || "Unknown creator"}</bdi></span></p>
                  <p className="mt-0.5 font-mono text-xs text-ink-muted">{map.id}</p>
                </div>
                <button type="button" className={iconButton} disabled={controlsBusy} aria-label={`Deselect ${map.name}`} onClick={() => toggle(map)}><X size={16} /></button>
              </div>
            ))}
          </section>
        )}
        {actionError && <p role="alert" className="scroll-region max-h-24 shrink-0 overflow-y-auto bg-red-300/10 px-5 py-2 text-[13px] wrap-anywhere text-red-200">{actionError}</p>}
        <footer className="flex shrink-0 flex-wrap items-center justify-end gap-2 border-t border-white/10 px-5 py-3">
          <div className="mr-auto text-[13px] text-ink-muted" role="status">
            <span className="font-semibold text-ink">{selected.size} of {MAX_SELECTION} selected</span>{!remaining && " · Limit reached"}
            {!levelImposterInstalled && view !== "Selected" && <p className="text-amber-200">Downloading also installs LevelImposter and its dependencies.</p>}
          </div>
          {view === "Selected" ? (
            <>
              <button type="button" className={secondary} disabled={controlsBusy} onClick={() => setView("Browse")}>Back</button>
              <button type="button" className={primary} disabled={!canChange || !selected.size} onClick={() => void changeMaps()}>
                <DownloadSimple size={16} weight="bold" />{pending ? "Downloading…" : `Download ${selected.size} map${selected.size === 1 ? "" : "s"}`}
              </button>
            </>
          ) : (
            <>
              <button type="button" className={secondary} disabled={controlsBusy} onClick={onClose}>Close</button>
              <button type="button" className={primary} disabled={!canChange || !selected.size} onClick={() => { setView("Selected"); setRemovingId(null); }}>Review maps</button>
            </>
          )}
        </footer>
      </motion.div>
    </div>
  );
}
