import { Channel, invoke as tauriInvoke } from "@tauri-apps/api/core";
import { getCurrentWindow } from "@tauri-apps/api/window";
import { open as openDialog, save as saveDialog } from "@tauri-apps/plugin-dialog";
import { getCurrent as getCurrentDeepLinks, onOpenUrl } from "@tauri-apps/plugin-deep-link";
import { relaunch } from "@tauri-apps/plugin-process";
import { check as checkForAppUpdate, type Update } from "@tauri-apps/plugin-updater";
import type {
  CatalogItem,
  DiffItem,
  Arch,
  GameInstall,
  GithubTokenAction,
  LevelImposterMap,
  ModTag,
  ModInstallOption,
  ModInstallSelection,
  OperationProgress,
  ModSource,
  Profile,
  ProfileMod,
  Runtime,
  Store,
  Settings,
  UnmanagedPlugin,
} from "./types";

import packageInfo from "../../package.json";
import { CATALOG, PROFILES } from "../data/mock";
import {
  configureSupportLogging,
  formatSupportError,
  recordSupportEvent,
} from "./supportLog";

import { fileTrust, isTou, isTouProvider, parseStableVersion, satisfiesRequirement, touAssetMatches } from "./bundles";
import { bundledEntry, catalogRelease, profileCatalogIndex } from "./catalogDiscovery";
import { buildReview } from "./installReview";
import { gamePathKey } from "./gamePath";

/** True when running inside the Tauri shell (vs a plain browser via `pnpm dev`). */
export const inTauri = typeof window !== "undefined" && "__TAURI_INTERNALS__" in window;

async function invoke<T>(cmd: string, args?: Record<string, unknown>): Promise<T> {
  const started = performance.now();
  recordSupportEvent("debug", `command started; name=${cmd}`);
  try {
    const value = await tauriInvoke<T>(cmd, args);
    recordSupportEvent(
      "debug",
      `command completed; name=${cmd}; durationMs=${Math.round(performance.now() - started)}`,
    );
    return value;
  } catch (reason: unknown) {
    const message = reason instanceof Error ? reason.message : String(reason);
    recordSupportEvent(
      "error",
      `command failed; name=${cmd}; durationMs=${Math.round(performance.now() - started)}; error=${formatSupportError(reason)}`,
    );
    if (/^HTTP status 403$/i.test(message.trim())) {
      throw new Error("HTTP 403: The server refused access. Check that the release is public and reachable. Retry later if the service is limiting requests.");
    }
    if (/^HTTP status 429$/i.test(message.trim())) {
      throw new Error("HTTP 429: Too many requests. Wait for the service’s rate limit to reset before retrying.");
    }
    throw reason;
  }
}

type ProgressHandler = (progress: OperationProgress) => void;

function progressChannel(onProgress?: ProgressHandler): Channel<OperationProgress> {
  return new Channel<OperationProgress>((progress) => onProgress?.(progress));
}
function delay(milliseconds: number): Promise<void> {
  const { promise, resolve } = Promise.withResolvers<void>();
  window.setTimeout(resolve, milliseconds);
  return promise;
}



async function simulateBrowserTransfers(
  files: string[],
  onProgress?: ProgressHandler,
): Promise<void> {
  if (!onProgress) return;
  onProgress?.({ phase: "resolving", message: "Resolving exact releases and dependencies" });
  await delay(160);
  for (const [fileIndex, file] of files.entries()) {
    const bytesTotal = (3 + fileIndex) * 1024 * 1024;
    for (let chunk = 0; chunk <= 5; chunk += 1) {
      await delay(90);
      onProgress?.({
        phase: "downloading",
        message: `Downloading ${file}`,
        bytesReceived: Math.round(bytesTotal * (chunk / 5)),
        bytesTotal,
      });
    }
  }
  onProgress?.({ phase: "finalizing", message: "Verifying files and saving the profile" });
  await delay(180);
}

export interface Preview {
  name: string;
  items: DiffItem[];
  gameBuild?: string;
  levelImposterMaps: string[];
  warnings: string[];
}

export interface SaveBackupInfo {
  id: string;
  createdAt: number;
  files: number;
  bytes: number;
}

export interface DiagnosticGame {
  name: string;
  store: Store;
  arch: Arch;
  runtime: Runtime;
  build?: string;
  writable: boolean;
}

export interface DiagnosticLoader {
  current: boolean;
  installedVersion?: string;
  winhttp: boolean;
  preloader: boolean;
  dotnet: boolean;
  profilePlugins: number;
  gamePlugins: number;
}

export interface DiagnosticAsset {
  name: string;
  version: string;
  file?: string;
  enabled: boolean;
  source: ModSource;
}

export interface DiagnosticsReport {
  generatedAt: number;
  appVersion: string;
  profileName?: string;
  game?: DiagnosticGame;
  loader?: DiagnosticLoader;
  assets: DiagnosticAsset[];
  logErrors: string[];
  gameRunning?: boolean;
  warnings: string[];
}

// ----------------------------------------------------------- window controls

export async function winMinimize(): Promise<void> {
  if (inTauri) await getCurrentWindow().minimize();
}

export async function winToggleMaximize(): Promise<void> {
  if (inTauri) await getCurrentWindow().toggleMaximize();
}

export async function winIsMaximized(): Promise<boolean> {
  return inTauri ? getCurrentWindow().isMaximized() : false;
}

export async function onWindowResized(cb: () => void): Promise<() => void> {
  if (!inTauri) return () => {};
  return getCurrentWindow().onResized(() => cb());
}

export async function winClose(): Promise<void> {
  if (inTauri) await getCurrentWindow().close();
}

export interface GhAsset {
  name: string;
  browser_download_url: string;
  size: number;
}

export interface GhRelease {
  tag_name: string;
  assets: GhAsset[];
}

function fixtureVersions(repo: string): string[] {
  const versions = new Set<string>();
  const catalogVersion = browserCatalog.find((item) => item.repo === repo || item.id === repo)?.latest || catalogRelease(repo)?.tag;
  if (catalogVersion && catalogVersion !== "latest") versions.add(catalogVersion);
  for (const profile of browserProfiles) {
    const mod = profile.mods.find((item) => item.repo === repo || item.packageId === repo);
    if (!mod) continue;
    for (const version of mod.versions) versions.add(version);
    versions.add(mod.version);
  }
  if (versions.size === 0) {
    versions.add("1.0.0");
    versions.add("0.9.0");
  }
  return [...versions];
}

