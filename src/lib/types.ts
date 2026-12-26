
export type Arch = "x86" | "x64";
export type Store = "steam" | "epic" | "itch" | "msstore" | "manual";
export type Runtime = "native" | "proton" | "wine" | "crossover" | "whisky" | "bottles"
  | "metalsharp" | "metalsharp-fex" | "metalsharp-rosetta";
export type Trust = "trusted" | "community" | "flagged";
export type GithubTokenAction =
  | { kind: "unchanged" }
  | { kind: "set"; token: string }
  | { kind: "clear" };
export type ModTag =
  | "role"
  | "all-client"
  | "host-only"
  | "map"
  | "cosmetic"
  | "library"
  | "loader";
export type ModSource = "catalog" | "github" | "file";

export interface ProfileMod {
  packageId: string;
  name: string;
  repo?: string;
  version: string;
  /** available versions for the upgrade/downgrade picker (newest first) */
  versions: string[];
  enabled: boolean;
  source: ModSource;
  tags: ModTag[];
  /** dependencies + the loader are auto-managed and rendered dimmed */
  managed?: boolean;
  /** a newer release exists; value is the newer version */
  update?: string;
  updateAsset?: string;
  personal?: boolean;
  /** installed plugin file name (backend-tracked) */
  file?: string;
  /** exact release asset selected for this installed mod */
  asset?: string;
}

export interface Profile {
  id: string;
  name: string;
  crewColor: string;
  /** reference info only; the app does not change the game version in v1 */
  gameBuild?: string;
  /** exact configured original Among Us source selected and persisted for this profile */
  gameInstanceId?: string;
  mods: ProfileMod[];
  /** exact LevelImposter maps installed for this profile */
  levelimposterMaps?: string[];
}

export interface CatalogItem {
  id: string;
  name: string;
  repo: string;
  summary: string;
  tags: ModTag[];
  latest: string;
  /** catalog package ids installed automatically unless excluded during review */
  dependencies?: string[];
  /** dependency package ids already supplied by this release bundle */
  provides?: string[];
  /** semver requirements keyed by direct dependency id */
  dependencyVersions?: Record<string, string>;
  /** related packages that should warn when absent, but are never installed automatically */
  recommendedDependencies?: string[];
  /** package components supplied by the selected release bundle, not separate downloads */
  included?: string[];
  /** vetting tier: trusted (curated) | community (listed) | flagged (unknown) */
  trust?: Trust;
}

export interface ModInstallOption {
  preferred?: boolean;
  tag: string;
  assetName: string;
  size: number;
}

export interface ModInstallSelection {
  id: string;
  repo: string;
  name: string;
  tag: string;
  assetName: string;
  /** true when this selection is included only as an auto-managed dependency */
  managed: boolean;
}

export interface OperationProgress {
  phase: "preparing" | "resolving" | "downloading" | "copying" | "verifying" | "installing" | "finalizing";
  message: string;
  bytesReceived?: number;
  bytesTotal?: number;
}

export interface LevelImposterMap {
  id: string;
  name: string;
  thumbnailUrl?: string;
  authorName: string;
  description: string;
}

/** one line in the lobby-code apply diff */
export interface DiffItem {
  name: string;
  repo?: string;
  tags: ModTag[];
  action: "install" | "change" | "ok";
  from?: string;
  to?: string;
  /** Exact release asset requested by the lobby manifest. */
  asset?: string;
  detail: string;
  trust?: Trust;
}

export type GameStatus = "checking" | "unknown" | "starting" | "running" | "stopping" | "stopped";

/** A detected Among Us install (from the backend `detect_games`). */
export interface GameInstall {
  path: string;
  store: Store;
  arch: Arch;
  /** how the game runs: native (Windows) or via Proton/Wine/CrossOver */
  runtime?: Runtime;
  runtimeOptions?: Runtime[];
  /** detected Among Us build/version when readable */
  build?: string;
  /** legacy writability diagnostic; Perfect Sync never writes to the original source */
  writable?: boolean;
  /** true when no known mod-loader artifacts are present in the original source */
  sourceClean?: boolean;
  /** existing root artifacts that prevent using this folder as an original source */
  sourceModArtifacts?: string[];
  sourceFingerprint?: string;
  sourceFileCount?: number;
  sourceByteCount?: number;
}

export interface GameInstance extends GameInstall {
  id: string;
  name: string;
  /** stable executable identity used to recover a renamed game folder */
  executableIdentity?: string;
  runtime: Runtime;
  linux?: { kind: "proton"; client: string } | { kind: "wine" | "bottles"; prefix: string };
}

export interface UnmanagedPlugin {
  /** path relative to BepInEx/plugins, always using forward slashes */
  path: string;
  name: string;
  size: number;
  sha256: string;
  /** whether the bare DLL can be copied into this profile as a local mod */
  importable: boolean;
}

export interface PersonalLocalMod {
  path: string;
  name: string;
  enabled?: boolean;
}

export interface PersonalMod {
  repo: string;
  tag: string;
  asset: string;
  name?: string;
  /** when false, skipped from lobby merges; defaults to enabled */
  enabled?: boolean;
}

export interface Settings {
  gameInstances: GameInstance[];
  runtimeOptions?: Record<string, Runtime[]>;
  personalMods: PersonalMod[];
  /** local DLLs that should be installed into every profile */
  personalLocalMods?: PersonalLocalMod[];
  setupComplete: boolean;
  /** true after setup has recorded an exact original Among Us source */
  freshSourceSetupComplete?: boolean;
  /** don't warn on launch when BepInEx isn't fully installed */
  skipLaunchWarning?: boolean;
  /** id of the profile to re-select on startup */
  activeProfile?: string;
  /** custom root for direct profile instances and package caches; omitted for the platform default */
  storagePath?: string;
  supportLogging?: boolean;
  /** whether a GitHub token is stored in the native credential store */
  hasGithubToken: boolean;
  /** warning returned after malformed settings were quarantined */
  recoveryWarning?: string;
  /** storage root active in this process */
  activeStoragePath: string;
  /** platform-local storage root used when no custom location is selected */
  defaultStoragePath: string;
  /** warning when configured storage was unavailable or old copies could not be removed */
  storageWarning?: string;
}
