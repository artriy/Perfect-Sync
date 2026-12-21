import { useEffect, useMemo, useRef, useState } from "react";
import { TopBar } from "./components/TopBar";
import { Sidebar } from "./components/Sidebar";
import { MainPanel } from "./components/MainPanel";
import { LobbyCodeModal } from "./components/LobbyCodeModal";
import { AddModPanel } from "./components/AddModPanel";
import { BatchInstallReview } from "./components/BatchInstallReview";
import { BatchUpdateReview } from "./components/BatchUpdateReview";
import { MapBrowserPanel } from "./components/MapBrowserPanel";
import { SettingsModal } from "./components/SettingsModal";
import { ReleasePicker } from "./components/ReleasePicker";
import { ShareModal } from "./components/ShareModal";
import { SetupModal, type SetupSelection } from "./components/SetupModal";
import { LaunchWarning } from "./components/LaunchWarning";
import { MainModWarning } from "./components/MainModWarning";
import { UnmanagedPluginsModal } from "./components/UnmanagedPluginsModal";
import { Toast, type ToastState } from "./components/Toast";
import {
  OperationProgressModal,
  type OperationActivity,
  type OperationScope,
} from "./components/OperationProgressModal";
import * as bridge from "./lib/bridge";
import { CREW } from "./lib/palette";
import { parseGithubUrl } from "./lib/github";
import { gamePathKey, runtimeName } from "./lib/gamePath";
import { isTou } from "./lib/bundles";
import { profileCatalogIndex } from "./lib/catalogDiscovery";
import { afterDialogsClose } from "./lib/useModalFocus";
import { findMainMods, type MainMod, type MainModCandidate } from "./lib/mainMods";
import type {
  GameStatus,
  CatalogItem,
  GameInstall,
  GameInstance,
  LevelImposterMap,
  ModInstallSelection,
  OperationProgress,
  GithubTokenAction,
  Profile,
  Runtime,
  Settings,
  Store,
  Trust,
  UnmanagedPlugin,
} from "./lib/types";

const CREW_CYCLE = Object.values(CREW);
const OPERATION_BUSY = new Error("Another operation is already in progress.");
const UNMANAGED_REVIEW_CANCELLED = new Error("Unmanaged plugin review was canceled.");
const MOD_UPDATE_REFRESH_MS = 5 * 60_000;

const INSTANCE_NAMES: Record<Store, string> = {
  steam: "Steam",
  epic: "Epic Games",
  itch: "itch.io",
  msstore: "Microsoft Store",
  manual: "Among Us",
};

const EMPTY_SETTINGS: Settings = {
  gameInstances: [],
  personalMods: [],
  setupComplete: false,
  supportLogging: false,
  hasGithubToken: false,
  freshSourceSetupComplete: false,
  activeStoragePath: "",
  defaultStoragePath: "",
};
interface StartupResult {
  settings: Settings;
  catalog: CatalogItem[];
  profiles: Profile[];
  catalogError: string | null;
  freshSourceMigration: boolean;
}

interface TrackedOperation {
  scope: OperationScope;
  title: string;
  message: string;
}

interface UnmanagedPluginPrompt {
  profileId: string;
  profileName: string;
  instanceName: string;
  gamePath: string;
  plugins: UnmanagedPlugin[];
  continuation: boolean;
}
interface ProfileSelectionIntent {
  request: number;
  id: string;
}

interface GameInstanceSelectionIntent {
  request: number;
  profileId: string;
  desiredId: string;
  persistedId?: string;
}

interface ModToggleIntent {
  request: number;
  profileId: string;
  packageId: string;
  desired: boolean;
  persisted: boolean;
}


function messageFrom(error: unknown): string {
  const message = error instanceof Error ? error.message : String(error);
  if (/(source|original).*(unavailable|not found|does not exist|cannot be reached)|cannot access.*(source|original)/i.test(message)) {
    return `The recorded original Among Us source is unavailable. Existing valid direct instances can still launch. Reconnect its drive or choose the exact original folder again in Settings before building or repairing. ${message}`;
  }
  if (/(source.*(fingerprint|build).*(changed|differ|mismatch)|source changed)/i.test(message)) {
    return `The original Among Us source changed since its source record was saved. Check the original source in Settings and save its updated fingerprint and build before rebuilding this direct instance. ${message}`;
  }
  if (/(storage.*(inside|overlap|contain).*(source|among us)|(source|among us).*(inside|overlap|contain).*storage|storage.*(source|among us).*cannot contain|cannot contain one another|unsafe storage)/i.test(message)) {
    return `Perfect Sync storage overlaps the original Among Us source. Move storage to a non-overlapping location in Settings before building a direct instance. ${message}`;
  }
  if (/(invalid.*(source|among us)|(source|among us).*(invalid|not (?:a )?valid)|mod-loader artifacts|among us executable|non-link directory|regular.*directory)/i.test(message)) {
    return `The selected original Among Us source is invalid. Verify or repair the game in its store, then check the original folder again. ${message}`;
  }
  return message;
}