/** List a repo's releases + asset files (for manual selection). */
export async function listReleases(repo: string): Promise<GhRelease[]> {
  if (inTauri) return invoke<GhRelease[]>("list_releases", { repo });
  const parsed = repo.match(/(?:github\.com\/)?([^/\s]+)\/([^/#?\s]+)/i);
  if (!parsed) throw new Error("Enter a valid GitHub repository or URL.");
  const normalized = `${parsed[1]}/${parsed[2]}`;
  const assetStem = parsed[2].replace(/\.git$/i, "") || "mod";
  const entry = browserCatalog.find((item) => item.repo.toLowerCase() === normalized.toLowerCase());
  const dll = entry && bundledEntry(entry)?.assetRules.dllName;
  const assetNames = normalized.toLowerCase() === "theotherrolesau/theotherroles"
    ? ["TheOtherRoles.zip"]
    : [dll ?? `${assetStem}.dll`];
  return fixtureVersions(normalized).map((version) => ({
    tag_name: version,
    assets: assetNames.map((name) => ({
      name,
      browser_download_url: `https://github.com/${normalized}/releases/download/${encodeURIComponent(version)}/${encodeURIComponent(name)}`,
      size: 1024 * 1024,
    })),
  }));
}

/** List installable release assets, with the catalog default first. */
export async function listInstallOptions(
  repo: string,
  profileId: string,
  limit = 10,
): Promise<ModInstallOption[]> {
  if (inTauri) return invoke<ModInstallOption[]>("list_install_options", {
    repo,
    profileId,
    limit,
  });
  if (isTou(repo)) {
    const profile = browserProfiles.find((candidate) => candidate.id === profileId);
    const instance = browserSettings.gameInstances.find(
      (candidate) => candidate.id === profile?.gameInstanceId,
    );
    return listTouSetupOptions(
      instance?.arch ?? "x86",
      instance?.store ?? "manual",
      instance?.runtime ?? "native",
    );
  }
  return (await listReleases(repo))
    .slice(0, limit)
    .flatMap((release) =>
      release.assets.map((asset, index) => ({
        preferred: index === 0,
        tag: release.tag_name,
        assetName: asset.name,
        size: asset.size,
      })),
    );
}
export async function listTouSetupOptions(
  arch: Arch,
  store: Store,
  runtime: Runtime,
): Promise<ModInstallOption[]> {
  if (inTauri) {
    return invoke<ModInstallOption[]>("list_tou_setup_options", { arch, store, runtime });
  }
  const platform = arch === "x64" ? "x64-steam-epic-msstore"
    : runtime !== "native" ? "x86-macOS-linux" : "x86-steam-itch";
  return fixtureVersions("AU-Avengers/TOU-Mira").map((tag) => ({
    tag,
    assetName: `TouMira${tag}-${platform}.zip`,
    preferred: true,
    size: 52 * 1024 * 1024,
  })).filter(({ assetName }) => touAssetMatches(assetName, arch, store, runtime));
}

function replaceBrowserProfile(profile: Profile): Profile {
  const saved = structuredClone(profile);
  const index = browserProfiles.findIndex((candidate) => candidate.id === saved.id);
  if (index >= 0) browserProfiles[index] = saved;
  else browserProfiles.push(saved);
  return structuredClone(saved);
}

/** Install a specific chosen release asset into the active profile. */
export async function installAsset(
  profile: Profile,
  repo: string,
  tag: string,
  assetName: string,
  arch: string,
  confirmed: boolean,
  onProgress?: ProgressHandler,
): Promise<Profile> {
  if (!confirmed) throw new Error("Confirm the exact release asset before installing.");
  if (!/\.(?:dll|zip)$/i.test(assetName)) throw new Error("Only .dll and catalog-selected .zip mod files can be installed.");
  if (inTauri) {
    return invoke<Profile>("install_asset", {
      profileId: profile.id,
      repo,
      tag,
      assetName,
      arch,
      confirmed,
      onProgress: progressChannel(onProgress),
    });
  }
  await simulateBrowserTransfers([assetName], onProgress);
  const catalog = browserCatalog.find((item) => item.repo === repo || item.id === repo);
  const existing = profile.mods.find((mod) => mod.repo === repo || mod.packageId === repo);
  const versions = fixtureVersions(repo);
  if (!versions.includes(tag)) versions.unshift(tag);
  const mod: ProfileMod = existing
    ? { ...existing, version: tag, versions, asset: assetName, update: undefined }
    : {
        packageId: catalog?.id ?? repo,
        name: catalog?.name ?? repo.split("/").at(-1) ?? repo,
        repo,
        version: tag,
        versions,
        enabled: true,
        source: catalog ? "catalog" : "github",
        tags: catalog?.tags ?? [],
        asset: assetName,
      };
  return replaceBrowserProfile({
    ...profile,
    mods: existing
      ? profile.mods.map((candidate) => (candidate === existing ? mod : candidate))
      : [mod, ...profile.mods],
  });
}

type RecommendedInstall = { kind: "installed"; profile: Profile } | { kind: "review"; reason: string };

export async function installRecommended(
  profile: Profile,
  item: CatalogItem,
  onProgress: ProgressHandler,
): Promise<RecommendedInstall> {
  if (inTauri) {
    return invoke<RecommendedInstall>("install_recommended", {
      profileId: profile.id,
      gameInstanceId: profile.gameInstanceId,
      id: item.id,
      repo: item.repo,
      onProgress: progressChannel(onProgress),
    });
  }
  const { rows, errors } = buildReview([item], browserCatalog, profile.mods);
  if (errors.length) return { kind: "review", reason: errors[0] };
  const { installed } = profileCatalogIndex(profile.mods);
  const selections: ModInstallSelection[] = [];
  for (const row of rows) {
    const entry = bundledEntry(row.item);
    if (entry?.trust !== "trusted" || row.item.trust !== "trusted" || !entry.assetRules.dllName) {
      return { kind: "review", reason: `Choose the exact file for ${row.item.name}.` };
    }
    if (row.installed || entry.provides?.some((id) => installed.has(id.toLowerCase()))) {
      return { kind: "review", reason: "This install would change a mod already in this profile." };
    }
    const { id, name, repo } = row.item;
    const options = await listInstallOptions(repo, profile.id);
    const option = options.find((file) => file.preferred && parseStableVersion(file.tag) &&
      fileTrust(repo, file.assetName) === "trusted" && row.requirements.every((version) => satisfiesRequirement(file.tag, version)) &&
      row.existingRequirements.every(({ version }) => satisfiesRequirement(file.tag, version)));
    if (!option) return { kind: "review", reason: `No recommended stable release matches ${name}. Choose a file to continue.` };
    selections.push({ id, name, repo, tag: option.tag, assetName: option.assetName, managed: row.managed });
  }
  return { kind: "installed", profile: await installAssets(profile, selections, true, onProgress) };
}

/** Install an exact, reviewed set of release assets as one profile mutation. */
export async function installAssets(
  profile: Profile,
  selections: ModInstallSelection[],
  confirmed: boolean,
  onProgress?: ProgressHandler,
): Promise<Profile> {
  if (!confirmed) throw new Error("Review the selected versions before installing.");
  if (selections.some((selection) => !/\.(?:dll|zip)$/i.test(selection.assetName))) {
    throw new Error("Only .dll and catalog-selected .zip mod files can be installed.");
  }
  if (inTauri) {
    return invoke<Profile>("install_assets", {
      profileId: profile.id,
      selections,
      confirmed,
      onProgress: progressChannel(onProgress),
    });
  }
  await simulateBrowserTransfers(selections.map((selection) => selection.assetName), onProgress);
  const nextMods = [...profile.mods];
  for (const selection of selections) {
    const catalog = browserCatalog.find(
      (item) => item.id === selection.id || item.repo === selection.repo,
    );
    const position = nextMods.findIndex(
      (mod) => mod.packageId === selection.id || mod.repo === selection.repo,
    );
    const previous = position >= 0 ? nextMods[position] : undefined;
    const versions = previous?.versions.filter((version) => version !== selection.tag) ?? [];
    versions.unshift(selection.tag);
    const installed: ProfileMod = {
      packageId: catalog?.id ?? selection.id,
      name: catalog?.name ?? selection.name,
      repo: selection.repo,
      version: selection.tag,
      versions,
      enabled: true,
      source: catalog ? "catalog" : "github",
      tags: catalog?.tags ?? [],
      managed: selection.managed,
      asset: selection.assetName,
    };
    if (position >= 0) nextMods[position] = installed;
    else nextMods.push(installed);
  }
  return replaceBrowserProfile({ ...profile, mods: nextMods });
}
/** Pick and install one bare local DLL. Local files are intentionally non-shareable. */
export async function installLocalMod(profile: Profile): Promise<Profile | null> {
  if (!inTauri) throw new Error("Local DLL import is available in the desktop app.");
  const selected = await openDialog({
    directory: false,
    multiple: false,
    title: "Select a mod DLL",
    filters: [{ name: "Among Us mod DLL", extensions: ["dll"] }],
  });
  if (selected === null) return null;
  const path = Array.isArray(selected) ? selected[0] : selected;
  if (!path?.toLowerCase().endsWith(".dll")) {
    throw new Error("Only .dll mod files can be installed.");
  }
  return invoke<Profile>("install_local_mod", { profileId: profile.id, path });
}



interface BrowserLevelImposterCallback {
  v: number;
  error: string;
  data?: Array<{
    id: string;
    name: string;
    authorName?: string;
    description?: string;
    thumbnailURL?: string;
  }>;
}

interface BrowserLevelImposterSearch {
  hits: Array<{
    objectID: string;
    name: string;
    authorName?: string;
    description?: string;
    thumbnailURL?: string;
  }>;
}

/** Retry a blocked native WebView banner through the bounded Rust proxy. */
export async function fetchLevelImposterBanner(url: string): Promise<string> {
  if (!inTauri) throw new Error("Banner proxy is available only in the desktop app.");
  return invoke<string>("fetch_levelimposter_banner", { url });
}

export async function searchLevelImposterMaps(query: string): Promise<LevelImposterMap[]> {
  if (inTauri) return invoke<LevelImposterMap[]>("search_levelimposter_maps", { query });
  const normalized = query.trim();
  if (!normalized) {
    const response = await fetch("/levelimposter-api/maps/top");
    if (!response.ok) throw new Error(`LevelImposter search returned HTTP ${response.status}.`);
    const payload = await response.json() as BrowserLevelImposterCallback;
    if (payload.v !== 1 || payload.error || !Array.isArray(payload.data)) {
      throw new Error(payload.error || "LevelImposter returned invalid map data.");
    }
    return payload.data.map((map) => ({
      id: map.id,
      name: map.name,
      authorName: map.authorName ?? "",
      description: map.description ?? "",
      thumbnailUrl: map.thumbnailURL,
    }));
  }

  const params = new URLSearchParams({
    query: normalized,
    hitsPerPage: "40",
    "x-algolia-application-id": "T5IVXJGKB9",
    "x-algolia-api-key": "14062d24b40e0b3689a899fc36abd756",
  });
  const response = await fetch(`/levelimposter-search?${params}`);
  if (!response.ok) throw new Error(`LevelImposter search returned HTTP ${response.status}.`);
  const payload = await response.json() as BrowserLevelImposterSearch;
  if (!Array.isArray(payload.hits)) throw new Error("LevelImposter returned invalid search data.");
  return payload.hits.map((hit) => ({
    id: hit.objectID,
    name: hit.name,
    authorName: hit.authorName ?? "",
    description: hit.description ?? "",
    thumbnailUrl: hit.thumbnailURL,
  }));
}

export async function listLevelImposterMaps(profileId: string): Promise<string[]> {
  if (inTauri) return invoke<string[]>("list_levelimposter_maps", { profileId });
  const profile = browserProfiles.find((candidate) => candidate.id === profileId);
  return [...(profile?.levelimposterMaps ?? [])];
}

export async function installLevelImposterMaps(
  profile: Profile,
  mapIds: string[],
  onProgress?: ProgressHandler,
): Promise<Profile> {
  if (inTauri) {
    return invoke<Profile>("install_levelimposter_maps", {
      profileId: profile.id,
      mapIds,
      onProgress: progressChannel(onProgress),
    });
  }
  await simulateBrowserTransfers(
    [
      ...(profile.mods.some((mod) => mod.packageId === "DigiWorm0/LevelImposter")
        ? []
        : ["LevelImposter.dll"]),
      ...mapIds.map((id) => `${id}.lim`),
    ],
    onProgress,
  );
  let installed = profile;
  if (!profile.mods.some((mod) => mod.packageId === "DigiWorm0/LevelImposter")) {
    installed = await installAssets(
      profile,
      [{
        id: "DigiWorm0/LevelImposter",
        repo: "DigiWorm0/LevelImposter",
        name: "LevelImposter",
        tag: "v0.21.2-beta",
        assetName: "LevelImposter.dll",
        managed: false,
      }],
      true,
    );
  }
  const current = new Set(installed.levelimposterMaps);
  for (const id of mapIds) current.add(id);
  return replaceBrowserProfile({ ...installed, levelimposterMaps: [...current].sort() });
}

export async function removeLevelImposterMaps(
  profile: Profile,
  mapIds: string[],
): Promise<Profile> {
  if (inTauri) {
    return invoke<Profile>("remove_levelimposter_maps", {
      profileId: profile.id,
      mapIds,
    });
  }
  const current = new Set(profile.levelimposterMaps);
  for (const id of mapIds) current.delete(id);
  return replaceBrowserProfile({ ...profile, levelimposterMaps: [...current].sort() });
}

/** Native folder picker (Tauri only). Returns the chosen path or null. */
export async function pickFolder(title = "Select your Among Us folder"): Promise<string | null> {
  if (!inTauri) {
    return title.toLowerCase().includes("storage")
      ? "D:/Perfect Sync Storage"
      : "C:/Program Files (x86)/Steam/steamapps/common/Among Us";
  }
  const picked = await openDialog({ directory: true, multiple: false, title });
  return typeof picked === "string" ? picked : null;
}

/** Native DLL picker for local profile and lobby-default mods. */
export async function pickLocalDll(): Promise<string | null> {
  if (!inTauri) return "C:/Mods/LocalUtility.dll";
  const picked = await openDialog({
    directory: false,
    multiple: false,
    title: "Choose a local mod DLL",
    filters: [{ name: "BepInEx plugin", extensions: ["dll"] }],
  });
  return typeof picked === "string" ? picked : null;
}

const BROWSER_SOURCE_FINGERPRINT =
  "640c620baf3bf71c8d789e45d2e07dbd6f0b31df59f9bf7e43d40da78113c83f";

export async function inspectGame(gamePath: string): Promise<GameInstall> {
  if (inTauri) return invoke<GameInstall>("inspect_game", { gamePath });
  const path = gamePath.trim();
  if (!path) throw new Error("Choose an Among Us folder.");
  const existing = browserSettings.gameInstances.find((instance) => gamePathKey(instance.path) === gamePathKey(path));
  return {
    path: existing?.path ?? path,
    store: existing?.store ?? "manual",
    arch: existing?.arch ?? "x86",
    runtime: existing?.runtime ?? "native",
    build: "2026.3.31",
    writable: true,
    sourceClean: true,
    sourceModArtifacts: [],
    sourceFingerprint: BROWSER_SOURCE_FINGERPRINT,
    sourceFileCount: 624,
    sourceByteCount: 842_100_000,
  };
}


// ------------------------------------------------------------------ catalog
let browserCatalog = structuredClone(CATALOG);

export async function loadCatalog(): Promise<CatalogItem[]> {
  if (inTauri) return invoke<CatalogItem[]>("get_catalog");
  return structuredClone(browserCatalog);
}

/** Pull the hosted catalog into the local cache. */
export async function refreshCatalog(): Promise<number> {
  if (inTauri) return invoke<number>("refresh_catalog");
  return browserCatalog.length;
}

/** Add a custom repo to the persistent catalog (returns the updated list). */
export async function addCatalogMod(_list: CatalogItem[], repo: string, name: string): Promise<CatalogItem[]> {
  if (inTauri) return invoke<CatalogItem[]>("add_catalog_mod", { repo, name });
  if (!browserCatalog.some((item) => item.id === repo || item.repo === repo)) {
    browserCatalog.push({ id: repo, name, repo, summary: "", tags: [], latest: "", trust: "flagged" });
  }
  return structuredClone(browserCatalog);
}

/** Remove a mod from the persistent catalog (returns the updated list). */
export async function removeCatalogMod(_list: CatalogItem[], id: string): Promise<CatalogItem[]> {
  if (inTauri) return invoke<CatalogItem[]>("remove_catalog_mod", { id });
  browserCatalog = browserCatalog.filter((item) => item.id !== id);
  return structuredClone(browserCatalog);
}

/** Persist a new catalog order (returns the updated list). */
export async function reorderCatalog(_list: CatalogItem[], ids: string[]): Promise<CatalogItem[]> {
  if (inTauri) return invoke<CatalogItem[]>("reorder_catalog", { ids });
  const byId = new Map(browserCatalog.map((item) => [item.id, item] as const));
  browserCatalog = ids.map((id) => byId.get(id)).filter((item): item is CatalogItem => !!item);
  return structuredClone(browserCatalog);
}

// ---------------------------------------------------------------- detection
export async function detectGames(): Promise<GameInstall[]> {
  if (inTauri) return invoke<GameInstall[]>("detect_games");
  return [
    {
      path: "C:/Program Files (x86)/Steam/steamapps/common/Among Us",
      store: "steam",
      arch: "x86",
      runtime: "native",
      build: "2026.3.31",
      writable: true,
      sourceClean: true,
      sourceModArtifacts: [],
      sourceFingerprint: BROWSER_SOURCE_FINGERPRINT,
      sourceFileCount: 624,
      sourceByteCount: 842_100_000,
    },
  ];
}

let browserSettings: Settings = {
  setupComplete: true,
  supportLogging: false,
  freshSourceSetupComplete: true,
  gameInstances: [
    {
      id: "steam-demo",
      name: "Steam",
      path: "C:/Program Files (x86)/Steam/steamapps/common/Among Us",
      store: "steam",
      arch: "x86",
      runtime: "native",
      build: "2026.3.31",
      sourceFingerprint: BROWSER_SOURCE_FINGERPRINT,
      sourceFileCount: 624,
      sourceByteCount: 842_100_000,
    },
    {
      id: "epic-demo",
      name: "Epic Games",
      path: "C:/Program Files/Epic Games/AmongUs",
      store: "epic",
      arch: "x64",
      runtime: "native",
      build: "2026.3.31",
      sourceFingerprint: BROWSER_SOURCE_FINGERPRINT,
      sourceFileCount: 624,
      sourceByteCount: 842_100_000,
    },
  ],
  personalMods: [],
  hasGithubToken: false,
  activeStoragePath: "C:/Users/You/AppData/Local/Perfect-Sync",
  defaultStoragePath: "C:/Users/You/AppData/Local/Perfect-Sync",
};

function settingsPayload(settings: Settings) {
  const {
    runtimeOptions: _runtimeOptions,
    hasGithubToken: _hasGithubToken,
    recoveryWarning: _recoveryWarning,
    activeStoragePath: _activeStoragePath,
    defaultStoragePath: _defaultStoragePath,
    storageWarning: _storageWarning,
    ...payload
  } = settings;
  if (payload.gameInstances.some((instance) => instance.runtimeOptions)) {
    payload.gameInstances = payload.gameInstances.map(({ runtimeOptions: _options, ...instance }) => instance);
  }
  return payload;
}

function normalizeBrowserSettings(settings: Settings): Settings {
  return {
    ...structuredClone(settings),
    gameInstances: structuredClone(settings.gameInstances ?? []),
    personalMods: structuredClone(settings.personalMods ?? []),
    personalLocalMods: structuredClone(settings.personalLocalMods ?? []),
    setupComplete: !!settings.setupComplete,
    activeProfile: settings.activeProfile ?? browserSettings.activeProfile,
    hasGithubToken: browserSettings.hasGithubToken,
    recoveryWarning: undefined,
  };
}

export async function getSettings(): Promise<Settings> {
  if (inTauri) {
    const loaded = await invoke<Settings>("get_settings");
    configureSupportLogging(!!loaded.supportLogging);
    return loaded;
  }
  return structuredClone(browserSettings);
}

export async function saveSettings(
  settings: Settings,
  tokenAction: GithubTokenAction = { kind: "unchanged" },
): Promise<Settings> {
  if (inTauri) {
    const saved = await invoke<Settings>("save_settings", {
      settings: settingsPayload(settings),
      tokenAction,
    });
    configureSupportLogging(!!saved.supportLogging);
    return saved;
  }
  if (tokenAction.kind === "set" && !tokenAction.token.trim()) {
    throw new Error("GitHub token cannot be blank.");
  }
  const hasGithubToken =
    tokenAction.kind === "set"
      ? true
      : tokenAction.kind === "clear"
        ? false
        : browserSettings.hasGithubToken;
  browserSettings = {
    ...normalizeBrowserSettings(settings),
    hasGithubToken,
  };
  return structuredClone(browserSettings);
}

export async function selectActiveProfile(profileId: string): Promise<void> {
  if (inTauri) return invoke<void>("select_active_profile", { profileId });
  if (!browserProfiles.some((profile) => profile.id === profileId)) {
    throw new Error("Profile not found.");
  }
  browserSettings = { ...browserSettings, activeProfile: profileId };
}

export async function moveStorage(
  storagePath?: string,
  onProgress?: (progress: OperationProgress) => void,
  pendingGamePath?: string,
): Promise<Settings> {
  if (inTauri) {
    return invoke<Settings>("move_storage", {
      storagePath: storagePath?.trim() || null,
      pendingGamePath: pendingGamePath ?? null,
      onProgress: progressChannel(onProgress),
    });
  }
  const target = storagePath?.trim() || browserSettings.defaultStoragePath;
  if (pendingGamePath && target) {
    const source = gamePathKey(pendingGamePath);
    const destination = gamePathKey(target);
    if (source === destination || source.startsWith(`${destination}/`) || destination.startsWith(`${source}/`)) {
      throw new Error("Storage must be separate from your original game.");
    }
  }
  onProgress?.({ phase: "preparing", message: "Validating the new storage location" });
  await delay(120);
  onProgress?.({
    phase: "copying",
    message: "Copying direct profile instances and package caches",
    bytesReceived: 12 * 1024 * 1024,
    bytesTotal: 24 * 1024 * 1024,
  });
  await delay(180);
  browserSettings = {
    ...browserSettings,
    storagePath: target === browserSettings.defaultStoragePath ? undefined : target,
    activeStoragePath: target,
    storageWarning: undefined,
  };
  onProgress?.({ phase: "finalizing", message: "Switching to the relocated storage" });
  return structuredClone(browserSettings);
}

function errorLogDefaultName(): string {
  const timestamp = new Date().toISOString().replace(/\.\d{3}Z$/u, "Z").replaceAll(":", "-");
  return `Perfect-Sync-Error-Log-${timestamp}.log`;
}

/** Save LogOutput.log from the active direct profile instance. */
export async function exportErrorLog(profileId: string): Promise<string | null> {
  const defaultPath = errorLogDefaultName();
  if (!inTauri) return defaultPath;
  const destination = await saveDialog({
    title: "Save BepInEx error log",
    defaultPath,
    filters: [{ name: "BepInEx log", extensions: ["log"] }],
  });
  if (typeof destination !== "string") return null;
  return invoke<string>("export_error_log", { destination, profileId });
}

let browserBackups: SaveBackupInfo[] = [];

export async function backupSaveData(): Promise<SaveBackupInfo> {
  if (inTauri) return invoke<SaveBackupInfo>("backup_save_data");
  const createdAt = Date.now();
  const backup = { id: `${createdAt}-1`, createdAt, files: 18, bytes: 94_208 };
  browserBackups = [backup, ...browserBackups].slice(0, 25);
  return structuredClone(backup);
}

export async function listSaveBackups(): Promise<SaveBackupInfo[]> {
  if (inTauri) return invoke<SaveBackupInfo[]>("list_save_backups");
  return structuredClone(browserBackups);
}

export async function restoreSaveData(backupId: string): Promise<SaveBackupInfo> {
  if (inTauri) return invoke<SaveBackupInfo>("restore_save_data", { backupId });
  const backup = browserBackups.find((candidate) => candidate.id === backupId);
  if (!backup) throw new Error("Save backup was not found.");
  return structuredClone(backup);
}

export async function collectDiagnostics(profileId?: string): Promise<DiagnosticsReport> {
  if (inTauri) return invoke<DiagnosticsReport>("collect_diagnostics", { profileId });
  const profile = profileId
    ? browserProfiles.find((candidate) => candidate.id === profileId)
    : browserProfiles[0];
  const instance = profile
    ? browserSettings.gameInstances.find(
        (candidate) => candidate.id === profile.gameInstanceId,
      )
    : browserSettings.gameInstances[0];
  return {
    generatedAt: Date.now(),
    appVersion: packageInfo.version,
    profileName: profile?.name,
    game: instance
      ? {
          name: instance.name,
          store: instance.store,
          arch: instance.arch,
          runtime: instance.runtime,
          build: instance.build ?? profile?.gameBuild ?? "2026.3.31",
          writable: instance.writable ?? true,
        }
      : undefined,
    loader: {
      current: true,
      installedVersion: "6.0.0-be.735",
      winhttp: true,
      preloader: true,
      dotnet: true,
      profilePlugins: profile?.mods.length ?? 0,
      gamePlugins: 0,
    },
    assets: (profile?.mods ?? []).map((mod) => ({
      name: mod.name,
      version: mod.version,
      file: mod.file,
      enabled: mod.enabled,
      source: mod.source,
    })),
    logErrors: [],
    gameRunning: profileId ? browserRunning.has(profileId) : browserRunning.size > 0,
    warnings: [],
  };
}

export async function openSupportLogs(profileId?: string): Promise<string> {
  if (!inTauri) return "Perfect Sync Logs";
  return invoke<string>("open_support_logs", { profileId });
}

export async function exportSupportBundle(profileId?: string): Promise<string | null> {
  if (!inTauri) {
    await collectDiagnostics(profileId);
    return "Perfect Sync support.zip";
  }
  const destination = await saveDialog({
    title: "Export Perfect Sync support bundle",
    defaultPath: "Perfect Sync support.zip",
    filters: [{ name: "ZIP archive", extensions: ["zip"] }],
  });
  if (typeof destination !== "string") return null;
  return invoke<string>("export_support_bundle", { destination, profileId });
}

const browserRunning = new Set<string>();

export type GameSession = "starting" | "running" | "stopped";

export async function gameRunning(profileId: string): Promise<GameSession> {
  if (inTauri) return invoke<GameSession>("game_running", { profileId });
  return browserRunning.has(profileId) ? "running" : "stopped";
}

export async function stopGame(profileId: string): Promise<boolean> {
  if (inTauri) return invoke<boolean>("stop_game", { profileId });
  return browserRunning.delete(profileId);
}

// ------------------------------------------------------------------ profiles
let browserProfiles = structuredClone(PROFILES);

export async function loadProfiles(): Promise<Profile[]> {
  if (inTauri) return invoke<Profile[]>("list_profiles");
  return structuredClone(browserProfiles);
}

export async function saveProfile(profile: Profile): Promise<Profile> {
  if (inTauri) return invoke<Profile>("save_profile", { profile });
  const saved = { ...structuredClone(profile), name: profile.name.trim(), crewColor: profile.crewColor.trim() };
  if (!saved.id || !saved.name || !saved.crewColor) throw new Error("Profile name and crew color are required.");
  if (saved.gameInstanceId) {
    if (!browserSettings.gameInstances.some((instance) => instance.id === saved.gameInstanceId)) {
      throw new Error("Profile refers to an unknown original Among Us source.");
    }
  } else if (saved.mods.length && browserSettings.gameInstances.length > 0) {
    throw new Error("Choose and save an original Among Us source for this profile.");
  }
  return replaceBrowserProfile(saved);
}

export async function deleteProfile(id: string): Promise<void> {
  if (inTauri) {
    await invoke<void>("delete_profile", { id });
    return;
  }
  if (!browserProfiles.some((profile) => profile.id === id)) throw new Error("Profile not found.");
  browserProfiles = browserProfiles.filter((profile) => profile.id !== id);
  if (browserSettings.activeProfile === id) browserSettings = { ...browserSettings, activeProfile: undefined };
}

// ------------------------------------------------------- mod mutations
export async function setModEnabled(profile: Profile, packageId: string, enabled: boolean): Promise<Profile> {
  if (inTauri) return invoke<Profile>("set_mod_enabled", { profileId: profile.id, packageId, enabled });
  return replaceBrowserProfile({
    ...profile,
    mods: profile.mods.map((mod) => (mod.packageId === packageId ? { ...mod, enabled } : mod)),
  });
}

export async function setModVersion(
  profile: Profile,
  packageId: string,
  version: string,
  arch: string,
): Promise<Profile> {
  if (inTauri) return invoke<Profile>("set_mod_version", { profileId: profile.id, packageId, version, arch });
  return replaceBrowserProfile({
    ...profile,
    mods: profile.mods.map((mod) =>
      mod.packageId === packageId
        ? { ...mod, version, update: mod.update === version ? undefined : mod.update }
        : mod,
    ),
  });
}

export async function removeMod(profile: Profile, packageId: string): Promise<Profile> {
  if (inTauri) return invoke<Profile>("remove_mod", { profileId: profile.id, packageId });
  return replaceBrowserProfile({ ...profile, mods: profile.mods.filter((mod) => mod.packageId !== packageId) });
}

/** Add a mod by repo/URL. `browserMod` is the locally-constructed entry used in the browser demo. */
export async function addMod(
  profile: Profile,
  repo: string,
  arch: string,
  browserMod: ProfileMod,
): Promise<Profile> {
  if (inTauri) return invoke<Profile>("add_mod", { profileId: profile.id, repo, arch });
  if (profile.mods.some((mod) => mod.packageId === browserMod.packageId)) return structuredClone(profile);
  return replaceBrowserProfile({ ...profile, mods: [browserMod, ...profile.mods] });
}

interface UpdateReport {
  profile: Profile;
  failures: string[];
}

export async function checkModUpdates(profileId: string, arch: string): Promise<UpdateReport> {
  if (inTauri) return invoke<UpdateReport>("check_mod_updates", { profileId, arch });
  const profile = browserProfiles.find((candidate) => candidate.id === profileId);
  if (!profile) throw new Error("Profile not found.");
  const mods = await Promise.all(profile.mods.map(async (mod) => {
    if (!mod.repo || mod.managed || mod.source === "file") return mod;
    const [latest] = await listInstallOptions(mod.repo, profileId);
    const update = latest && latest.tag !== mod.version ? latest : undefined;
    return { ...mod, update: update?.tag, updateAsset: update?.assetName };
  }));
  return { profile: { ...profile, mods }, failures: [] };
}

export async function applyModUpdates(
  profile: Profile,
  packageIds: string[],
  arch: string,
  onProgress?: ProgressHandler,
): Promise<Profile> {
  if (packageIds.length === 0) throw new Error("Choose at least one reviewed mod update.");
  const updates = packageIds.map((packageId) => {
    const mod = profile.mods.find((row) => row.packageId === packageId);
    if (!mod?.update || !mod.updateAsset) throw new Error("This update changed. Review the version and file again.");
    return { packageId, repo: mod.repo ?? packageId, from: mod.version, tag: mod.update, asset: mod.updateAsset };
  });
  if (inTauri) {
    return invoke<Profile>("apply_mod_updates", {
      profileId: profile.id,
      updates,
      arch,
      onProgress: progressChannel(onProgress),
    });
  }
  await simulateBrowserTransfers(updates.map(({ asset }) => asset), onProgress);
  const selected = new Set(packageIds);
  const updated = replaceBrowserProfile({
    ...profile,
    mods: profile.mods.map((mod) =>
      selected.has(mod.packageId) && mod.update
        ? { ...mod, version: mod.update, asset: mod.updateAsset, update: undefined, updateAsset: undefined }
        : mod,
    ),
  });
  onProgress?.({ phase: "finalizing", message: "Saving the reviewed mod update batch" });
  return updated;
}

// --------------------------------------------------------------- lobby codes
interface BrowserManifestMod {
  id: string;
  v: string;
  a?: string;
}

interface BrowserManifest {
  v: number;
  name?: string;
  gameBuild?: string;
  mods: BrowserManifestMod[];
  maps?: string[];
  platform?: unknown;
  loader?: unknown;
}

const MAX_CODE_LENGTH = 64 * 1024;
const MAX_MANIFEST_LENGTH = 1024 * 1024;

function requireCodecApi(): void {
  if (
    typeof CompressionStream === "undefined" ||
    typeof DecompressionStream === "undefined" ||
    typeof TextEncoder === "undefined" ||
    typeof TextDecoder === "undefined" ||
    typeof Blob === "undefined" ||
    typeof Response === "undefined" ||
    typeof btoa === "undefined" ||
    typeof atob === "undefined"
  ) {
    throw new Error("This browser does not provide the compression APIs required for lobby codes.");
  }
}

function crc32Ascii(value: string): number {
  let crc = 0xffffffff;
  for (let index = 0; index < value.length; index += 1) {
    crc ^= value.charCodeAt(index);
    for (let bit = 0; bit < 8; bit += 1) crc = (crc >>> 1) ^ (0xedb88320 & -(crc & 1));
  }
  return (crc ^ 0xffffffff) >>> 0;
}

function bytesToBase64Url(bytes: Uint8Array): string {
  let binary = "";
  for (let offset = 0; offset < bytes.length; offset += 0x8000) {
    binary += String.fromCharCode(...bytes.subarray(offset, offset + 0x8000));
  }
  return btoa(binary).replaceAll("+", "-").replaceAll("/", "_").replace(/=+$/u, "");
}

function base64UrlToBytes(value: string): Uint8Array {
  if (!/^[A-Za-z0-9_-]+$/u.test(value)) throw new Error("Malformed lobby code.");
  const padded = value.replaceAll("-", "+").replaceAll("_", "/").padEnd(Math.ceil(value.length / 4) * 4, "=");
  let decoded: string;
  try {
    decoded = atob(padded);
  } catch {
    throw new Error("Malformed lobby code.");
  }
  return Uint8Array.from(decoded, (character) => character.charCodeAt(0));
}

async function gzip(bytes: Uint8Array): Promise<Uint8Array> {
  requireCodecApi();
  const stream = new Blob([bytes.buffer.slice(bytes.byteOffset, bytes.byteOffset + bytes.byteLength) as ArrayBuffer])
    .stream()
    .pipeThrough(new CompressionStream("gzip"));
  return new Uint8Array(await new Response(stream).arrayBuffer());
}

async function gunzip(bytes: Uint8Array): Promise<Uint8Array> {
  requireCodecApi();
  const stream = new Blob([bytes.buffer.slice(bytes.byteOffset, bytes.byteOffset + bytes.byteLength) as ArrayBuffer])
    .stream()
    .pipeThrough(new DecompressionStream("gzip"));
  const reader = stream.getReader();
  const chunks: Uint8Array[] = [];
  let length = 0;
  try {
    while (true) {
      const { done, value } = await reader.read();
      if (done) break;
      if (length + value.byteLength > MAX_MANIFEST_LENGTH) {
        try {
          await reader.cancel();
        } catch {
          // Preserve the size violation even if the decompressor is already closed.
        }
        throw new Error("Lobby manifest is too large.");
      }
      chunks.push(value);
      length += value.byteLength;
    }
  } catch (error) {
    try {
      await reader.cancel();
    } catch {
      // The decompressor may already have errored and closed the stream.
    }
    if (error instanceof Error && error.message === "Lobby manifest is too large.") throw error;
    throw new Error("Malformed lobby code.");
  } finally {
    reader.releaseLock();
  }

  const output = new Uint8Array(length);
  let offset = 0;
  for (const chunk of chunks) {
    output.set(chunk, offset);
    offset += chunk.byteLength;
  }
  return output;
}

function validateManifest(value: unknown): BrowserManifest {
  if (!value || typeof value !== "object") throw new Error("Malformed lobby manifest.");
  const manifest = value as Partial<BrowserManifest>;
  const manifestKeys = Object.keys(manifest);
  if (manifestKeys.some((key) => !["v", "name", "platform", "gameBuild", "mods", "maps", "loader"].includes(key))) {
    throw new Error("Malformed lobby manifest.");
  }
  if (
    (manifest.name != null && (typeof manifest.name !== "string" || manifest.name.length > 128)) ||
    (manifest.gameBuild != null && typeof manifest.gameBuild !== "string")
  ) {
    throw new Error("Malformed lobby manifest.");
  }
  if (manifest.v !== 1) throw new Error(`Unsupported lobby schema version ${String(manifest.v)}.`);
  if (manifest.platform != null || manifest.loader != null) throw new Error("This lobby uses an unsupported feature.");
  if (!Array.isArray(manifest.mods) || manifest.mods.length > 64) throw new Error("Malformed lobby manifest.");
  if (!Array.isArray(manifest.maps ?? []) || (manifest.maps?.length ?? 0) > 4_096) {
    throw new Error("Malformed lobby manifest.");
  }
  const mapIds = new Set<string>();
  for (const id of manifest.maps ?? []) {
    if (typeof id !== "string" || !/^[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}$/iu.test(id)) {
      throw new Error("Malformed lobby manifest.");
    }
    const identity = id.toLowerCase();
    if (mapIds.has(identity)) throw new Error("Lobby contains a duplicate LevelImposter map.");
    mapIds.add(identity);
  }
  const identities = new Set<string>();
  for (const mod of manifest.mods) {
    if (!mod || typeof mod !== "object" || Object.keys(mod).some((key) => !["id", "v", "a"].includes(key))) {
      throw new Error("Malformed lobby manifest.");
    }
    if (
      typeof mod.id !== "string" ||
      !/^[A-Za-z0-9_.-]+\/[A-Za-z0-9_.-]+$/u.test(mod.id) ||
      mod.id.length > 140 ||
      typeof mod.v !== "string" ||
      !mod.v.trim() || mod.v.trim() !== mod.v || /[\u0000-\u001f\u007f]/u.test(mod.v) ||
      mod.v.length > 128 ||
      (mod.a != null &&
        (typeof mod.a !== "string" ||
          !mod.a.trim() ||
          mod.a.length > 255 ||
          mod.a.includes("/") ||
          mod.a.includes("\\") ||
          /[\u0000-\u001f\u007f]/u.test(mod.a)))
    ) {
      throw new Error("Malformed lobby manifest.");
    }
    const identity = mod.id.toLowerCase();
    if (identities.has(identity)) throw new Error("Lobby contains a duplicate mod repository.");
    identities.add(identity);
  }
  if (mapIds.size > 0 && !identities.has("digiworm0/levelimposter")) {
    throw new Error("LevelImposter maps require the LevelImposter mod.");
  }
  return manifest as BrowserManifest;
}

async function decodeBrowserCode(code: string): Promise<BrowserManifest> {
  requireCodecApi();
  if (code.length > MAX_CODE_LENGTH) throw new Error("Lobby code is too large.");
  const match = code.match(/^PERFECT-([A-Za-z0-9_-]+)\.([0-9a-fA-F]{4})$/u);
  if (!match) throw new Error("Malformed lobby code.");
  const body = match[1];
  const checksum = Number.parseInt(match[2], 16);
  if ((crc32Ascii(body) & 0xffff) !== checksum) throw new Error("Lobby code checksum mismatch.");
  const json = new TextDecoder("utf-8", { fatal: true }).decode(await gunzip(base64UrlToBytes(body)));
  let decoded: unknown;
  try {
    decoded = JSON.parse(json);
  } catch {
    throw new Error("Malformed lobby manifest.");
  }
  return validateManifest(decoded);
}

export async function encodeLobbyCode(profile: Profile): Promise<string> {
  if (inTauri) return invoke<string>("encode_lobby_code", { profile });
  requireCodecApi();
  const shared = profile.mods.filter((mod) => mod.enabled && !mod.personal && mod.source !== "file" && !mod.tags.includes("loader"));
  const townOfUs = shared.some((mod) => isTou(mod.packageId));
  const levelImposter = shared.some((mod) => mod.packageId.toLowerCase() === "digiworm0/levelimposter");
  const manifest = validateManifest({
    v: 1,
    name: profile.name,
    mods: shared.filter((mod) => !townOfUs || !isTouProvider(mod.packageId))
      .map((mod) => ({ id: mod.repo ?? mod.packageId, v: mod.version, a: mod.asset })),
    ...(levelImposter && profile.levelimposterMaps?.length ? { maps: profile.levelimposterMaps } : {}),
  });
  const json = new TextEncoder().encode(JSON.stringify(manifest));
  if (json.length > MAX_MANIFEST_LENGTH) throw new Error("Lobby manifest is too large.");
  const body = bytesToBase64Url(await gzip(json));
  const code = `PERFECT-${body}.${(crc32Ascii(body) & 0xffff).toString(16).padStart(4, "0")}`;
  if (code.length > MAX_CODE_LENGTH) throw new Error("Lobby code exceeds 64 KiB. Share fewer maps or mods.");
  return code;
}

function dependencyWarnings(manifest: BrowserManifest): string[] {
  const warnings: string[] = [];
  for (const required of manifest.mods) {
    const catalog = CATALOG.find((row) => row.id.toLowerCase() === required.id.toLowerCase() || row.repo.toLowerCase() === required.id.toLowerCase());
    for (const [id, requirement] of Object.entries(catalog?.dependencyVersions ?? {})) {
      const pinned = manifest.mods.find((mod) => mod.id.toLowerCase() === id.toLowerCase());
      if (pinned && !satisfiesRequirement(pinned.v, requirement)) warnings.push(`${id} ${pinned.v} is pinned outside the required range ${requirement}. The game may fail to load.`);
    }
  }
  return warnings;
}

export async function previewCode(code: string, installed: [string, string][]): Promise<Preview> {
  if (inTauri) {
    const { levelimposterMaps, ...preview } = await invoke<Omit<Preview, "levelImposterMaps"> & { levelimposterMaps: string[] }>("preview_code", { code, installed });
    return { ...preview, levelImposterMaps: levelimposterMaps ?? [] };
  }
  const manifest = await decodeBrowserCode(code);
  const installedVersions = new Map(installed.map(([id, version]) => [id.toLowerCase(), version]));
  return {
    name: manifest.name ?? "Imported lobby",
    gameBuild: undefined,
    items: manifest.mods.map((requested) => {
      const catalog = browserCatalog.find(
        (item) => item.id.toLowerCase() === requested.id.toLowerCase() || item.repo.toLowerCase() === requested.id.toLowerCase(),
      );
      const current = installedVersions.get(requested.id.toLowerCase());
      const action: DiffItem["action"] = current == null ? "install" : current === requested.v ? "ok" : "change";
      return {
        name: catalog?.name ?? requested.id.split("/").at(-1) ?? requested.id,
        repo: requested.id,
        tags: catalog?.tags ?? ([] as ModTag[]),
        action,
        from: current,
        to: requested.v,
        asset: requested.a,
        detail:
          action === "install"
            ? "not in this set yet"
            : action === "ok"
              ? `${requested.v}, already installed`
              : `you have ${current}, lobby needs ${requested.v}`,
        trust: fileTrust(requested.id, requested.a),
      };
    }),
    warnings: dependencyWarnings(manifest),
    levelImposterMaps: manifest.maps ?? [],
  };
}

/** Apply a code into a new/refreshed profile. */
export async function applyLobbyCode(
  code: string,
  arch: string,
  gameInstanceId: string | undefined,
  confirmed: boolean,
  onProgress?: ProgressHandler,
): Promise<Profile> {
  if (inTauri) {
    return invoke<Profile>("apply_lobby_code", {
      code,
      arch,
      gameInstanceId,
      confirmed,
      onProgress: progressChannel(onProgress),
    });
  }
  const instance = browserSettings.gameInstances.find((row) => row.id === gameInstanceId);
  if (!instance || instance.arch !== arch) throw new Error("Choose the original Among Us source for this lobby again.");
  const manifest = await decodeBrowserCode(code);
  const includesTou = manifest.mods.some((mod) => isTou(mod.id));
  const pinsProvider = manifest.mods.some((mod) => isTouProvider(mod.id));
  if (includesTou && pinsProvider) throw new Error("This code pins both Town of Us and a DLL it supplies. Ask the host for a code with one version of each DLL.");
  const additions = browserSettings.personalMods.filter((mod) => mod.enabled !== false &&
    !manifest.mods.some((shared) => shared.id.toLowerCase() === mod.repo.toLowerCase()) &&
    !(includesTou && isTouProvider(mod.repo)) && !(pinsProvider && isTou(mod.repo)));
  const locals = browserSettings.personalLocalMods?.filter((mod) => mod.enabled !== false) ?? [];
  if (!confirmed && (dependencyWarnings(manifest).length || manifest.mods.some((mod) => fileTrust(mod.id, mod.a) === "flagged") ||
      additions.some((mod) => fileTrust(mod.repo, mod.asset) === "flagged") || locals.length)) {
    throw new Error("Review unknown releases and local DLLs before applying this lobby.");
  }
  if (manifest.mods.some((mod) => isTou(mod.id) && mod.a && !touAssetMatches(mod.a, instance.arch, instance.store, instance.runtime))) {
    throw new Error("The pinned Town of Us file is for another game target. Choose a matching source.");
  }
  await simulateBrowserTransfers(
    [
      ...manifest.mods.map((requested) => requested.a ?? `${requested.id.split("/").at(-1) ?? "mod"}.dll`),
      ...(manifest.maps ?? []).map((id) => `${id}.lim`),
    ],
    onProgress,
  );
  const slug = (manifest.name ?? "imported-lobby")
    .toLowerCase()
    .replace(/[^a-z0-9]+/gu, "-")
    .replace(/^-|-$/gu, "")
    .slice(0, 16) || "imported-lobby";
  const bytes = new TextEncoder().encode(`${code}\0${gameInstanceId}`);
  const digest = new Uint8Array(await crypto.subtle.digest("SHA-256", bytes));
  const identity = Array.from(digest.subarray(0, 20), (byte) => byte.toString(16).padStart(2, "0")).join("");
  const profile: Profile = {
    id: `lobby-${slug}-${identity}`,
    name: manifest.name ?? "Imported lobby",
    crewColor: "#ffd23f",
    gameBuild: undefined,
    gameInstanceId,
    mods: manifest.mods.map((requested) => {
      const catalog = browserCatalog.find(
        (item) => item.id.toLowerCase() === requested.id.toLowerCase() || item.repo.toLowerCase() === requested.id.toLowerCase(),
      );
      const versions = fixtureVersions(requested.id);
      const version = requested.v;
      return {
        packageId: catalog?.id ?? requested.id,
        name: catalog?.name ?? requested.id.split("/").at(-1) ?? requested.id,
        repo: catalog?.repo ?? requested.id,
        version,
        versions: versions.includes(version) ? versions : [version, ...versions],
        enabled: true,
        source: catalog ? "catalog" : "github",
        tags: catalog?.tags ?? [],
        asset: requested.a,
      };
    }),
    levelimposterMaps: manifest.maps ?? [],
  };
  for (const personal of additions) {
    const identity = personal.repo.toLowerCase();
    const catalog = browserCatalog.find(
      (item) => item.id.toLowerCase() === identity || item.repo.toLowerCase() === identity,
    );
    const versions = fixtureVersions(personal.repo);
    profile.mods.push({
      packageId: personal.repo,
      name: personal.name ?? catalog?.name ?? personal.repo,
      repo: personal.repo,
      version: personal.tag,
      versions: versions.includes(personal.tag) ? versions : [personal.tag, ...versions],
      enabled: true,
      source: catalog ? "catalog" : "github",
      tags: catalog?.tags ?? [],
      managed: false,
      asset: personal.asset,
      personal: true,
    });
  }
  for (const local of locals) {
    profile.mods.push({ packageId: `local/${local.name}`, name: local.name, source: "file", version: "local", versions: [], enabled: true, personal: true, tags: [] });
  }
  return replaceBrowserProfile(profile);
}

// -------------------------------------------------------- plugin ownership
export async function listUnmanagedPlugins(
  gamePath: string,
  profileId: string,
): Promise<UnmanagedPlugin[]> {
  if (inTauri) {
    return invoke<UnmanagedPlugin[]>("list_unmanaged_plugins", { gamePath, profileId });
  }
  if (!gamePath.trim()) throw new Error("Choose an original Among Us source first.");
  return [];
}

export async function quarantineUnmanagedPlugins(
  gamePath: string,
  profileId: string,
  paths: Pick<UnmanagedPlugin, "path" | "sha256">[],
): Promise<UnmanagedPlugin[]> {
  if (inTauri) {
    return invoke<UnmanagedPlugin[]>("quarantine_unmanaged_plugins", { gamePath, profileId, paths });
  }
  if (!gamePath.trim()) throw new Error("Choose an original Among Us source first.");
  if (paths.length === 0) throw new Error("Select at least one plugin.");
  return [];
}

export async function deleteUnmanagedPlugins(
  gamePath: string,
  profileId: string,
  paths: Pick<UnmanagedPlugin, "path" | "sha256">[],
): Promise<UnmanagedPlugin[]> {
  if (inTauri) {
    return invoke<UnmanagedPlugin[]>("delete_unmanaged_plugins", { gamePath, profileId, paths });
  }
  if (!gamePath.trim()) throw new Error("Choose an original Among Us source first.");
  if (paths.length === 0) throw new Error("Select at least one plugin.");
  return [];
}

export async function importUnmanagedPlugins(
  gamePath: string,
  profileId: string,
  paths: Pick<UnmanagedPlugin, "path" | "sha256">[],
): Promise<Profile> {
  if (inTauri) {
    return invoke<Profile>("import_unmanaged_plugins", { gamePath, profileId, paths });
  }
  if (!gamePath.trim()) throw new Error("Choose an original Among Us source first.");
  if (paths.length === 0) throw new Error("Select at least one plugin.");
  const profile = browserProfiles.find((candidate) => candidate.id === profileId);
  if (!profile) throw new Error("Profile not found.");
  return structuredClone(profile);
}

// ------------------------------------------------------------ loader + launch

export interface LoaderStatus {
  gameFound: boolean;
  winhttp: boolean;
  preloader: boolean;
  current: boolean;
  installedVersion?: string | null;
  dotnet: boolean;
  steamAppid: boolean;
  profilePlugins: number;
  gamePlugins: number;
  runtime: Runtime;
  runtimeReady: boolean;
  workspaceReady: boolean;
  workspacePath?: string | null;
}

export async function loaderStatus(gamePath: string, profileId: string): Promise<LoaderStatus> {
  if (inTauri) return invoke<LoaderStatus>("loader_status", { gamePath, profileId });
  if (!gamePath.trim()) throw new Error("Choose an original Among Us source first.");
  return {
    gameFound: true,
    winhttp: true,
    preloader: true,
    current: true,
    installedVersion: "6.0.0-be.735",
    dotnet: true,
    steamAppid: true,
    profilePlugins: browserProfiles.find((profile) => profile.id === profileId)?.mods.length ?? 0,
    gamePlugins: 0,
    runtime: "native",
    runtimeReady: true,
    workspaceReady: true,
    workspacePath: "Browser preview direct instance",
  };
}

export async function ensureLoader(
  gamePath: string,
  profileId: string,
  arch: string,
  onProgress?: ProgressHandler,
): Promise<string | null> {
  if (inTauri) {
    return invoke<string | null>("ensure_loader", {
      gamePath,
      profileId,
      arch,
      onProgress: progressChannel(onProgress),
    });
  }
  if (!gamePath.trim()) throw new Error("Choose an original Among Us source first.");
  await simulateBrowserTransfers(["BepInEx loader"], onProgress);
  return null;
}

/** Force-wipe and reinstall the BepInEx engine (fixes a stale/broken loader). */
export async function reinstallLoader(
  gamePath: string,
  profileId: string,
  arch: string,
  useLatestLoader = false,
): Promise<string | null> {
  if (inTauri) return invoke<string | null>("reinstall_loader", {
    gamePath,
    profileId,
    arch,
    useLatestLoader,
  });
  if (!gamePath.trim()) throw new Error("Choose an original Among Us source first.");
  return null;
}

function beginBrowserLaunch(profileId: string): void {
  if (browserRunning.has(profileId)) throw new Error("This profile is already running.");
  browserRunning.add(profileId);
}

export async function launchProfile(
  gamePath: string,
  profileId: string,
  onProgress?: ProgressHandler,
): Promise<string | null> {
  if (inTauri) {
    return invoke<string | null>("launch_profile", {
      gamePath,
      profileId,
      onProgress: progressChannel(onProgress),
    });
  }
  if (!gamePath.trim()) throw new Error("Choose an original Among Us source first.");
  await simulateBrowserTransfers(["direct profile instance"], onProgress);
  beginBrowserLaunch(profileId);
  return null;
}

export async function launchVanilla(
  gamePath: string,
  profileId: string,
  onProgress?: ProgressHandler,
): Promise<void> {
  if (inTauri) {
    await invoke<void>("launch_vanilla", {
      gamePath,
      profileId,
      onProgress: progressChannel(onProgress),
    });
    return;
  }
  if (!gamePath.trim()) throw new Error("Choose an original Among Us source first.");
  await simulateBrowserTransfers(["direct vanilla instance"], onProgress);
  beginBrowserLaunch(profileId);
}

/** Prepare the active profile in its isolated direct instance. */
export async function syncProfile(
  gamePath: string,
  profileId: string,
  onProgress?: ProgressHandler,
): Promise<string | null> {
  if (inTauri) {
    return invoke<string | null>("sync_profile", {
      gamePath,
      profileId,
      onProgress: progressChannel(onProgress),
    });
  }
  if (!gamePath.trim()) throw new Error("Choose an Among Us source first.");
  await simulateBrowserTransfers(["direct profile instance"], onProgress);
  return null;
}

export interface UpdateInfo {
  version: string;
  notes?: string;
}

let pendingAppUpdate: Update | null = null;
let pendingAppUpdateCheck: Promise<Update | null> | null = null;

async function getPendingAppUpdate(): Promise<Update | null> {
  if (!pendingAppUpdateCheck) {
    pendingAppUpdateCheck = (async () => {
      if (pendingAppUpdate) {
        await pendingAppUpdate.close();
        pendingAppUpdate = null;
      }
      pendingAppUpdate = await checkForAppUpdate({ timeout: 30_000 });
      return pendingAppUpdate;
    })();
  }
  const check = pendingAppUpdateCheck;
  try {
    return await check;
  } finally {
    if (pendingAppUpdateCheck === check) pendingAppUpdateCheck = null;
  }
}

/** Check the signed GitHub Releases update channel (null if up to date). */
export async function checkUpdate(): Promise<UpdateInfo | null> {
  if (!inTauri) return null;
  const update = await getPendingAppUpdate();
  if (!update) return null;
  return {
    version: update.version,
    notes: update.body?.trim() || undefined,
  };
}

/** Download, verify, install, and restart into the pending application update. */
export async function installUpdate(
  version: string,
  onProgress?: (progress: OperationProgress) => void,
): Promise<void> {
  if (!inTauri) throw new Error("Application updates require the installed desktop app.");
  const update = pendingAppUpdate;
  if (!update || update.version !== version) throw new Error("The available update changed. Check again to review the new version.");
  await invoke<void>("check_update_ready");
  let bytesReceived = 0;
  let bytesTotal: number | undefined;
  try {
    await update.download((event) => {
      if (event.event === "Started") {
        bytesTotal = event.data.contentLength;
        onProgress?.({
          phase: "downloading",
          message: `Downloading Perfect Sync ${update.version}`,
          bytesReceived,
          bytesTotal,
        });
      } else if (event.event === "Progress") {
        bytesReceived += event.data.chunkLength;
        onProgress?.({
          phase: "downloading",
          message: `Downloading Perfect Sync ${update.version}`,
          bytesReceived,
          bytesTotal,
        });
      } else {
        onProgress?.({
          phase: "finalizing",
          message: "Checking game sessions before installation",
        });
      }
    });
    await invoke<void>("check_update_ready");
    onProgress?.({ phase: "finalizing", message: "Installing the verified update and restarting Perfect Sync" });
    await update.install();
  } catch (error) {
    pendingAppUpdate = null;
    await update.close().catch(() => undefined);
    throw error;
  }
  pendingAppUpdate = null;
  await update.close().catch(() => undefined);
  await relaunch();
}

// ----------------------------------------------------------- lobby sharing
/** Custom URI scheme the Tauri shell registers for one-click lobby links. */
export const LOBBY_SCHEME = "perfectsync";

/** A clickable deep link that opens Perfect Sync straight onto this lobby. */
export function lobbyDeepLink(code: string): string {
  return `${LOBBY_SCHEME}://lobby/${code}`;
}

export const LOBBY_WEB_BASE = "https://artriy.github.io/Perfect-Sync/";

export function webLobbyLink(name: string, code: string): string {
  return `${LOBBY_WEB_BASE}#lobby=${encodeURIComponent(name.trim())}&code=${encodeURIComponent(code)}`;
}

function escapeDiscordLabel(value: string): string {
  return value
    .replace(/[\u0000-\u001f\u007f-\u009f]/gu, " ")
    .replace(/([\\`*_{}\[\]()<>#+\-.!|~])/gu, "\\$1");
}

export function discordShare(name: string, code: string): string {
  return `[${escapeDiscordLabel(name)}](${webLobbyLink(name, code)})`;
}

/** Pull a PERFECT- code out of a raw code, a deep link, or a markdown link. */
export function extractLobbyCode(input: string): string | null {
  if (input.length > MAX_CODE_LENGTH + 4096) return null;
  const value = input.trim();
  const url = value.match(/^\[(?:\\.|[^\\\]])*\]\(([^()\s]+)\)$/u)?.[1] ?? value;
  let code = url;
  if (url.startsWith(`${LOBBY_SCHEME}://lobby/`)) {
    code = url.slice(`${LOBBY_SCHEME}://lobby/`.length);
  } else if (url.startsWith(`${LOBBY_WEB_BASE}#`) || (!inTauri && url.startsWith(`${location.origin}${location.pathname}#`))) {
    const params = new URLSearchParams(url.slice(url.indexOf("#") + 1));
    const codes = params.getAll("code");
    if (codes.length !== 1 || params.getAll("lobby").length > 1 || [...params.keys()].some((key) => key !== "code" && key !== "lobby")) return null;
    code = codes[0];
  }
  return code.length <= MAX_CODE_LENGTH && /^PERFECT-[A-Za-z0-9_-]+\.[0-9a-fA-F]{4}$/u.test(code) ? code : null;
}

/** Subscribe to incoming perfectsync:// links (cold start + while running). */
export async function onLobbyLink(cb: (code: string) => void): Promise<(() => void) | void> {
  const DUPLICATE_EVENT_WINDOW_MS = 1_000;
  let lastDelivery: { code: string; at: number } | null = null;
  const deliver = (urls: string[]) => {
    const codes = new Set(urls.map(extractLobbyCode).filter((candidate): candidate is string => !!candidate));
    if (codes.size !== 1) return;
    const [code] = codes;
    const now = Date.now();
    if (lastDelivery?.code === code && now - lastDelivery.at < DUPLICATE_EVENT_WINDOW_MS) return;
    lastDelivery = { code, at: now };
    cb(code);
  };

  if (!inTauri) {
    const deliverLocation = () => deliver([window.location.href]);
    window.addEventListener("hashchange", deliverLocation);
    window.addEventListener("popstate", deliverLocation);
    deliverLocation();
    return () => {
      window.removeEventListener("hashchange", deliverLocation);
      window.removeEventListener("popstate", deliverLocation);
    };
  }

  const unlisten = await onOpenUrl(deliver);
  try {
    deliver((await getCurrentDeepLinks()) ?? []);
  } catch (error) {
    unlisten();
    throw new Error(`Could not read the current lobby link: ${String(error)}`);
  }
  return unlisten;
}
