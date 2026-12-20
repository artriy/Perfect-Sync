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
  const reviewRef = useRef<HTMLElement>(null);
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
  const backToBrowse = () => {
    setView("Browse");
    window.requestAnimationFrame(() => searchRef.current?.focus());
  };
  const close = () => {
    if (busy || pendingRef.current) return;
    if (removingId) setRemovingId(null);
    else if (view === "Selected") backToBrowse();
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
  const primary = "ring-focus primary flex min-h-10 items-center gap-2 px-4 py-2 font-bold disabled:opacity-45";
  const secondary = "ring-focus control min-h-9 px-3 py-1.5 font-semibold disabled:opacity-45";
  const iconButton = "ring-focus grid size-9 shrink-0 place-items-center rounded-[5px] text-ink-dim enabled:hover:bg-hover enabled:hover:text-ink disabled:opacity-40";
  const mapList = "scroll-region -mr-3 -ml-1 flex-[1_0_14rem] divide-y divide-line overflow-y-auto pr-3 pl-1 sm:-mr-5 sm:pr-5";

  return (
    <div className="fixed inset-0 z-50 flex items-center justify-center bg-black/60 p-2 sm:p-4" onClick={(event) => {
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
        transition={{ duration: 0.18, ease: [0.23, 1, 0.32, 1] }}
        className="panel scroll-region flex h-[820px] max-h-full w-full max-w-[1040px] flex-col overflow-y-auto px-4 text-[15px] sm:px-6"
      >
        <header className="flex shrink-0 flex-wrap items-center gap-3 border-b border-line py-4">
          <div className="min-w-0 flex-1">
            <h2 className="text-[23px] leading-tight font-bold">Community maps</h2>
            <p className="truncate text-sm text-ink-muted" title={profileName}>LevelImposter for <bdi>{profileName}</bdi></p>
          </div>
          <div role="group" aria-label="Map lists" className="segment max-md:order-last max-md:w-full">
            {(["Browse", "Installed", "Selected"] as const).map((name) => (
              <button
                key={name}
                type="button"
                aria-pressed={view === name}
                disabled={controlsBusy}
                onClick={() => { setView(name); setRemovingId(null); }}
                className="ring-focus min-h-8 grow px-2 tabular-nums disabled:opacity-50 md:px-4"
              >
                {name}{name === "Installed" && installedIds ? ` (${installedIds.size})` : name === "Selected" ? ` (${selected.size})` : ""}
              </button>
            ))}
          </div>
          <button type="button" onClick={onClose} disabled={controlsBusy} aria-label="Close map browser" className={iconButton}><X size={23} aria-hidden="true" /></button>
        </header>
        {listError ? (
          <div className="flex shrink-0 flex-wrap items-center gap-3 border-b border-line py-3">
            <p role="alert" className="scroll-region max-h-24 grow basis-60 overflow-y-auto text-sm wrap-anywhere text-danger">Could not read installed maps: {listError}</p>
            <button type="button" className={secondary} disabled={controlsBusy} onClick={() => setListAttempt((value) => value + 1)}>Retry installed maps</button>
          </div>
        ) : !installedIds && <p role="status" className="shrink-0 border-b border-line py-3 text-sm text-ink-muted">Checking installed maps…</p>}
        <div className={view === "Browse" ? "flex min-h-0 flex-[1_0_20rem] flex-col max-sm:basis-[24rem]" : "hidden"}>
          <div className="flex shrink-0 flex-wrap items-center gap-2.5 pt-3.5">
            <div className="relative min-w-0 grow basis-64">
              <MagnifyingGlass size={18} className="pointer-events-none absolute top-1/2 left-3 -translate-y-1/2 text-ink-muted" aria-hidden="true" />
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
                className="ring-focus control h-9 w-full pr-9 pl-10 placeholder:text-ink-faint"
              />
              {query && <button type="button" onClick={clearSearch} className={`${iconButton} absolute top-0 right-0`} aria-label="Clear map search"><X size={16} aria-hidden="true" /></button>}
            </div>
            <button type="button" className={secondary} disabled={!canChange || (!additions.length && !clearResults)} onClick={() => {
              if (clearResults) {
                setSelectedMaps(selectedMaps.filter((map) => !knownMaps.has(map.id)));
              } else {
                setSelectedMaps([...selectedMaps, ...additions]);
              }
            }}>{clearResults ? "Clear results" : additions.length ? `Select ${additions.length} results` : "Select results"}</button>
          </div>
          <div className="flex shrink-0 flex-wrap items-center justify-between gap-x-3 gap-y-1 border-b border-line py-2.5 text-[13px] text-ink-muted">
            <span role="status" className="font-semibold text-ink-dim tabular-nums">{results ? `${results.length} ${term ? "results" : "top maps"}` : searchError ? "Search unavailable" : "Searching community maps…"}</span>
            <span>Searches go to LevelImposter’s search service.</span>
          </div>
          <div ref={resultsRef} className={mapList} aria-busy={!results && !searchError}>
            {searchError && (
              <div className="flex flex-wrap items-center justify-between gap-3 py-5">
                <div className="min-w-0 grow basis-80">
                  <p role="alert" className="wrap-anywhere text-danger">Could not load maps: {searchError}</p>
                  <p className="mt-1 text-ink-dim">Check your connection or try a shorter search. You can still manage installed maps.</p>
                </div>
                <button type="button" className={secondary} onClick={() => setSearchAttempt((value) => value + 1)}>Retry search</button>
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
                  className={`ring-focus flex w-full min-w-0 items-center gap-3 py-3 text-left focus-visible:-outline-offset-3 enabled:hover:bg-control sm:gap-4 ${checked ? "bg-row" : ""} ${installed ? "" : "disabled:opacity-60"}`}
                >
                  <span className="relative grid h-14 w-24 shrink-0 place-items-center overflow-hidden rounded-[5px] bg-control text-ink-muted max-[540px]:hidden sm:h-16 sm:w-28">
                    <MapTrifold size={23} aria-hidden="true" />
                    {map.thumbnailUrl && <img key={map.thumbnailUrl} data-banner={map.thumbnailUrl} alt="" referrerPolicy="no-referrer" className="absolute inset-0 h-full w-full object-cover opacity-0" />}
                  </span>
                  <span className="min-w-0 flex-1 wrap-anywhere">
                    <span className="flex flex-wrap items-baseline gap-x-2">
                      <bdi className="text-[17px] leading-snug font-bold">{map.name}</bdi>
                      <span className="text-sm text-ink-muted">by <bdi>{map.authorName || "Unknown creator"}</bdi></span>
                    </span>
                    {map.description && <span className="mt-0.5 line-clamp-2 text-sm leading-snug text-ink-dim" title={map.description}>{map.description}</span>}
                  </span>
                  {installed ? <span className="font-semibold text-ink-muted">Installed</span> : <span className={`mr-2 grid size-5 shrink-0 place-items-center rounded-[4px] border ${checked ? "border-accent bg-accent text-on-accent" : "border-ink-muted"}`}>{checked && <Check size={15} weight="bold" aria-hidden="true" />}</span>}
                </button>
              );
            })}
            {results?.length === 0 && (
              <div className="flex flex-wrap items-center justify-between gap-3 py-5 text-ink-dim">
                <p className="min-w-0 wrap-anywhere">{term ? `No maps matched “${term}”. Try part of a name or the creator.` : "No top maps to show. Try searching by name."}</p>
                {term && <button type="button" className={secondary} onClick={clearSearch}>Show top maps</button>}
              </div>
            )}
          </div>
        </div>
        {view === "Installed" && (
          <section className={mapList} aria-label="Installed LevelImposter maps">
            {installedIds?.size === 0 && <p className="py-5 text-ink-dim">No maps installed in this profile. Browse maps to add one.</p>}
            {installedIds && [...installedIds].map((id) => {
              const map = knownMaps.get(id);
              const confirmRemoval = removingId === id;
              return (
                <div key={id} className="surface-row flex min-w-0 flex-wrap items-center gap-3 py-3.5">
                  <div className="min-w-0 grow basis-72 wrap-anywhere">
                    {map && <p className="text-[17px] font-bold"><bdi>{map.name}</bdi> <span className="text-sm font-normal text-ink-muted">by <bdi>{map.authorName || "Unknown creator"}</bdi></span></p>}
                    <p className={`font-mono ${map ? "text-[13px] text-ink-muted" : "text-sm"}`}>{id}</p>
                    {confirmRemoval && <p className="mt-1 text-warning">Remove this map from <bdi>{profileName}</bdi>?{levelImposterInstalled && " LevelImposter will stay installed."}</p>}
                  </div>
                  <div className="ml-auto flex flex-wrap items-center justify-end gap-2">
                    {confirmRemoval && <button type="button" className={secondary} disabled={controlsBusy} onClick={() => setRemovingId(null)}>Cancel</button>}
                    <button type="button" className="ring-focus flex min-h-9 items-center gap-2 rounded-[5px] bg-control px-3 py-1.5 font-semibold text-danger enabled:hover:bg-row disabled:opacity-45" disabled={!canChange} aria-label={`${confirmRemoval ? "Confirm removal of" : "Remove"} ${map?.name || id}`} onClick={() => {
                      if (confirmRemoval) void changeMaps(id);
                      else { setActionError(null); setRemovingId(id); }
                    }}><TrashSimple size={18} aria-hidden="true" />{confirmRemoval ? pending ? "Removing…" : "Confirm removal" : "Remove"}</button>
                  </div>
                </div>
              );
            })}
          </section>
        )}
        {view === "Selected" && (
          <section ref={reviewRef} tabIndex={0} className={`${mapList} focus-visible:-outline-offset-3`} aria-label="Selected maps">
            {selected.size ? (
              <div className="space-y-2 py-4">
                <p className="wrap-anywhere text-ink-dim">These map IDs will be added to <bdi className="font-bold text-ink">{profileName}</bdi> and included in its lobby codes.</p>
                {!levelImposterInstalled && <p className="flex items-start gap-2 wrap-anywhere text-warning"><Warning size={20} className="mt-0.5 shrink-0" aria-hidden="true" />This also installs DigiWorm0/LevelImposter and required dependencies such as Reactor. Versions are chosen at download time, not pinned here. Mods run code on your computer. Continue only if you trust these sources.</p>}
              </div>
            ) : <p className="py-5 text-ink-dim">No maps selected. Browse maps and choose up to {MAX_SELECTION}.</p>}
            {selectedMaps.map((map, index) => (
              <div key={map.id} className="surface-row flex min-w-0 items-center gap-3 py-3">
                <div className="min-w-0 flex-1 wrap-anywhere">
                  <p className="text-[17px] font-bold"><bdi>{map.name}</bdi> <span className="text-sm font-normal text-ink-muted">by <bdi>{map.authorName || "Unknown creator"}</bdi></span></p>
                  <p className="mt-0.5 font-mono text-[13px] text-ink-muted">{map.id}</p>
                </div>
                <button type="button" className={iconButton} disabled={controlsBusy} aria-label={`Deselect ${map.name}`} onClick={() => {
                  const buttons = reviewRef.current?.querySelectorAll("button");
                  (buttons?.[index + 1] ?? buttons?.[index - 1] ?? reviewRef.current)?.focus();
                  toggle(map);
                }}><X size={18} aria-hidden="true" /></button>
              </div>
            ))}
          </section>
        )}
        {actionError && <p role="alert" className="scroll-region max-h-24 shrink-0 overflow-y-auto border-t border-line py-2 text-sm wrap-anywhere text-danger">{actionError}</p>}
        <footer className="flex shrink-0 flex-wrap items-center justify-end gap-2.5 border-t border-line py-3">
          <div className="mr-auto min-w-0 grow basis-64 text-[13px] text-ink-muted" role="status">
            <span className="text-[15px] font-bold text-ink tabular-nums">{selected.size} of {MAX_SELECTION} selected</span>{!remaining && " · Limit reached"}
            {!levelImposterInstalled && view !== "Selected" && <p className="text-warning">Downloading also installs LevelImposter and its dependencies.</p>}
          </div>
          {view === "Selected" ? (
            <>
              <button type="button" className={secondary} disabled={controlsBusy} onClick={backToBrowse}>Back</button>
              <button type="button" className={primary} disabled={!canChange || !selected.size} onClick={() => void changeMaps()}>
                <DownloadSimple size={18} aria-hidden="true" />{pending ? "Downloading…" : `Download ${selected.size} map${selected.size === 1 ? "" : "s"}`}
              </button>
            </>
          ) : (
            <>
              <button type="button" className={secondary} disabled={controlsBusy} onClick={onClose}>Close</button>
              <button type="button" className={primary} disabled={!canChange || !selected.size} onClick={() => {
                setView("Selected");
                setRemovingId(null);
                window.requestAnimationFrame(() => reviewRef.current?.focus());
              }}>Review maps</button>
            </>
          )}
        </footer>
      </motion.div>
    </div>
  );
}