export function App() {
  const [loaded, setLoaded] = useState(false);
  const [profiles, setProfiles] = useState<Profile[]>([]);
  const [activeId, setActiveId] = useState("");
  const [session, setSession] = useState<{ profileId: string; state: GameStatus; error?: string }>({ profileId: "", state: "checking" });
  const sessionGeneration = useRef(0);
  const [pollRequest, setPollRequest] = useState(0);
  const [operationBusy, setOperationBusy] = useState(false);
  const [operationActivity, setOperationActivity] = useState<OperationActivity | null>(null);
  const [profileMutationCount, setProfileMutationCount] = useState(0);
  const [pendingGameInstanceProfiles, setPendingGameInstanceProfiles] = useState<Set<string>>(new Set());
  const [pendingModToggles, setPendingModToggles] = useState<Set<string>>(new Set());
  const [queuedCode, setQueuedCode] = useState<string | null>(null);

  const operationRef = useRef(false);
  const startupPromiseRef = useRef<Promise<StartupResult> | null>(null);
  const operationActivityId = useRef(0);
  const updateRequests = useRef(new Map<string, number>());
  const lastUpdateRefresh = useRef(-Infinity);
  const catalogRequest = useRef(0);
  const [catalogError, setCatalogError] = useState<string | null>(null);
  const [updateFailure, setUpdateFailure] = useState<string | null>(null);
  const mainModWarningResolver = useRef<((confirmed: boolean) => void) | null>(null);
  const unmanagedPluginResolver = useRef<((resolved: boolean) => void) | null>(null);
  const profileSelectionRequest = useRef(0);
  const profileSelectionIntent = useRef<ProfileSelectionIntent | null>(null);
  const profileSelectionWorker = useRef(false);
  const persistedActiveProfile = useRef("");
  const gameInstanceSelectionRequest = useRef(0);
  const gameInstanceSelectionIntents = useRef(new Map<string, GameInstanceSelectionIntent>());
  const gameInstanceSelectionWorkers = useRef(new Set<string>());
  const modToggleRequest = useRef(0);
  const modToggleIntents = useRef(new Map<string, ModToggleIntent>());
  const modToggleWorkers = useRef(new Set<string>());
  const profileMutationQueue = useRef<Promise<void>>(Promise.resolve());
  const profileMutationCountRef = useRef(0);
  const profileUpdateRefreshRef = useRef<Promise<void> | null>(null);
  const [refreshWarning, setRefreshWarning] = useState<string | null>(null);
  const profilesRef = useRef<Profile[]>([]);
  const activeIdRef = useRef("");
  const settingsRef = useRef<Settings>(EMPTY_SETTINGS);

  const [games, setGames] = useState<GameInstall[]>([]);
  const [settings, setSettings] = useState<Settings>(EMPTY_SETTINGS);
  const [catalog, setCatalog] = useState<CatalogItem[]>([]);
  profilesRef.current = profiles;
  settingsRef.current = settings;
  activeIdRef.current = activeId;
  const [update, setUpdate] = useState<bridge.UpdateInfo | null>(null);
  const [updateDismissed, setUpdateDismissed] = useState(false);
  const [startupError, setStartupError] = useState<string | null>(null);
  const [freshSourceMigration, setFreshSourceMigration] = useState(false);

  const [addOpen, setAddOpen] = useState(false);
  const [selectedCatalogIds, setSelectedCatalogIds] = useState<string[]>([]);
  const [batchReview, setBatchReview] = useState<{ items: CatalogItem[]; reason?: string } | null>(null);
  const [mapsOpen, setMapsOpen] = useState(false);
  const [updateReviewOpen, setUpdateReviewOpen] = useState(false);
  const [lobbyOpen, setLobbyOpen] = useState(false);
  const [lobbyCode, setLobbyCode] = useState<string | undefined>(undefined);
  const [settingsOpen, setSettingsOpen] = useState(false);
  const [setupOpen, setSetupOpen] = useState(false);
  const [shareOpen, setShareOpen] = useState(false);
  const [launchWarn, setLaunchWarn] = useState<Profile | null>(null);
  const [mainModWarning, setMainModWarning] = useState<{
    mods: MainMod[];
    actionLabel: string;
  } | null>(null);
  const [unmanagedPlugins, setUnmanagedPlugins] = useState<UnmanagedPlugin[]>([]);
  const [unmanagedLoading, setUnmanagedLoading] = useState(false);
  const [unmanagedScanError, setUnmanagedScanError] = useState<string | null>(null);
  const [unmanagedPrompt, setUnmanagedPrompt] = useState<UnmanagedPluginPrompt | null>(null);
  const [pickerTarget, setPickerTarget] = useState<{
    repo: string;
    name: string;
    trust: Trust;
    currentVersion?: string;
    recommendedVersion?: string;
    requestedTag?: string;
    requestedAsset?: string;
    returnToAdd?: boolean;
  } | null>(null);

  const [toast, setToast] = useState<ToastState | null>(null);
  const toastId = useRef(0);
  const notify = (msg: string, kind: "success" | "error" = "success") => {
    toastId.current += 1;
    const id = toastId.current;
    setToast((current) => (current?.kind === "error" && kind === "success" ? current : { id, msg, kind }));
    if (kind === "success") {
      window.setTimeout(() => setToast((current) => (current?.id === id ? null : current)), 2600);
    }
  };
  const preservePendingProfileState = (updated: Profile): Profile => {
    const pendingInstance = gameInstanceSelectionIntents.current.get(updated.id);
    let preserved = pendingInstance
      ? { ...updated, gameInstanceId: pendingInstance.desiredId }
      : updated;
    if (modToggleIntents.current.size > 0) {
      preserved = {
        ...preserved,
        mods: preserved.mods.map((mod) => {
          const pending = modToggleIntents.current.get(`${updated.id}\0${mod.packageId}`);
          return pending ? { ...mod, enabled: pending.desired } : mod;
        }),
      };
    }
    return preserved;
  };


  const refreshProfileUpdates = async (snapshot: Profile): Promise<string[]> => {
    const instance = settingsRef.current.gameInstances.find((row) => row.id === snapshot.gameInstanceId);
    if (!instance || !snapshot.mods.some((mod) => mod.source !== "file" && !mod.managed)) return [];
    const sequence = (updateRequests.current.get(snapshot.id) ?? 0) + 1;
    updateRequests.current.set(snapshot.id, sequence);
    const { profile: refreshed, failures } = await bridge.checkModUpdates(snapshot.id, instance.arch);
    if (updateRequests.current.get(snapshot.id) !== sequence || refreshed.gameInstanceId !== instance.id) return [];
    const refreshedMods = new Map(refreshed.mods.map((mod) => [mod.packageId, mod]));
    setProfiles((current) => {
      const index = current.findIndex((profile) => profile.id === snapshot.id && profile.gameInstanceId === instance.id);
      if (index < 0 || updateRequests.current.get(snapshot.id) !== sequence) return current;
      const profile = current[index];
      let changed = false;
      const mods = profile.mods.map((mod) => {
        const row = refreshedMods.get(mod.packageId);
        if (!row || row.version !== mod.version || row.asset !== mod.asset || row.repo !== mod.repo ||
          row.enabled !== mod.enabled || (row.update === mod.update && row.updateAsset === mod.updateAsset)) return mod;
        changed = true;
        return { ...mod, update: row.update, updateAsset: row.updateAsset };
      });
      if (!changed) return current;
      const next = [...current];
      next[index] = { ...profile, mods };
      return next;
    });
    return failures;
  };

  const refreshModUpdates = (): Promise<void> => {
    if (profileUpdateRefreshRef.current) return profileUpdateRefreshRef.current;
    lastUpdateRefresh.current = performance.now();
    const targets = [...profilesRef.current].sort((left, right) => Number(right.id === activeIdRef.current) - Number(left.id === activeIdRef.current));
    const failures: string[] = [];
    const worker = async () => {
      while (targets.length > 0) {
        const profile = targets.shift()!;
        try {
          failures.push(...await refreshProfileUpdates(profile));
        } catch (error) {
          failures.push(`${profile.name}: ${messageFrom(error)}`);
        }
      }
    };
    const refresh = Promise.all([worker(), worker()]).then(() => {
      setRefreshWarning(failures.length ? `${failures.length} update check${failures.length === 1 ? "" : "s"} failed. ${failures[0]}` : null);
    }).finally(() => { profileUpdateRefreshRef.current = null; });
    profileUpdateRefreshRef.current = refresh;
    return refresh;
  };

  const requestMainModConfirmation = (
    existing: readonly MainModCandidate[],
    incoming: readonly MainModCandidate[],
    actionLabel: string,
  ): Promise<boolean> => {
    if (findMainMods(incoming).length === 0) return Promise.resolve(true);
    const mods = findMainMods([...existing, ...incoming]);
    if (mods.length <= 1) return Promise.resolve(true);
    if (mainModWarningResolver.current) return Promise.resolve(false);

    const { promise, resolve } = Promise.withResolvers<boolean>();
    mainModWarningResolver.current = resolve;
    setMainModWarning({ mods, actionLabel });
    return promise;
  };

  const resolveMainModWarning = (confirmed: boolean) => {
    const resolve = mainModWarningResolver.current;
    mainModWarningResolver.current = null;
    setMainModWarning(null);
    resolve?.(confirmed);
  };


  const beginProfileMutation = () => {
    profileMutationCountRef.current += 1;
    setProfileMutationCount(profileMutationCountRef.current);
  };

  const endProfileMutation = () => {
    profileMutationCountRef.current = Math.max(0, profileMutationCountRef.current - 1);
    setProfileMutationCount(profileMutationCountRef.current);
  };

  const enqueueProfileMutation = (action: () => Promise<void>) => {
    profileMutationQueue.current = profileMutationQueue.current.then(action, action);
  };

  const beginOperation = (): boolean => {
    if (operationRef.current || profileMutationCountRef.current > 0) return false;
    operationRef.current = true;
    setOperationBusy(true);
    return true;
  };

  const endOperation = () => {
    operationRef.current = false;
    setOperationBusy(false);
  };

  const exclusive = async <T,>(action: () => Promise<T>): Promise<T> => {
    if (!beginOperation()) throw OPERATION_BUSY;
    try {
      return await action();
    } finally {
      endOperation();
    }
  };

  const trackedExclusive = async <T,>(
    descriptor: TrackedOperation,
    action: (report: (progress: OperationProgress) => void) => Promise<T>,
  ): Promise<T> => {
    if (!beginOperation()) throw OPERATION_BUSY;
    const id = ++operationActivityId.current;
    const operation = { id, scope: descriptor.scope, title: descriptor.title, startedAt: Date.now() };
    setOperationActivity({
      ...operation,
      phase: "preparing",
      message: descriptor.message,
      reportedAt: operation.startedAt,
    });
    const report = (progress: OperationProgress) => {
      const reportedAt = Date.now();
      setOperationActivity((current) => current?.id === id ? { ...operation, ...progress, reportedAt } : current);
    };
    try {
      return await action(report);
    } finally {
      setOperationActivity((current) => current?.id === id ? null : current);
      endOperation();
    }
  };

  const installApplicationUpdate = async (available: bridge.UpdateInfo) => {
    await trackedExclusive(
      {
        scope: "release",
        title: `Updating Perfect Sync to ${available.version}`,
        message: "Checking for running game sessions",
      },
      (report) => bridge.installUpdate(available.version, report),
    );
  };

  useEffect(() => {
    const root = document.documentElement;
    const usePointerFocus = () => {
      root.dataset.inputModality = "pointer";
    };
    const useKeyboardFocus = () => {
      root.dataset.inputModality = "keyboard";
    };
    usePointerFocus();
    window.addEventListener("pointerdown", usePointerFocus, true);
    window.addEventListener("keydown", useKeyboardFocus, true);
    return () => {
      window.removeEventListener("pointerdown", usePointerFocus, true);
      window.removeEventListener("keydown", useKeyboardFocus, true);
      delete root.dataset.inputModality;
    };
  }, []);

  useEffect(() => () => {
    const mainModResolve = mainModWarningResolver.current;
    mainModWarningResolver.current = null;
    mainModResolve?.(false);
    const unmanagedResolve = unmanagedPluginResolver.current;
    unmanagedPluginResolver.current = null;
    unmanagedResolve?.(false);
  }, []);

  useEffect(() => {
    let current = true;
    if (!startupPromiseRef.current) {
      if (!beginOperation()) return;
      startupPromiseRef.current = (async (): Promise<StartupResult> => {
        const loadedSettings = await bridge.getSettings();
        const [loadedProfiles, loadedCatalog] = await Promise.all([
          bridge.loadProfiles(),
          bridge.loadCatalog().then((entries) => ({ entries, error: null }), (error: unknown) => ({ entries: [], error: messageFrom(error) })),
        ]);
        let nextProfiles = loadedProfiles;
        if (nextProfiles.length === 0) {
          const starter = await bridge.saveProfile({
            id: "my-mods",
            name: "My mods",
            crewColor: CREW.violet,
            mods: [],
          });
          nextProfiles = [starter];
        }

        return {
          settings: loadedSettings,
          catalog: loadedCatalog.entries,
          catalogError: loadedCatalog.error,
          profiles: nextProfiles,
          freshSourceMigration:
            loadedSettings.setupComplete && !loadedSettings.freshSourceSetupComplete,
        };
      })().finally(endOperation);
    }

    void startupPromiseRef.current
      .then((result) => {
        if (!current) return;
        setCatalogError(result.catalogError);
        const persisted = result.settings.activeProfile;
        const selectedProfileId =
          persisted && result.profiles.some((profile) => profile.id === persisted)
            ? persisted
            : result.profiles[0].id;
        persistedActiveProfile.current = selectedProfileId;
        setSettings({ ...result.settings, activeProfile: selectedProfileId });
        setFreshSourceMigration(result.freshSourceMigration);
        setCatalog(result.catalog);
        setProfiles(result.profiles);
        setActiveId(selectedProfileId);
        setLoaded(true);
        if (result.settings.recoveryWarning) notify(messageFrom(result.settings.recoveryWarning), "error");
        if (result.settings.storageWarning) notify(messageFrom(result.settings.storageWarning), "error");

        if (!result.settings.setupComplete || result.freshSourceMigration) {
          void bridge.detectGames()
            .then((detected) => { if (current) setGames(detected); })
            .catch((error) => { if (current) notify(`Game detection failed: ${messageFrom(error)}`, "error"); });
        } else {
          setGames(result.settings.gameInstances);
        }
        const request = ++catalogRequest.current;
        void bridge.refreshCatalog().then(() => bridge.loadCatalog())
          .then((refreshed) => {
            if (current && catalogRequest.current === request) {
              setCatalog(refreshed);
              setCatalogError(null);
            }
          })
          .catch((error) => {
            if (current && catalogRequest.current === request) setCatalogError(messageFrom(error));
          });

      })
      .catch((error) => {
        if (!current) return;
        setStartupError(messageFrom(error));
        setLoaded(true);
      });

    return () => {
      current = false;
    };
  }, []);

  useEffect(() => {
    if (!loaded || startupError) return;
    const refreshWhenVisible = () => {
      if (
        document.visibilityState === "visible" &&
        !operationRef.current && !profileMutationCountRef.current &&
        performance.now() - lastUpdateRefresh.current >= MOD_UPDATE_REFRESH_MS &&
        !document.querySelector('[aria-modal="true"]')
      ) {
        void refreshModUpdates();
      }
    };
    refreshWhenVisible();
    const timer = window.setInterval(refreshWhenVisible, MOD_UPDATE_REFRESH_MS);
    window.addEventListener("focus", refreshWhenVisible);
    document.addEventListener("visibilitychange", refreshWhenVisible);
    return () => {
      window.clearInterval(timer);
      window.removeEventListener("focus", refreshWhenVisible);
      document.removeEventListener("visibilitychange", refreshWhenVisible);
    };
  }, [loaded, startupError]);

  useEffect(() => {
    if (!loaded || startupError) return;
    let current = true;
    void bridge.checkUpdate().then((available) => {
      if (current) setUpdate(available);
    }).catch((error) => {
      if (current) setUpdateFailure(messageFrom(error));
    });
    return () => { current = false; };
  }, [loaded, startupError]);

  useEffect(() => {
    let current = true;
    let unlisten: (() => void) | undefined;
    void bridge.onLobbyLink((code) => {
      if (current) setQueuedCode(code);
    }).then((stop) => {
      if (!current) stop?.();
      else if (stop) unlisten = stop;
    }).catch((error) => {
      if (current) notify(`Lobby link failed: ${messageFrom(error)}`, "error");
    });
    return () => {
      current = false;
      unlisten?.();
    };
  }, []);

  const active = profiles.find((profile) => profile.id === activeId) ?? profiles[0];
  const gameStatus = active?.id === session.profileId ? session.state : "checking";
  const installedSnapshot = useMemo(() => active?.mods.flatMap((mod): [string, string][] => {
    const installed: [string, string][] = [[mod.packageId, mod.version]];
    if (mod.repo && mod.repo.toLowerCase() !== mod.packageId.toLowerCase()) installed.push([mod.repo, mod.version]);
    return installed;
  }) ?? [], [active?.mods]);
  const gameInstances = settings.gameInstances;
  const gameForProfile = (profile: Profile | undefined): GameInstance | null =>
    gameInstances.find((instance) => instance.id === profile?.gameInstanceId) ?? null;
  const activeGame = gameForProfile(active);
  const profileUsesTou = active?.mods.some((mod) => mod.enabled && isTou(mod.packageId)) ?? false;
  const gameDescription = activeGame ? `${activeGame.name} · ${activeGame.arch} · ${runtimeName(activeGame.runtime)}` : "";
  const busy = operationBusy || profileMutationCount > 0;
  const activePendingModIds = useMemo(() => {
    if (!active) return new Set<string>();
    const prefix = `${active.id}\0`;
    return new Set(
      [...pendingModToggles]
        .filter((key) => key.startsWith(prefix))
        .map((key) => key.slice(prefix.length)),
    );
  }, [active?.id, pendingModToggles]);
  const firstRun = loaded && !settings.setupComplete;

  useEffect(() => {
    if (!active || !queuedCode || firstRun || freshSourceMigration || busy) return;
    return afterDialogsClose(() => {
      setLobbyCode(queuedCode);
      setQueuedCode(null);
      setLobbyOpen(true);
    });
  }, [active, queuedCode, firstRun, freshSourceMigration, busy]);

  useEffect(() => {
    if (!active || !activeGame || firstRun || freshSourceMigration) return;
    const profileId = active.id;
    let current = true;
    let timer: number;
    let querying = false;
    const poll = async () => {
      if (!current || querying) return;
      window.clearTimeout(timer);
      const generation = sessionGeneration.current;
      let state: GameStatus = "unknown";
      let error: string | undefined;
      if (!operationRef.current && document.visibilityState === "visible") {
        querying = true;
        try {
          state = await bridge.gameRunning(profileId);
        } catch (reason) {
          error = messageFrom(reason);
        } finally {
          querying = false;
        }
        if (!current) return;
        if (generation === sessionGeneration.current) {
          setSession((previous) => previous.profileId === profileId && previous.state === state && previous.error === error
            ? previous : { profileId, state, error });
        }
      }
      timer = window.setTimeout(poll, state === "stopped" ? 5000 : 2000);
    };
    void poll();
    document.addEventListener("visibilitychange", poll);
    return () => {
      current = false;
      document.removeEventListener("visibilitychange", poll);
      window.clearTimeout(timer);
    };
  }, [active?.id, activeGame?.id, firstRun, freshSourceMigration, pollRequest]);

  useEffect(() => {
    if (!loaded || !active || !activeGame || firstRun || freshSourceMigration || pendingGameInstanceProfiles.has(active.id)) {
      setUnmanagedPlugins([]);
      setUnmanagedScanError(null);
      setUnmanagedLoading(false);
      return;
    }
    let current = true;
    setUnmanagedPlugins([]);
    setUnmanagedLoading(true);
    setUnmanagedScanError(null);
    void bridge
      .listUnmanagedPlugins(activeGame.path, active.id)
      .then((plugins) => {
        if (current) {
          setUnmanagedPlugins(plugins);
          setUnmanagedScanError(null);
        }
      })
      .catch((error) => {
        if (current) {
          setUnmanagedPlugins([]);
          setUnmanagedScanError(messageFrom(error));
        }
      })
      .finally(() => {
        if (current) setUnmanagedLoading(false);
      });
    return () => {
      current = false;
    };
  }, [loaded, active?.id, active?.gameInstanceId, activeGame?.path, firstRun, freshSourceMigration, pendingGameInstanceProfiles]);

  if (!loaded || !active) {
    return (
      <div className="flex h-[100dvh] flex-col">
        <TopBar />
        <main className="grid flex-1 place-items-center p-6">
          {!loaded ? <p role="status">Opening your profiles…</p> : (
            <section className="panel max-w-lg p-6">
              <h1 className="text-xl font-semibold">Could not open Perfect Sync</h1>
              <p role="alert" className="mt-2 break-words text-sm text-ink-dim [overflow-wrap:anywhere]">
                {startupError ?? "Could not load your profiles."}
              </p>
              <p className="mt-3 text-sm text-ink-muted">Check that your storage drive is connected and writable. Keep the original data in place.</p>
              <button type="button" onClick={() => location.reload()} className="ring-focus primary mt-5 px-5 py-2">Retry</button>
            </section>
          )}
        </main>
      </div>
    );
  }

  const patchProfile = (updated: Profile) => {
    const preserved = preservePendingProfileState(updated);
    setProfiles((current) => {
      if (!current.some((profile) => profile.id === updated.id)) return current;
      const next = current.map((profile) => profile.id === updated.id ? preserved : profile);
      profilesRef.current = next;
      return next;
    });
  };

  const requestUnmanagedPluginResolution = async (
    profile: Profile,
    continuation: boolean,
    targetInstance?: GameInstance,
  ): Promise<boolean> => {
    const instance = targetInstance ?? gameForProfile(profile);
    if (!instance) throw new Error("No Among Us source is assigned to this profile.");
    const plugins = await bridge.listUnmanagedPlugins(instance.path, profile.id);
    if (profile.id === activeIdRef.current) {
      setUnmanagedPlugins(plugins);
      setUnmanagedScanError(null);
    }
    if (plugins.length === 0) return true;
    if (unmanagedPluginResolver.current) return false;

    const { promise, resolve } = Promise.withResolvers<boolean>();
    unmanagedPluginResolver.current = resolve;
    setUnmanagedPrompt({
      profileId: profile.id,
      profileName: profile.name,
      instanceName: instance.name,
      gamePath: instance.path,
      plugins,
      continuation,
    });
    return promise;
  };

  const closeUnmanagedPluginPrompt = (resolved: boolean) => {
    const resolve = unmanagedPluginResolver.current;
    unmanagedPluginResolver.current = null;
    setUnmanagedPrompt(null);
    resolve?.(resolved);
  };

  const resolveUnmanagedPlugins = async (
    action: "quarantine" | "delete" | "import",
    paths: readonly string[],
  ): Promise<boolean> => {
    const prompt = unmanagedPrompt;
    if (!prompt) return true;
    const selectedPaths = paths.map((path) => {
      const file = prompt.plugins.find((plugin) => plugin.path === path);
      if (!file) throw new Error("The plugin selection changed. Reopen the review.");
      return { path, sha256: file.sha256 };
    });
    let updated: Profile | null = null;
    if (action === "quarantine") {
      await bridge.quarantineUnmanagedPlugins(prompt.gamePath, prompt.profileId, selectedPaths);
    } else if (action === "delete") {
      await bridge.deleteUnmanagedPlugins(prompt.gamePath, prompt.profileId, selectedPaths);
    } else {
      updated = await bridge.importUnmanagedPlugins(
        prompt.gamePath,
        prompt.profileId,
        selectedPaths,
      );
      patchProfile(updated);
    }
    const remaining = await bridge.listUnmanagedPlugins(prompt.gamePath, prompt.profileId);
    if (prompt.profileId === active.id) setUnmanagedPlugins(remaining);
    setUnmanagedScanError(null);
    const count = selectedPaths.length;
    const resultMessage = action === "quarantine"
      ? `Moved ${count} plugin${count === 1 ? "" : "s"} to the direct-instance quarantine.`
      : action === "delete"
        ? `Permanently deleted ${count} plugin${count === 1 ? "" : "s"} from the direct instance.`
        : `Added ${count} local plugin${count === 1 ? "" : "s"} to ${updated?.name ?? prompt.profileName}.`;
    if (remaining.length > 0) {
      setUnmanagedPrompt({ ...prompt, plugins: remaining });
      notify(`${resultMessage} ${remaining.length} still need${remaining.length === 1 ? "s" : ""} review.`);
      return false;
    }
    closeUnmanagedPluginPrompt(true);
    notify(resultMessage);
    return true;
  };

  const reviewUnmanagedPlugins = async (): Promise<void> => {
    if (!activeGame || unmanagedPluginResolver.current || !beginOperation()) return;
    setUnmanagedLoading(true);
    try {
      const plugins = await bridge.listUnmanagedPlugins(activeGame.path, active.id);
      setUnmanagedPlugins(plugins);
      setUnmanagedScanError(null);
      if (plugins.length === 0) {
        notify("No extra plugins were found in this direct profile instance.");
        return;
      }
      setUnmanagedPrompt({
        profileId: active.id,
        profileName: active.name,
        instanceName: activeGame.name,
        gamePath: activeGame.path,
        plugins,
        continuation: false,
      });
    } catch (error) {
      const message = messageFrom(error);
      setUnmanagedScanError(message);
      notify(`Could not inspect the game’s plugin folder: ${message}`, "error");
    } finally {
      setUnmanagedLoading(false);
      endOperation();
    }
  };

  const syncAuthoritativeProfile = async (
    profile: Profile,
    targetInstance?: GameInstance,
    onProgress?: (progress: OperationProgress) => void,
  ): Promise<string | null> => {
    if (!await requestUnmanagedPluginResolution(profile, true, targetInstance)) {
      throw UNMANAGED_REVIEW_CANCELLED;
    }
    const instance = targetInstance ?? gameForProfile(profile);
    if (!instance) throw new Error("No Among Us source is assigned to this profile.");
    return bridge.syncProfile(instance.path, profile.id, onProgress);
  };

  const trustOf = (id: string): Trust => {
    const identity = id.toLowerCase();
    return catalog.find(
      (item) => item.id.toLowerCase() === identity || item.repo.toLowerCase() === identity,
    )?.trust ?? "flagged";
  };

  const refreshProfileUpdatesInBackground = (profile: Profile, context: string): void => {
    void refreshProfileUpdates(profile)
      .then((failures) => { if (failures.length) setRefreshWarning(`${context}: ${failures.join("; ")}`); })
      .catch((error) => setRefreshWarning(`${context}: ${messageFrom(error)}`));
  };

  const selectSavedProfile = async (profile: Profile) => {
    setProfiles((current) => {
      const others = current.filter((row) => row.id !== profile.id);
      return [...others, profile];
    });
    try {
      await bridge.selectActiveProfile(profile.id);
    } catch (error) {
      throw new Error(`${profile.name} was saved but could not be selected. Select it in Profiles to retry. ${messageFrom(error)}`);
    }
    persistedActiveProfile.current = profile.id;
    activeIdRef.current = profile.id;
    setActiveId(profile.id);
    setSettings((current) => ({ ...current, activeProfile: profile.id }));
  };

  const ensureLoaderInternal = async (
    profile: Profile,
    onProgress?: (progress: OperationProgress) => void,
  ): Promise<string | null> => {
    const instance = gameForProfile(profile);
    if (!instance) throw new Error("Add an Among Us folder in Settings before installing BepInEx.");
    return bridge.ensureLoader(instance.path, profile.id, instance.arch, onProgress);
  };

  const selectProfile = (id: string): void => {
    if (id === activeIdRef.current || operationRef.current) return;
    if (!profilesRef.current.some((profile) => profile.id === id)) {
      notify("Profile not found.", "error");
      return;
    }
    const intent = { request: ++profileSelectionRequest.current, id };
    profileSelectionIntent.current = intent;
    activeIdRef.current = id;
    setActiveId(id);
    setSettings((current) => ({ ...current, activeProfile: id }));
    if (profileSelectionWorker.current) return;

    profileSelectionWorker.current = true;
    beginProfileMutation();
    void (async () => {
      try {
        while (profileSelectionIntent.current) {
          const current = profileSelectionIntent.current;
          try {
            await bridge.selectActiveProfile(current.id);
            persistedActiveProfile.current = current.id;
            if (profileSelectionIntent.current?.request === current.request) {
              profileSelectionIntent.current = null;
            }
          } catch (error) {
            if (profileSelectionIntent.current?.request !== current.request) continue;
            profileSelectionIntent.current = null;
            const rollbackId = persistedActiveProfile.current;
            activeIdRef.current = rollbackId;
            setActiveId(rollbackId);
            setSettings((settingsState) => ({ ...settingsState, activeProfile: rollbackId }));
            notify(`Could not select profile: ${messageFrom(error)}`, "error");
          }
        }
      } finally {
        profileSelectionWorker.current = false;
        endProfileMutation();
      }
    })();
  };

  const toggleMod = async (modId: string) => {
    if (operationRef.current || gameInstanceSelectionIntents.current.has(activeIdRef.current)) return;
    const profile = profilesRef.current.find((candidate) => candidate.id === activeIdRef.current);
    const mod = profile?.mods.find((candidate) => candidate.packageId === modId);
    const instance = settingsRef.current.gameInstances.find(
      (candidate) => candidate.id === profile?.gameInstanceId,
    );
    if (!profile || !mod || !instance) {
      notify("Assign an Among Us source before changing mods.", "error");
      return;
    }

    const key = `${profile.id}\0${modId}`;
    const previous = modToggleIntents.current.get(key);
    if (!(previous?.desired ?? mod.enabled) && findMainMods([mod]).length &&
        !await requestMainModConfirmation(profile.mods.filter((row) => row.enabled), [mod], "Enable anyway")) return;
    if (activeIdRef.current !== profile.id || operationRef.current) return;
    const intent: ModToggleIntent = {
      request: ++modToggleRequest.current,
      profileId: profile.id,
      packageId: modId,
      desired: !(previous?.desired ?? mod.enabled),
      persisted: previous?.persisted ?? mod.enabled,
    };
    modToggleIntents.current.set(key, intent);
    patchProfile({
      ...profile,
      mods: profile.mods.map((candidate) =>
        candidate.packageId === modId ? { ...candidate, enabled: intent.desired } : candidate
      ),
    });
    if (modToggleWorkers.current.has(key)) return;

    modToggleWorkers.current.add(key);
    beginProfileMutation();
    setPendingModToggles((current) => new Set(current).add(key));
    enqueueProfileMutation(async () => {
      try {
        while (modToggleIntents.current.has(key)) {
          const current = modToggleIntents.current.get(key)!;
          const currentProfile = profilesRef.current.find(
            (candidate) => candidate.id === current.profileId,
          );
          const currentMod = currentProfile?.mods.find(
            (candidate) => candidate.packageId === current.packageId,
          );
          const currentInstance = settingsRef.current.gameInstances.find(
            (candidate) => candidate.id === currentProfile?.gameInstanceId,
          );
          if (!currentProfile || !currentMod || !currentInstance) {
            if (modToggleIntents.current.get(key)?.request === current.request) {
              modToggleIntents.current.delete(key);
            }
            notify("The selected profile, mod, or Among Us source is no longer available.", "error");
            continue;
          }

          let saved: Profile;
          try {
            if (!await requestUnmanagedPluginResolution(currentProfile, true, currentInstance)) {
              throw UNMANAGED_REVIEW_CANCELLED;
            }
            if (modToggleIntents.current.get(key)?.request !== current.request) continue;
            saved = await bridge.setModEnabled(
              {
                ...currentProfile,
                gameInstanceId: currentInstance.id,
                mods: currentProfile.mods.map((candidate) => {
                  const pending = modToggleIntents.current.get(
                    `${current.profileId}\0${candidate.packageId}`,
                  );
                  const enabled =
                    candidate.packageId === current.packageId
                      ? current.desired
                      : pending?.persisted ?? candidate.enabled;
                  return enabled === candidate.enabled ? candidate : { ...candidate, enabled };
                }),
              },
              current.packageId,
              current.desired,
            );
          } catch (error) {
            const latest = modToggleIntents.current.get(key);
            if (latest?.request === current.request) {
              modToggleIntents.current.delete(key);
              const rollbackProfile = profilesRef.current.find(
                (candidate) => candidate.id === current.profileId,
              );
              if (rollbackProfile) {
                patchProfile({
                  ...rollbackProfile,
                  mods: rollbackProfile.mods.map((candidate) =>
                    candidate.packageId === current.packageId
                      ? { ...candidate, enabled: current.persisted }
                      : candidate
                  ),
                });
              }
              if (error !== UNMANAGED_REVIEW_CANCELLED) {
                notify(`Could not change ${currentMod.name}: ${messageFrom(error)}`, "error");
              }
            }
            continue;
          }

          const latest = modToggleIntents.current.get(key);
          if (latest) {
            modToggleIntents.current.set(key, { ...latest, persisted: current.desired });
          }
          patchProfile(saved);
          if (latest?.request !== current.request) continue;
          try {
            const warning = await bridge.syncProfile(currentInstance.path, saved.id);
            if (modToggleIntents.current.get(key)?.request !== current.request) continue;
            notify(warning ?? `${currentMod.name} ${current.desired ? "enabled" : "disabled"} for ${saved.name}`, warning ? "error" : "success");
          } catch (error) {
            if (modToggleIntents.current.get(key)?.request !== current.request) continue;
            notify(`${currentMod.name} was saved in ${saved.name}, but the managed copy needs preparation. ${messageFrom(error)}`, "error");
          }
          modToggleIntents.current.delete(key);
        }
      } finally {
        modToggleWorkers.current.delete(key);
        setPendingModToggles((current) => {
          const next = new Set(current);
          next.delete(key);
          return next;
        });
        endProfileMutation();
      }
    });
  };

  const removeMod = async (modId: string): Promise<void> => {
    try {
      const preflightProfile = profiles.find((candidate) => candidate.id === active.id);
      const preflightInstance = gameForProfile(preflightProfile);
      if (!preflightProfile || !preflightInstance) {
        throw new Error("Assign an Among Us source before removing mods.");
      }
      if (!await requestUnmanagedPluginResolution(preflightProfile, true, preflightInstance)) return;
      await trackedExclusive(
        {
          scope: "profile",
          title: "Removing profile mod",
          message: "Updating the selected profile",
        },
        async (report) => {
          const profile = profiles.find((candidate) => candidate.id === active.id);
          const instance = gameForProfile(profile);
          if (!profile || !instance) {
            throw new Error("The selected profile or Among Us source is no longer available.");
          }
          const name = profile.mods.find((mod) => mod.packageId === modId)?.name ?? "mod";
          const updated = await bridge.removeMod(profile, modId);
          patchProfile(updated);
          report({ phase: "finalizing", message: "Rebuilding the direct profile instance" });
          try {
            const warning = await bridge.syncProfile(instance.path, updated.id, report);
            notify(
              warning ? `Removed ${name}. ${warning}` : `Removed ${name} from the direct profile instance`,
              warning ? "error" : "success",
            );
          } catch (error) {
            notify(
              `${name} was removed from the profile, but its direct instance could not be rebuilt: ${messageFrom(error)}`,
              "error",
            );
          }
        },
      );
    } catch (error) {
      if (error !== OPERATION_BUSY) notify(messageFrom(error), "error");
      throw error;
    }
  };

  const newProfile = async () => {
    try {
      await exclusive(async () => {
        const number = profiles.filter((profile) => profile.name.startsWith("New profile")).length + 1;
        const proposed: Profile = {
          id: `new-${Date.now()}`,
          name: `New profile ${number}`,
          crewColor: CREW_CYCLE[profiles.length % CREW_CYCLE.length],
          gameInstanceId: activeGame?.id,
          mods: [],
        };
        const saved = await bridge.saveProfile(proposed);
        await selectSavedProfile(saved);
      });
    } catch (error) {
      if (error !== OPERATION_BUSY) notify(messageFrom(error), "error");
    }
  };

  const openAddPanel = () => {
    if (operationRef.current) return;
    setSelectedCatalogIds([]);
    setMapsOpen(false);
    setAddOpen(true);
  };

  const toggleCatalogSelection = (id: string) => {
    setSelectedCatalogIds((current) =>
      current.includes(id) ? current.filter((selected) => selected !== id) : [...current, id],
    );
  };

  const pruneInstalledSelections = (profile: Profile) => {
    if (!selectedCatalogIds.length) return;
    const { installed, provided } = profileCatalogIndex(profile.mods);
    setSelectedCatalogIds((current) => current.filter((id) =>
      !installed.has(id.toLowerCase()) && !provided.has(id.toLowerCase())));
  };

  const reviewCatalogSelection = (target?: CatalogItem) => {
    if (operationRef.current) return;
    const items = target ? [target] : catalog.filter((item) => selectedCatalogIds.includes(item.id));
    if (items.length) setBatchReview({ items });
  };

  const addUrl = async (url: string): Promise<void> => {
    if (operationRef.current) return;
    const parsed = parseGithubUrl(url);
    if (!parsed) throw new Error("Enter a GitHub repository, release or asset URL.");
    const { repo } = parsed;
    const name = repo.split("/")[1];
    const existing = active.mods.find((mod) => (mod.repo ?? mod.packageId).toLowerCase() === repo.toLowerCase());
    if (existing && !parsed.requestedTag) throw new Error(`${name} is already in this profile. Choose its version in the mod list.`);
    setPickerTarget({ ...parsed, name, currentVersion: existing?.version, trust: trustOf(repo), returnToAdd: true });
  };

  const addLocalMod = async (): Promise<void> => {
    try {
      const preflightProfile = profiles.find((candidate) => candidate.id === active.id);
      const preflightInstance = gameForProfile(preflightProfile);
      if (!preflightProfile || !preflightInstance) {
        throw new Error("Assign an Among Us source before adding a local mod.");
      }
      if (!await requestUnmanagedPluginResolution(preflightProfile, true, preflightInstance)) return;
      await trackedExclusive(
        {
          scope: "profile",
          title: "Adding local mod",
          message: "Choose a local plugin",
        },
        async (report) => {
          const profile = profiles.find((candidate) => candidate.id === active.id);
          const instance = gameForProfile(profile);
          if (!profile || !instance) {
            throw new Error("The selected profile or Among Us source is no longer available.");
          }
          const installed = await bridge.installLocalMod(profile);
          if (!installed) return;
          patchProfile(installed);
          report({ phase: "finalizing", message: "Rebuilding the direct profile instance" });
          try {
            const warning = await bridge.syncProfile(instance.path, installed.id, report);
            notify(
              warning ? `Added local DLL. ${warning}` : "Added local DLL to the direct profile instance",
              warning ? "error" : "success",
            );
          } catch (error) {
            notify(
              `The local DLL was added to the profile, but its direct instance could not be rebuilt: ${messageFrom(error)}`,
              "error",
            );
          }
        },
      );
    } catch (error) {
      if (error !== OPERATION_BUSY) notify(messageFrom(error), "error");
      throw error;
    }
  };

  const installCatalogMods = async (request: CatalogItem | ModInstallSelection[]): Promise<void> => {
    const reviewed = Array.isArray(request);
    const label = reviewed ? `${request.length} mod${request.length === 1 ? "" : "s"}` : request.name;
    const confirmed = await requestMainModConfirmation(
      active.mods.filter((mod) => mod.enabled),
      reviewed ? request : [request],
      "Install anyway",
    );
    if (!confirmed) return;
    await trackedExclusive(
      {
        scope: "mods",
        title: `Installing ${label}`,
        message: reviewed ? "Preparing the reviewed versions and files" : "Checking the recommended release and required mods",
      },
      async (report) => {
        const profile = profilesRef.current.find((candidate) => candidate.id === active.id);
        if (activeIdRef.current !== active.id || !profile || !activeGame || profile.gameInstanceId !== activeGame.id) {
          throw new Error("The target profile or game source changed. Reopen the catalog and try again.");
        }
        let installed: Profile;
        if (reviewed) {
          installed = await bridge.installAssets(profile, request, true, report);
        } else {
          const recommendation = await bridge.installRecommended(profile, request, report);
          if (recommendation.kind === "review") {
            setBatchReview({ items: [request], reason: recommendation.reason });
            return;
          }
          installed = recommendation.profile;
        }
        patchProfile(installed);
        setBatchReview(null);
        pruneInstalledSelections(installed);
        const warnings: string[] = [];
        report({ phase: "finalizing", message: "Checking the BepInEx loader" });
        try {
          const warning = await ensureLoaderInternal(installed, report);
          if (warning) warnings.push(warning);
        } catch (error) {
          warnings.push(`Loader setup failed: ${messageFrom(error)}`);
        }
        report({ phase: "finalizing", message: "Refreshing the trusted catalog" });
        try {
          catalogRequest.current += 1;
          setCatalog(await bridge.loadCatalog());
        } catch (error) {
          warnings.push(`Catalog reload failed: ${messageFrom(error)}`);
        }
        const success = `Installed ${label} in ${installed.name}`;
        notify(warnings.length ? `${success}. ${warnings.join(" ")}` : success, warnings.length ? "error" : "success");
        refreshProfileUpdatesInBackground(installed, "Background update refresh failed");
      },
    );
  };

  const installSelectedMaps = async (maps: LevelImposterMap[]): Promise<void> => {
    try {
      const preflightProfile = profiles.find((candidate) => candidate.id === active.id);
      const preflightInstance = gameForProfile(preflightProfile);
      if (!preflightProfile || !preflightInstance) {
        throw new Error("Assign an Among Us source before installing maps.");
      }
      if (!await requestUnmanagedPluginResolution(preflightProfile, true, preflightInstance)) return;
      await trackedExclusive(
        {
          scope: "maps",
          title: `Installing ${maps.length} map${maps.length === 1 ? "" : "s"}`,
          message: "Preparing LevelImposter map downloads",
        },
        async (report) => {
          const profile = profiles.find((candidate) => candidate.id === active.id);
          const instance = gameForProfile(profile);
          if (!profile || !instance) throw new Error("Assign an Among Us source before installing maps.");
          const count = maps.length;
          const installed = await bridge.installLevelImposterMaps(
            profile,
            maps.map((map) => map.id),
            (progress) => {
              const currentMap = progress.phase === "downloading"
                ? maps.find((map) => progress.message.includes(map.id))
                : undefined;
              report(currentMap
                ? { ...progress, message: `Downloading ${currentMap.name} by ${currentMap.authorName}` }
                : progress);
            },
          );
          report({ phase: "finalizing", message: "Rebuilding the direct profile instance with the selected maps" });
          patchProfile(installed);
          let syncError: string | null = null;
          let warning: string | null = null;
          try {
            warning = await syncAuthoritativeProfile(installed, instance);
          } catch (error) {
            syncError = messageFrom(error);
          }
          refreshProfileUpdatesInBackground(installed, "Background map update refresh failed");
          setMapsOpen(false);
          pruneInstalledSelections(installed);
          const mapFolder = "BepInEx\\plugins\\LevelImposter";
          notify(
            syncError
              ? `Downloaded ${count} map${count === 1 ? "" : "s"} to the profile, but could not synchronize ${mapFolder}: ${syncError}`
              : warning
                ? `Downloaded ${count} map${count === 1 ? "" : "s"} to ${mapFolder}. ${warning}`
                : `Downloaded ${count} map${count === 1 ? "" : "s"} to ${mapFolder} for ${profile.name}`,
            syncError || warning ? "error" : "success",
          );
        },
      );
    } catch (error) {
      if (error !== OPERATION_BUSY) notify(messageFrom(error), "error");
      throw error;
    }
  };

  const removeInstalledMaps = async (mapIds: string[]): Promise<void> => {
    try {
      const preflightProfile = profiles.find((candidate) => candidate.id === active.id);
      const preflightInstance = gameForProfile(preflightProfile);
      if (!preflightProfile || !preflightInstance) {
        throw new Error("Assign an Among Us source before removing maps.");
      }
      if (!await requestUnmanagedPluginResolution(preflightProfile, true, preflightInstance)) return;
      await exclusive(async () => {
        const profile = profiles.find((candidate) => candidate.id === active.id);
        const instance = gameForProfile(profile);
        if (!profile || !instance) throw new Error("Assign an Among Us source before removing maps.");
        const removed = await bridge.removeLevelImposterMaps(profile, mapIds);
        patchProfile(removed);
        let syncError: string | null = null;
        let warning: string | null = null;
        try {
          warning = await syncAuthoritativeProfile(removed, instance);
        } catch (error) {
          syncError = messageFrom(error);
        }
        const count = mapIds.length;
        notify(
          syncError
            ? `Removed ${count} map${count === 1 ? "" : "s"} from the profile, but could not synchronize the game: ${syncError}`
            : warning
              ? `Removed ${count} map${count === 1 ? "" : "s"}. ${warning}`
              : `Removed ${count} LevelImposter map${count === 1 ? "" : "s"}`,
          syncError || warning ? "error" : "success",
        );
      });
    } catch (error) {
      if (error !== OPERATION_BUSY) notify(messageFrom(error), "error");
      throw error;
    }
  };

  const renameProfile = async (name: string) => {
    try {
      await exclusive(async () => {
        const profile = profiles.find((candidate) => candidate.id === active.id);
        if (!profile) return;
        patchProfile(await bridge.saveProfile({ ...profile, name }));
      });
    } catch (error) {
      if (error !== OPERATION_BUSY) notify(messageFrom(error), "error");
    }
  };

  const selectGameInstance = (id: string) => {
    if (operationRef.current || modToggleWorkers.current.size > 0) return;
    const profile = profilesRef.current.find((candidate) => candidate.id === activeIdRef.current);
    const instance = settingsRef.current.gameInstances.find((candidate) => candidate.id === id);
    if (!profile || !instance) {
      notify("The selected profile or Among Us source is no longer available.", "error");
      return;
    }

    const previous = gameInstanceSelectionIntents.current.get(profile.id);
    if ((previous?.desiredId ?? profile.gameInstanceId) === id) return;
    const intent: GameInstanceSelectionIntent = {
      request: ++gameInstanceSelectionRequest.current,
      profileId: profile.id,
      desiredId: id,
      persistedId: previous?.persistedId ?? profile.gameInstanceId,
    };
    gameInstanceSelectionIntents.current.set(profile.id, intent);
    patchProfile({ ...profile, gameInstanceId: id });
    if (gameInstanceSelectionWorkers.current.has(profile.id)) return;

    const profileId = profile.id;
    gameInstanceSelectionWorkers.current.add(profileId);
    beginProfileMutation();
    setPendingGameInstanceProfiles((current) => new Set(current).add(profileId));
    enqueueProfileMutation(async () => {
      try {
        while (gameInstanceSelectionIntents.current.has(profileId)) {
          const current = gameInstanceSelectionIntents.current.get(profileId)!;
          const currentProfile = profilesRef.current.find(
            (candidate) => candidate.id === current.profileId,
          );
          const currentInstance = settingsRef.current.gameInstances.find(
            (candidate) => candidate.id === current.desiredId,
          );
          if (!currentProfile || !currentInstance) {
            if (gameInstanceSelectionIntents.current.get(profileId)?.request === current.request) {
              gameInstanceSelectionIntents.current.delete(profileId);
            }
            notify("The selected profile or Among Us source is no longer available.", "error");
            continue;
          }

          let saved: Profile;
          try {
            const previousInstance = settingsRef.current.gameInstances.find((row) => row.id === current.persistedId);
            if (previousInstance && !await requestUnmanagedPluginResolution(currentProfile, true, previousInstance)) {
              throw UNMANAGED_REVIEW_CANCELLED;
            }
            if (gameInstanceSelectionIntents.current.get(profileId)?.request !== current.request) continue;
            saved = await bridge.saveProfile({
              ...currentProfile,
              gameInstanceId: current.desiredId,
              mods: currentProfile.mods.map((candidate) => {
                const pending = modToggleIntents.current.get(
                  `${current.profileId}\0${candidate.packageId}`,
                );
                return pending && pending.desired !== pending.persisted
                  ? { ...candidate, enabled: pending.persisted }
                  : candidate;
              }),
            });
          } catch (error) {
            const latest = gameInstanceSelectionIntents.current.get(profileId);
            if (latest?.request === current.request) {
              gameInstanceSelectionIntents.current.delete(profileId);
              const rollbackProfile = profilesRef.current.find(
                (candidate) => candidate.id === current.profileId,
              );
              if (rollbackProfile) {
                patchProfile({ ...rollbackProfile, gameInstanceId: current.persistedId });
              }
              if (error !== UNMANAGED_REVIEW_CANCELLED) {
                notify(`Could not change source: ${messageFrom(error)}`, "error");
              }
            }
            continue;
          }

          const latest = gameInstanceSelectionIntents.current.get(profileId);
          if (latest) {
            gameInstanceSelectionIntents.current.set(profileId, {
              ...latest,
              persistedId: current.desiredId,
            });
          }
          patchProfile(saved);
          if (latest?.request !== current.request) continue;
          let workspaceError: string | null = null;
          let warning: string | null = null;
          try {
            warning = await bridge.syncProfile(currentInstance.path, saved.id);
          } catch (error) {
            workspaceError = messageFrom(error);
          }

          const completed = gameInstanceSelectionIntents.current.get(profileId);
          if (completed?.request !== current.request) continue;
          gameInstanceSelectionIntents.current.delete(profileId);
          refreshProfileUpdatesInBackground(saved, "Source-specific update check failed");
          if (workspaceError) {
            notify(
              `Source changed, but its direct instance could not be rebuilt: ${workspaceError}`,
              "error",
            );
          } else {
            notify(
              warning
                ? `Source changed. ${warning}`
                : "Source changed and the direct profile instance is ready.",
              warning ? "error" : "success",
            );
          }
        }
      } finally {
        gameInstanceSelectionWorkers.current.delete(profileId);
        setPendingGameInstanceProfiles((current) => {
          const next = new Set(current);
          next.delete(profileId);
          return next;
        });
        endProfileMutation();
      }
    });
  };

  const deleteActiveProfile = async (): Promise<void> => {
    try {
      await exclusive(async () => {
        const profile = profiles.find((candidate) => candidate.id === active.id);
        if (!profile) throw new Error("Profile no longer exists.");
        const left = profiles.filter((candidate) => candidate.id !== profile.id);
        let replacement: Profile | undefined;
        if (left.length === 0) {
          replacement = await bridge.saveProfile({
            id: profile.id === "my-mods-a" ? "my-mods-b" : "my-mods-a",
            name: "My mods",
            crewColor: CREW.violet,
            gameInstanceId: activeGame?.id,
            mods: [],
          });
        }
        await bridge.deleteProfile(profile.id);
        const nextProfiles = replacement ? [replacement] : left;
        setProfiles(nextProfiles);
        const next = nextProfiles[0];
        persistedActiveProfile.current = next.id;
        activeIdRef.current = next.id;
        setActiveId(next.id);
        setSettings((current) => ({ ...current, activeProfile: next.id }));
        try {
          await bridge.selectActiveProfile(next.id);
          notify(`Deleted ${profile.name}`);
        } catch (error) {
          notify(`Deleted ${profile.name}. Could not save the next selection: ${messageFrom(error)}`, "error");
        }
      });
    } catch (error) {
      if (error !== OPERATION_BUSY) notify(messageFrom(error), "error");
      throw error;
    }
  };

  const openPicker = (modId: string) => {
    if (operationRef.current) return;
    const mod = active.mods.find((candidate) => candidate.packageId === modId);
    if (mod) {
      const repo = mod.repo ?? mod.packageId;
      setPickerTarget({
        repo,
        name: mod.name,
        trust: trustOf(repo),
        currentVersion: mod.version,
        recommendedVersion: mod.update,
      });
    }
  };


  const pickRelease = async (repo: string, tag: string, assetName: string) => {
    const target = pickerTarget;
    if (!target || target.repo !== repo) return;
    const replacing = active.mods.some(
      (mod) => mod.repo === target.repo || mod.packageId === target.repo,
    );
    if (
      !replacing &&
      !await requestMainModConfirmation(active.mods.filter((mod) => mod.enabled), [{ repo: target.repo }], "Install anyway")
    ) return;
    try {
      await trackedExclusive(
        {
          scope: "release",
          title: replacing ? `Changing ${target.name} to ${tag}` : `Installing ${target.name}`,
          message: `Preparing ${assetName}`,
        },
        async (report) => {
          const profile = profiles.find((candidate) => candidate.id === active.id);
          const instance = gameForProfile(profile);
          if (!profile || !instance) throw new Error("Assign an Among Us source before installing a mod.");
          const installed = await bridge.installAsset(
            profile,
            target.repo,
            tag,
            assetName,
            instance.arch,
            true,
            report,
          );
          const warnings: string[] = [];
          patchProfile(installed);
          report({ phase: "finalizing", message: "Checking the BepInEx loader" });
          const loaderWarning = await ensureLoaderInternal(installed);
          if (loaderWarning) warnings.push(loaderWarning);
          report({ phase: "finalizing", message: "Refreshing the trusted catalog" });
          try {
            catalogRequest.current += 1;
            setCatalog(await bridge.loadCatalog());
          } catch (error) {
            warnings.push(`Catalog reload failed: ${messageFrom(error)}`);
          }
          setPickerTarget(null);
          if (target.returnToAdd) setAddOpen(false);
          notify(
            warnings.length > 0 ? `Installed ${assetName}. ${warnings.join(" ")}` : `Installed ${assetName}`,
            warnings.length > 0 ? "error" : "success",
          );
          refreshProfileUpdatesInBackground(installed, "Background update refresh failed");
        },
      );
    } catch (error) {
      if (error !== OPERATION_BUSY) notify(messageFrom(error), "error");
      throw error;
    }
  };

  const removeCatalogItem = async (id: string) => {
    try {
      catalogRequest.current += 1;
      await exclusive(async () => setCatalog(await bridge.removeCatalogMod(catalog, id)));
    } catch (error) {
      if (error !== OPERATION_BUSY) notify(messageFrom(error), "error");
      throw error;
    }
  };

  const moveCatalogItem = async (id: string, direction: "up" | "down") => {
    const ids = catalog.map((item) => item.id);
    const index = ids.indexOf(id);
    const destination = direction === "up" ? index - 1 : index + 1;
    if (index < 0 || destination < 0 || destination >= ids.length) return;
    [ids[index], ids[destination]] = [ids[destination], ids[index]];
    try {
      catalogRequest.current += 1;
      await exclusive(async () => setCatalog(await bridge.reorderCatalog(catalog, ids)));
    } catch (error) {
      if (error !== OPERATION_BUSY) notify(messageFrom(error), "error");
      throw error;
    }
  };


  const launchInternal = async (
    profile: Profile,
    vanilla: boolean,
    onProgress: (progress: OperationProgress) => void,
  ) => {
    const instance = gameForProfile(profile);
    if (!instance) throw new Error("No Among Us source is assigned to this profile.");
    const profileId = profile.id;
    sessionGeneration.current += 1;
    setSession({ profileId, state: "starting" });
    try {
      if (vanilla) {
        await bridge.launchVanilla(instance.path, profileId, onProgress);
      } else {
        const warning = await bridge.launchProfile(instance.path, profileId, onProgress);
        if (warning) return warning;
      }
      const state = await bridge.gameRunning(profileId);
      if (state !== "running") throw new Error(`${profile.name} did not stay open. Check the game log and store sign-in before retrying.`);
      setSession({ profileId, state });
      notify(`${vanilla ? "Vanilla Among Us" : profile.name} is running on ${instance.name}.`);
      return null;
    } finally {
      setPollRequest((value) => value + 1);
    }
  };

  const launchVanilla = async (profile: Profile) => {
    if (!await exclusive(() => requestUnmanagedPluginResolution(profile, true))) return;
    await trackedExclusive({
      scope: "launch",
      title: "Launching vanilla Among Us",
      message: `Preparing ${profile.name} without mods. Your profile is kept.`,
    }, (report) => launchInternal(profile, true, report));
    setLaunchWarn(null);
  };

  const doLaunchProfile = async (profile: Profile, vanilla = false) => {
    try {
      if (vanilla) {
        await launchVanilla(profile);
        return;
      }
      if (!await exclusive(() => requestUnmanagedPluginResolution(profile, true))) return;
      const warning = await trackedExclusive({
        scope: "launch",
        title: `Launching ${profile.name}`,
        message: "Checking the managed copy and BepInEx loader",
      }, (report) => launchInternal(profile, false, report));
      if (warning) setLaunchWarn(profile);
    } catch (error) {
      if (error !== OPERATION_BUSY) notify(`Could not launch ${profile.name}: ${messageFrom(error)}`, "error");
    }
  };

  const doStopProfile = async (profile: Profile) => {
    try {
      await exclusive(async () => {
        sessionGeneration.current += 1;
        setSession({ profileId: profile.id, state: "stopping" });
        const stopped = await bridge.stopGame(profile.id);
        const state = await bridge.gameRunning(profile.id);
        if (state !== "stopped") throw new Error(`${profile.name} is still open. Close its game window and retry.`);
        setSession({ profileId: profile.id, state });
        notify(stopped ? `Stopped ${profile.name}` : `${profile.name} is no longer running`);
      });
    } catch (error) {
      if (error !== OPERATION_BUSY) notify(`Could not stop ${profile.name}: ${messageFrom(error)}`, "error");
    } finally {
      setPollRequest((value) => value + 1);
    }
  };

  const launchWarnInstall = async () => {
    const profile = launchWarn;
    if (!profile) return;
    if (!await exclusive(() => requestUnmanagedPluginResolution(profile, true))) return;
    await trackedExclusive({
      scope: "launch",
      title: `Preparing ${profile.name}`,
      message: "Installing the BepInEx loader",
    }, async (report) => {
      const warning = await ensureLoaderInternal(profile, report);
      if (warning) throw new Error(warning);
      const launchWarning = await launchInternal(profile, false, report);
      if (launchWarning) throw new Error(launchWarning);
      setLaunchWarn(null);
    });
  };

  const launchWarnAnyway = async () => {
    if (launchWarn) await launchVanilla(launchWarn);
  };

  const openLobby = () => {
    setLobbyCode(undefined);
    setLobbyOpen(true);
  };

  const applyLobby = async (
    doLaunch: boolean,
    code: string,
    mods: readonly MainModCandidate[],
    approvedNativeCode: boolean,
  ) => {
    const confirmed = await requestMainModConfirmation(
      [],
      mods,
      doLaunch ? "Apply & launch anyway" : "Apply anyway",
    );
    if (!confirmed) return;
    try {
      if (!activeGame) throw new Error("Choose an Among Us source before applying a lobby.");
      await trackedExclusive(
        {
          scope: "lobby",
          title: doLaunch ? "Setting up and launching lobby" : "Setting up shared lobby",
          message: "Reading the shared profile, exact versions, assets, and maps",
        },
        async (report) => {
          const instance = activeGame;
          if (!instance) throw new Error("Choose an Among Us source before applying a lobby.");
          const built = await bridge.applyLobbyCode(code, instance.arch, instance.id, approvedNativeCode, report);
          report({ phase: "finalizing", message: "Selecting the new lobby profile" });
          await selectSavedProfile(built);
          setLobbyOpen(false);
          report({ phase: "finalizing", message: "Checking the BepInEx loader" });
          try {
            const loaderWarning = await ensureLoaderInternal(built, report);
            if (loaderWarning) throw new Error(loaderWarning);
            if (doLaunch) {
              report({ phase: "finalizing", message: `Starting ${built.name}` });
              const launchWarning = await launchInternal(built, false, report);
              if (launchWarning) throw new Error(launchWarning);
            } else {
              notify(`Lobby saved as ${built.name}. Launch when you’re ready.`);
            }
          } catch (error) {
            throw new Error(`${built.name} was saved. ${messageFrom(error)} Use Prepare mods to retry.`);
          }
          refreshProfileUpdatesInBackground(built, "Background lobby update refresh failed");
        },
      );
    } catch (error) {
      if (error !== OPERATION_BUSY && error !== UNMANAGED_REVIEW_CANCELLED) notify(messageFrom(error), "error");
    }
  };

  const applyReviewedUpdates = async (packageIds: string[]) => {
    try {
      await trackedExclusive(
        {
          scope: "mods",
          title: "Applying reviewed profile updates",
          message: "Resolving the selected releases and dependencies",
        },
        async (report) => {
          const instance = activeGame;
          if (!instance) throw new Error("Choose an Among Us source before updating mods.");
          const updated = await bridge.applyModUpdates(active, packageIds, instance.arch, report);
          patchProfile(updated);
          setUpdateReviewOpen(false);
          const loaderWarning = await ensureLoaderInternal(updated);
          notify(
            loaderWarning
              ? `Applied ${packageIds.length} reviewed update${packageIds.length === 1 ? "" : "s"}. ${loaderWarning}`
              : `Applied ${packageIds.length} reviewed update${packageIds.length === 1 ? "" : "s"}.`,
            loaderWarning ? "error" : "success",
          );
        },
      );
    } catch (error) {
      if (error !== OPERATION_BUSY) notify(messageFrom(error), "error");
      throw error;
    }
  };

  const saveSettings = async (draft: Settings, tokenAction: GithubTokenAction): Promise<void> => {
    try {
      await exclusive(async () => {
        const normalized = await bridge.saveSettings(
          { ...draft, activeProfile: settingsRef.current.activeProfile },
          tokenAction,
        );
        settingsRef.current = normalized;
        setSettings(normalized);
        setGames(normalized.gameInstances);
        setSettingsOpen(false);
        notify("Settings saved");
      });
    } catch (error) {
      if (error !== OPERATION_BUSY) notify(messageFrom(error), "error");
      throw error;
    }
  };

  const moveStorage = async (storagePath?: string, pendingGamePath?: string): Promise<void> => {
    const normalized = await trackedExclusive(
      {
        scope: "storage",
        title: "Moving Perfect Sync storage",
        message: "Validating the selected storage folder",
      },
      (report) => bridge.moveStorage(storagePath, report, pendingGamePath),
    );
    settingsRef.current = normalized;
    setSettings(normalized);
    notify(
      normalized.storageWarning
        ? messageFrom(normalized.storageWarning)
        : "Direct-instance storage location updated",
      normalized.storageWarning ? "error" : "success",
    );
  };
  const saveErrorLog = async (): Promise<void> => {
    const destination = await exclusive(() => bridge.exportErrorLog(active.id));
    if (destination) notify("BepInEx error log saved", "success");
  };
  const openSupportLogs = async (): Promise<void> => {
    const directory = await exclusive(() => bridge.openSupportLogs(active.id));
    if (directory) notify("Opened diagnostic logs folder", "success");
  };



  const completeSetup = async (
    gamePath?: string,
    selectedArch?: string,
    store?: string,
    runtime?: Runtime,
    selection?: SetupSelection,
  ): Promise<boolean> => {
    if (
      selection?.kind === "tou" &&
      !await requestMainModConfirmation(
        active.mods.filter((mod) => mod.enabled),
        [{ repo: "AU-Avengers/TOU-Mira" }],
        "Install anyway",
      )
    ) return false;
    try {
      await trackedExclusive(
        {
          scope: "setup",
          title: selection?.kind === "tou" ? "Installing Town of Us" : "Finishing setup",
          message: "Saving the selected Among Us source",
        },
        async (report) => {
          const currentSettings = settingsRef.current;
          const instances = [...currentSettings.gameInstances];
          const currentProfile =
            profilesRef.current.find((profile) => profile.id === activeIdRef.current) ?? active;
          let gameInstanceId = currentProfile.gameInstanceId;
          let selectedInstance: GameInstance | undefined;
          if (gamePath) {
            const inspected = await bridge.inspectGame(gamePath);
            if (inspected.sourceClean === false || inspected.arch !== selectedArch ||
              ((inspected.runtime ?? "native") !== (runtime ?? "native") && !(runtime && inspected.runtimeOptions?.includes(runtime))) ||
              (inspected.store !== "manual" && inspected.store !== store)) {
              throw new Error("The game or runtime changed during setup. Select the original folder again and review the target.");
            }
            const normalizedPath = gamePathKey(inspected.path);
            let instance = instances.find((candidate) => gamePathKey(candidate.path) === normalizedPath);
            const instanceStore = (store as Store | undefined) ?? inspected.store;
            if (instance) {
              instance = {
                ...instance,
                ...inspected,
                id: instance.id,
                name: instance.name,
                store: instanceStore,
                arch: inspected.arch,
                runtime: runtime ?? inspected.runtime ?? "native",
                sourceFingerprint: undefined,
              };
              instances[instances.findIndex((candidate) => candidate.id === instance!.id)] = instance;
            } else {
              const storeCount = instances.filter((candidate) => candidate.store === instanceStore).length;
              const name = INSTANCE_NAMES[instanceStore];
              instance = {
                ...inspected,
                id: `game-${Date.now().toString(36)}`,
                name: storeCount === 0 ? name : `${name} ${storeCount + 1}`,
                store: instanceStore,
                arch: inspected.arch,
                runtime: runtime ?? inspected.runtime ?? "native",
                sourceFingerprint: undefined,
              };
              instances.push(instance);
            }
            selectedInstance = instance;
            gameInstanceId = instance.id;
          }
          if (selection && !selectedInstance) {
            throw new Error("Choose an original Among Us source before preparing the direct profile instance.");
          }

          report({ phase: "preparing", message: "Saving the original source record and active profile" });
          const provisional = await bridge.saveSettings({
            ...currentSettings,
            gameInstances: instances,
          });
          settingsRef.current = provisional;
          setSettings(provisional);
          let savedProfile = await bridge.saveProfile({ ...currentProfile, gameInstanceId });
          patchProfile(savedProfile);
          if (selection?.kind === "tou" && selectedInstance) {
            report({ phase: "resolving", message: `Resolving Town of Us ${selection.tag}` });
            savedProfile = await bridge.installAsset(
              savedProfile,
              "AU-Avengers/TOU-Mira",
              selection.tag,
              selection.assetName,
              selectedInstance.arch,
              true,
              report,
            );
            patchProfile(savedProfile);
            report({ phase: "preparing", message: "Preparing Town of Us in the managed copy" });
            const warning = await syncAuthoritativeProfile(savedProfile, selectedInstance, report);
            if (warning) throw new Error(warning);
          }
          if (selection?.kind === "bepinex" && selectedInstance) {
            report({ phase: "preparing", message: "Preparing the profile for BepInEx" });
            const warning = await bridge.ensureLoader(
              selectedInstance.path,
              savedProfile.id,
              selectedInstance.arch,
              report,
            );
            if (warning) throw new Error(warning);
          }
          report({ phase: "finalizing", message: "Marking first-time setup complete" });
          const normalized = await bridge.saveSettings({
            ...provisional,
            setupComplete: true,
            freshSourceSetupComplete: true,
          });
          settingsRef.current = normalized;
          setSettings(normalized);
          setGames(normalized.gameInstances);
          setSetupOpen(false);
          setFreshSourceMigration(false);
          patchProfile(savedProfile);
        },
      );
      return true;
    } catch (error) {
      if (error === UNMANAGED_REVIEW_CANCELLED) return false;
      if (error !== OPERATION_BUSY) notify(messageFrom(error), "error");
      throw error;
    }
  };

  const dismissSetup = async () => {
    if (freshSourceMigration) {
      setFreshSourceMigration(false);
      return;
    }
    if (setupOpen) {
      setSetupOpen(false);
      return;
    }
    try {
      await exclusive(async () => {
        const normalized = await bridge.saveSettings({ ...settings, setupComplete: true, freshSourceSetupComplete: true });
        setSettings(normalized);
      });
    } catch (error) {
      if (error !== OPERATION_BUSY) notify(messageFrom(error), "error");
      throw error;
    }
  };

  const setupMods = async (profile: Profile) => {
    try {
      if (!await exclusive(() => requestUnmanagedPluginResolution(profile, true))) return;
      const warning = await trackedExclusive({
        scope: "profile",
        title: `Preparing ${profile.name}`,
        message: "Verifying the managed game, loader and selected mods",
      }, (report) => bridge.syncProfile(activeGame!.path, profile.id, report));
      notify(warning ?? `Prepared ${profile.name} in its managed copy.`, warning ? "error" : "success");
    } catch (error) {
      if (error !== OPERATION_BUSY && error !== UNMANAGED_REVIEW_CANCELLED) notify(messageFrom(error), "error");
    }
  };

  const openUpdate = async () => {
    if (busy) return;
    try {
      if (update) {
        await installApplicationUpdate(update);
      } else {
        const available = await exclusive(() => bridge.checkUpdate());
        setUpdate(available);
        if (!available) notify("Perfect Sync is up to date.");
      }
      setUpdateFailure(null);
    } catch (error) {
      if (error === OPERATION_BUSY) return;
      setUpdate(null);
      setUpdateFailure(messageFrom(error));
    }
  };


  return (
    <div className="flex h-[100dvh] flex-col max-[720px]:h-auto max-[720px]:min-h-[100dvh]">
      <div className="flex min-h-0 flex-1 flex-col max-[720px]:overflow-visible">
      <TopBar busy={busy} onJoinLobby={openLobby} />
      {(update || updateFailure) && !updateDismissed && (
        <div className="mx-[var(--gutter)] flex flex-wrap items-center gap-3 border-b border-line py-3 text-[15px] text-ink-dim">
          <span role="status" className="scroll-region max-h-14 flex-1 overflow-auto [overflow-wrap:anywhere]">
            {updateFailure ? `Update unavailable: ${updateFailure}` : `Perfect Sync ${update?.version} is available. Close active games before restarting.`}
          </span>
          <button
            type="button"
            onClick={() => void openUpdate()}
            disabled={busy || (!!update && !!activeGame && gameStatus !== "stopped")}
            className="ring-focus control px-3 py-2 font-semibold disabled:opacity-45"
          >
            {update ? `Install ${update.version} & restart` : "Check again"}
          </button>
          <button
            type="button"
            onClick={() => setUpdateDismissed(true)}
            aria-label="Dismiss update"
            className="ring-focus rounded-lg px-2 py-2 text-ink-muted hover:text-ink"
          >
            Dismiss
          </button>
        </div>
      )}

      <div className="workspace flex min-h-0 min-w-0 flex-1 overflow-hidden max-[720px]:flex-col max-[720px]:overflow-visible">
          <Sidebar
            profiles={profiles}
            activeId={active.id}
            busy={busy}
            selectionBlocked={operationBusy}
            onSelect={selectProfile}
            onNewProfile={() => void newProfile()}
            onOpenSettings={() => setSettingsOpen(true)}
          />
          <MainPanel
            profile={active}
            game={gameStatus}
            sessionError={session.profileId === active.id ? session.error : undefined}
            onCheckSession={() => setPollRequest((value) => value + 1)}
            gameInstances={gameInstances}
            busy={busy}
            quickActionsBlocked={operationBusy || (gameStatus !== "stopped" && !!activeGame && !pendingGameInstanceProfiles.has(active.id))}
            gameInstancePending={pendingGameInstanceProfiles.has(active.id)}
            pendingModIds={activePendingModIds}
            refreshWarning={refreshWarning}
            onCheckUpdates={() => void refreshModUpdates()}
            unmanagedPlugins={unmanagedPlugins}
            unmanagedLoading={unmanagedLoading}
            unmanagedError={unmanagedScanError}
            trustOf={trustOf}
            onToggle={toggleMod}
            onRemove={removeMod}
            onPickRelease={openPicker}
            onShare={() => {
              if (!busy) setShareOpen(true);
            }}
            onRename={(name) => void renameProfile(name)}
            onDelete={deleteActiveProfile}
            onLaunch={() => void doLaunchProfile(active)}
            onVanilla={() => void doLaunchProfile(active, true)}
            onStop={() => void doStopProfile(active)}
            onAddMod={openAddPanel}
            onReviewUpdates={() => {
              if (!busy) setUpdateReviewOpen(true);
            }}
            onBrowseMaps={() => {
              if (!busy) setMapsOpen(true);
            }}
            onSetup={() => void setupMods(active)}
            onSelectGameInstance={selectGameInstance}
            onManageGameInstances={() => {
              if (!busy) setSetupOpen(true);
            }}
            onReviewUnmanaged={() => void reviewUnmanagedPlugins()}
          />
      </div>
      </div>

      <AddModPanel
        open={addOpen}
        profileId={active.id}
        busy={busy}
        catalogError={catalogError}
        profileName={active.name}
        catalog={catalog}
        installedMods={active.mods}
        onInstall={installCatalogMods}
        selectedIds={selectedCatalogIds}
        onClose={() => {
          if (!operationRef.current) {
            setAddOpen(false);
            setSelectedCatalogIds([]);
          }
        }}
        onToggleCatalog={toggleCatalogSelection}
        onReview={reviewCatalogSelection}
        onBrowseMaps={() => {
          if (!busy) setMapsOpen(true);
        }}
        onAddUrl={addUrl}
        onAddLocal={addLocalMod}
        onRemoveCatalog={removeCatalogItem}
        onMoveCatalog={moveCatalogItem}
      />
      <MapBrowserPanel
        open={mapsOpen}
        profileId={active.id}
        profileName={active.name}
        levelImposterInstalled={active.mods.some((mod) => mod.packageId.toLowerCase() === "digiworm0/levelimposter")}
        busy={operationBusy}
        onClose={() => {
          if (!operationRef.current) setMapsOpen(false);
        }}
        onInstall={installSelectedMaps}
        onRemove={removeInstalledMaps}
      />
      <BatchInstallReview
        key={`${active.id}:${active.gameInstanceId}`}
        open={!!batchReview}
        profileId={active.id}
        profileName={active.name}
        items={batchReview?.items ?? []}
        reviewReason={batchReview?.reason}
        catalog={catalog}
        installedMods={active.mods}
        busy={busy}
        onClose={() => setBatchReview(null)}
        onInstall={installCatalogMods}
      />
      <LobbyCodeModal
        key={`lobby:${active.id}:${active.gameInstanceId}`}
        open={lobbyOpen}
        profile={active}
        personalLocalMods={settings.personalLocalMods}
        target={gameDescription}
        initialCode={lobbyCode}
        installed={installedSnapshot}
        trustOf={trustOf}
        personalMods={settings.personalMods}
        busyReason={busy ? "Wait for the current operation to finish." : undefined}
        onClose={() => {
          if (!operationRef.current) setLobbyOpen(false);
        }}
        onApply={applyLobby}
      />
      <SettingsModal
        open={settingsOpen}
        settings={settings}
        profileId={active.id}
        profileGameInstanceId={active.gameInstanceId}
        profileName={active.name}
        profileUsesTou={profileUsesTou}
        onClose={() => {
          if (!operationRef.current) setSettingsOpen(false);
        }}
        onSave={saveSettings}
        onMoveStorage={moveStorage}
        onSaveErrorLog={saveErrorLog}
        onOpenSupportLogs={openSupportLogs}
        onRunSetup={() => {
          setSettingsOpen(false);
          setSetupOpen(true);
        }}
        trustOf={trustOf}
      />
      <BatchUpdateReview
        open={updateReviewOpen}
        profile={active}
        catalog={catalog}
        busy={operationBusy}
        onClose={() => { if (!operationRef.current) setUpdateReviewOpen(false); }}
        onApply={applyReviewedUpdates}
        onPickRelease={(mod) => { setUpdateReviewOpen(false); openPicker(mod.packageId); }}
      />
      <ReleasePicker
        open={pickerTarget !== null}
        repo={pickerTarget?.repo ?? ""}
        modName={pickerTarget?.name ?? ""}
        trust={pickerTarget?.trust ?? "flagged"}
        busy={operationBusy}
        profileId={active.id}
        profileName={active.name}
        catalog={catalog}
        instance={activeGame}
        requestedTag={pickerTarget?.requestedTag}
        requestedAsset={pickerTarget?.requestedAsset}
        currentVersion={pickerTarget?.currentVersion}
        recommendedVersion={pickerTarget?.recommendedVersion}
        onClose={() => {
          if (!operationRef.current) setPickerTarget(null);
        }}
        onPick={pickRelease}
      />
      <ShareModal
        open={shareOpen}
        profile={active}
        onClose={() => {
          if (!operationRef.current) setShareOpen(false);
        }}
      />
      <SetupModal
        open={firstRun || setupOpen || freshSourceMigration}
        migrationRequired={freshSourceMigration}
        reconfigure={setupOpen}
        profileName={active.name}
        profileUsesTou={profileUsesTou}
        storageWarning={settings.storageWarning}
        detected={games}
        savedGames={settings.gameInstances}
        activeStoragePath={settings.activeStoragePath}
        defaultStoragePath={settings.defaultStoragePath}
        onMoveStorage={moveStorage}
        onFinish={completeSetup}
        onDismiss={dismissSetup}
      />
      <LaunchWarning
        open={launchWarn !== null}
        profileName={launchWarn?.name}
        instanceName={gameDescription}
        onInstall={launchWarnInstall}
        onLaunchAnyway={launchWarnAnyway}
        onCancel={() => {
          if (!operationRef.current) setLaunchWarn(null);
        }}
      />
      <UnmanagedPluginsModal
        open={unmanagedPrompt !== null}
        profileName={unmanagedPrompt?.profileName ?? active.name}
        instanceName={unmanagedPrompt?.instanceName ?? activeGame?.name ?? "Selected instance"}
        plugins={unmanagedPrompt?.plugins ?? []}
        continuation={unmanagedPrompt?.continuation ?? false}
        onCancel={() => closeUnmanagedPluginPrompt(false)}
        onQuarantine={(paths) => resolveUnmanagedPlugins("quarantine", paths)}
        onDelete={(paths) => resolveUnmanagedPlugins("delete", paths)}
        onImport={(paths) => resolveUnmanagedPlugins("import", paths)}
      />
      {mainModWarning && (
        <MainModWarning
          key={mainModWarning.mods.map((mod) => mod.id).join("|")}
          profileName={lobbyOpen ? "Shared lobby" : active.name}
          mods={mainModWarning.mods}
          actionLabel={mainModWarning.actionLabel}
          onCancel={() => resolveMainModWarning(false)}
          onConfirm={() => resolveMainModWarning(true)}
        />
      )}
      <OperationProgressModal activity={unmanagedPrompt ? null : operationActivity} />
      <Toast toast={toast} onDismiss={() => setToast(null)} />
    </div>
  );
}
