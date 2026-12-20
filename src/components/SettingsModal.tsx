import { useEffect, useRef, useState } from "react";
import { motion, useReducedMotion } from "motion/react";
import {
  ArrowsClockwise, CaretDown, CheckCircle, FileArrowDown, FileCode, FolderOpen,
  GameController, GearSix, GithubLogo, HardDrives, Plus, TrashSimple, WarningCircle, X,
} from "@phosphor-icons/react";
import { inspectGame, loaderStatus, pickFolder, pickLocalDll, reinstallLoader, type LoaderStatus } from "../lib/bridge";
import { displayPath } from "../lib/displayPath";
import { gamePathKey } from "../lib/gamePath";
import { parseGithubUrl } from "../lib/github";
import type { GameInstance, GithubTokenAction, PersonalLocalMod, PersonalMod, Settings, Store, Trust } from "../lib/types";
import { useModalFocus } from "../lib/useModalFocus";
import { ReleasePicker } from "./ReleasePicker";
import { StorageMoveDialog } from "./SetupModal";
import { Toggle } from "./Toggle";
import { TrustBadge } from "./TrustBadge";

interface SettingsModalProps {
  open: boolean;
  settings: Settings;
  profileId: string;
  profileName?: string;
  profileGameInstanceId?: string;
  profileUsesTou: boolean;
  onClose: () => void;
  onSave: (settings: Settings, tokenAction: GithubTokenAction) => Promise<void>;
  onRunSetup: () => void;
  onMoveStorage: (storagePath?: string) => Promise<void>;
  onSaveErrorLog: () => Promise<void>;
  onOpenSupportLogs: () => Promise<void>;
  trustOf: (repo: string) => Trust;
}

const SECTIONS = [
  ["Game sources", GameController],
  ["Lobby defaults", FileCode],
  ["GitHub token", GithubLogo],
  ["Storage", HardDrives],
  ["BepInEx", GearSix],
  ["Support", FolderOpen],
] as const;
type Section = typeof SECTIONS[number][0];
type Confirmation = "save" | "discard" | "loader" | "experimental" | "export";
interface ReleaseTarget {
  repo: string;
  name: string;
  index?: number;
  requestedTag?: string;
  requestedAsset?: string;
}
const STORE_NAMES: Record<Store, string> = {
  steam: "Steam", epic: "Epic Games", itch: "itch.io", msstore: "Microsoft Store", manual: "Among Us",
};
const MAX_INSTANCE_NAME = 64;
const PRIMARY = "ring-focus accent-grad inline-flex shrink-0 items-center justify-center gap-2 rounded-lg px-4 py-2.5 text-[14px] font-semibold text-[#0d0820] disabled:opacity-50";
const BUTTON = "ring-focus glass inline-flex shrink-0 items-center justify-center gap-2 rounded-lg px-3 py-2 text-[13px] font-medium text-ink hover:bg-white/10 disabled:opacity-50";
const REMOVE = "ring-focus grid size-9 shrink-0 place-items-center rounded-lg text-ink-muted hover:bg-white/10 hover:text-[#ffb4b4] disabled:opacity-40";
const INPUT = "ring-focus glass min-w-0 rounded-lg px-3 py-2 text-[14px] text-ink placeholder:text-ink-faint disabled:opacity-50";
const PATH = "block select-text font-mono text-[12px] leading-5 text-ink-muted [overflow-wrap:anywhere]";
const LABEL = "block text-[13px] font-semibold text-ink";
const ERROR = "text-[13px] text-[#ffb4b4] [overflow-wrap:anywhere]";
const WARNING = "border-l-2 border-[#ffce80] pl-3 text-[13px] text-[#ffdc9c] [overflow-wrap:anywhere]";
const SECTION = "mt-4 border-t border-white/10 pt-4";

function instanceNameError(instance: GameInstance, instances: GameInstance[]) {
  const name = instance.name.trim();
  if (!name) return "Enter a name for this instance.";
  if (name.length > MAX_INSTANCE_NAME) return `Use at most ${MAX_INSTANCE_NAME} characters.`;
  return instances.some((other) => other.id !== instance.id && other.name.trim().toLowerCase() === name.toLowerCase())
    ? `“${name}” is already used. Give each instance a distinct name.` : "";
}

function actionableError(reason: unknown) {
  const message = reason instanceof Error ? reason.message : String(reason);
  if (/unique folder/i.test(message)) return `${message} Remove the duplicate source or choose another original folder.`;
  if (/unique id/i.test(message)) return `${message} Remove the duplicate instance and add it again.`;
  if (/(source|original).*(unavailable|not found|does not exist|cannot be reached)|cannot access.*(source|original)/i.test(message)) {
    return `${message} Reconnect the drive or change the folder in Game sources. A prepared copy may still work offline.`;
  }
  if (/source.*(changed|differ|mismatch)/i.test(message)) return `${message} Check the original in Game sources and save its new record.`;
  if (/overlap|cannot contain one another|unsafe storage/i.test(message)) return `${message} Choose storage outside the original game.`;
  if (/mod-loader artifacts|among us executable|invalid.*(source|among us)/i.test(message)) {
    return `${message} Verify or repair Among Us in the store, then check the original again.`;
  }
  return message;
}

function LoaderDetails({ instance, profileId }: { instance: GameInstance; profileId: string }) {
  const [status, setStatus] = useState<LoaderStatus | null>(null);
  const [error, setError] = useState("");
  const [attempt, setAttempt] = useState(0);
  useEffect(() => {
    let active = true;
    setStatus(null);
    setError("");
    loaderStatus(instance.path, profileId).then((value) => {
      if (active) setStatus(value);
    }).catch((reason: unknown) => {
      if (active) setError(actionableError(reason));
    });
    return () => { active = false; };
  }, [instance.path, profileId, attempt]);

  if (error) return (
    <div className="mt-4">
      <p role="alert" className={ERROR}>Could not check the loader. {error}</p>
      <button type="button" className={`${BUTTON} mt-2`} onClick={() => setAttempt((n) => n + 1)}>Retry status check</button>
    </div>
  );
  if (!status) return <p role="status" className="mt-4 text-ink-muted">Checking the isolated copy…</p>;
  const checks: Array<[string, boolean, string?]> = [
    ["Profile instance", status.workspaceReady],
    ["Doorstop (winhttp.dll)", status.winhttp],
    ["BepInEx core", status.preloader],
    [`Loader${status.installedVersion ? ` ${status.installedVersion}` : ""}`, status.current],
    [".NET runtime", status.dotnet],
    ["UnityDoorstop fix (optional)", status.doorstopFix, "Off"],
  ];
  if (instance.store === "steam") checks.push(["Steam launch fix", status.steamAppid, "Absent"]);
  if (status.runtime !== "native") checks.push([`${status.runtime} winhttp override`, status.runtimeReady]);
  return (
    <div className="mt-3">
      {!status.gameFound && <p className={WARNING}>The original game is unavailable. Reconnect its drive before repairing.</p>}
      {!status.workspaceReady && <p className={WARNING}>This profile’s copy is not prepared for its current mods.</p>}
      <dl className="mt-2 grid gap-x-6 text-[13px] min-[820px]:grid-cols-2">
        {checks.map(([name, ok, inactive]) => (
          <div className="flex items-center justify-between gap-2 border-b border-white/10 py-1.5" key={name}>
            <dt>{name}</dt>
            <dd className={ok ? "text-crew-mint" : inactive ? "text-ink-muted" : "text-[#ffdc9c]"}>{ok ? "Found" : inactive ?? "Missing"}</dd>
          </div>
        ))}
      </dl>
      <p className="mt-3 text-[13px] text-ink-muted">Plugins: {status.profilePlugins} in profile · {status.gamePlugins} in isolated copy</p>
      {status.workspacePath && <span className={PATH}>{displayPath(status.workspacePath)}</span>}
    </div>
  );
}

export function SettingsModal(props: SettingsModalProps) {
  return props.open ? <SettingsSession key={props.profileId} {...props} /> : null;
}

function SettingsSession({
  settings, profileId, profileName, profileGameInstanceId, profileUsesTou,
  onClose, onSave, onRunSetup, onMoveStorage, onSaveErrorLog, onOpenSupportLogs, trustOf,
}: SettingsModalProps) {
  const reduce = useReducedMotion();
  const modalRef = useRef<HTMLDivElement>(null);
  const headingRef = useRef<HTMLHeadingElement>(null);
  const tokenInput = useRef<HTMLInputElement>(null);
  const pending = useRef(false);
  const [busy, setBusy] = useState("");
  const [error, setError] = useState("");
  const [notice, setNotice] = useState("");
  const [section, setSection] = useState<Section>(settings.storageWarning ? "Storage" : "Game sources");
  const [confirmation, setConfirmation] = useState<Confirmation | null>(null);
  const [moveOpen, setMoveOpen] = useState(false);
  const [picker, setPicker] = useState<ReleaseTarget | null>(null);
  const [sourceDraft, setSourceDraft] = useState<GameInstance[] | null>(null);
  const [selectedId, setSelectedId] = useState(profileGameInstanceId);
  const [personalDraft, setPersonalDraft] = useState<PersonalMod[] | null>(null);
  const [localDraft, setLocalDraft] = useState<PersonalLocalMod[] | null>(null);
  const [personalUrl, setPersonalUrl] = useState("");
  const [personalError, setPersonalError] = useState("");
  const [loggingDraft, setLoggingDraft] = useState<boolean | null>(null);
  const [tokenIntent, setTokenIntent] = useState<GithubTokenAction["kind"]>("unchanged");
  const [token, setToken] = useState("");
  const [fix, setFix] = useState(false);
  const instances = sourceDraft ?? settings.gameInstances;
  const selected = instances.find((game) => game.id === selectedId) ?? instances[0];
  const assigned = settings.gameInstances.find((game) => game.id === profileGameInstanceId);
  const selectedNameError = selected && instanceNameError(selected, instances);
  const personalMods = personalDraft ?? settings.personalMods;
  const localMods = localDraft ?? settings.personalLocalMods ?? [];
  const logging = loggingDraft ?? !!settings.supportLogging;
  const loggingChanged = logging !== !!settings.supportLogging;
  const sourcesChanged = !!sourceDraft && (instances.length !== settings.gameInstances.length || instances.some((instance, index) => {
    const before = settings.gameInstances[index];
    return instance.id !== before.id || instance.name.trim() !== before.name || instance.path !== before.path ||
      instance.arch !== before.arch || instance.store !== before.store || instance.runtime !== before.runtime ||
      instance.build !== before.build || instance.sourceFingerprint !== before.sourceFingerprint ||
      (instance !== before && instance.sourceClean === true && !before.sourceFingerprint);
  }));
  const personalChanged = !!personalDraft && (personalMods.length !== settings.personalMods.length || personalMods.some((mod, index) => {
    const before = settings.personalMods[index];
    return mod.repo !== before.repo || mod.tag !== before.tag || mod.asset !== before.asset || (mod.enabled !== false) !== (before.enabled !== false);
  }));
  const localChanged = !!localDraft && (localMods.length !== (settings.personalLocalMods?.length ?? 0) || localMods.some((mod, index) => {
    const before = settings.personalLocalMods?.[index];
    return mod.path !== before?.path || (mod.enabled !== false) !== (before.enabled !== false);
  }));
  const dirty = sourcesChanged || personalChanged || localChanged || loggingChanged || tokenIntent !== "unchanged";
  const reviewingLoader = confirmation === "loader" || confirmation === "experimental";
  const title = confirmation === "save" ? "Review changes" : confirmation === "discard" ? "Discard unsaved changes?"
    : confirmation === "export" ? "Save filtered game log?" : reviewingLoader ? "Replace this profile’s loader?" : section;

  const showSection = (next: Section) => {
    setConfirmation(null);
    setSection(next);
    setError("");
    setNotice("");
  };
  const close = () => {
    if (pending.current || picker || moveOpen) return;
    if (confirmation) showSection(section);
    else if (dirty) {
      setError("");
      setConfirmation("discard");
    } else onClose();
  };
  useModalFocus(true, modalRef, close);
  useEffect(() => {
    if (tokenIntent === "set" && section === "GitHub token" && !confirmation) tokenInput.current?.focus();
    else if (confirmation) headingRef.current?.focus();
  }, [tokenIntent, section, confirmation]);

  const run = async (label: string, action: () => Promise<void>) => {
    if (pending.current) return;
    pending.current = true;
    setBusy(label);
    setError("");
    setNotice("");
    try {
      await action();
    } catch (reason) {
      const message = actionableError(reason);
      setError(token.trim() ? message.replaceAll(token.trim(), "[hidden]") : message);
      if (reviewingLoader) setConfirmation(null);
    } finally {
      pending.current = false;
      setBusy("");
    }
  };

  const inspect = (mode: "add" | "change" | "refresh") => run("Checking original game…", async () => {
    const path = mode === "refresh" ? selected.path : await pickFolder();
    if (!path || !modalRef.current) return;
    const game = await inspectGame(path);
    if (!modalRef.current) return;
    if (game.sourceClean === false || game.sourceModArtifacts?.length) {
      throw new Error(`Mod-loader artifacts found${game.sourceModArtifacts?.length ? `: ${game.sourceModArtifacts.slice(0, 4).join(", ")}` : ""}. The original folder was not changed.`);
    }
    if ((game.arch !== "x86" && game.arch !== "x64") || !game.runtime) {
      throw new Error("Could not identify the runtime or x86/x64 architecture. Choose the original folder containing Among Us.exe.");
    }
    const key = gamePathKey(game.path);
    const existing = instances.find((instance) => gamePathKey(instance.path) === key);
    if (mode !== "add" && existing && existing.id !== selected.id) {
      throw new Error(`This original is already saved as “${existing.name}”. Choose a different game folder.`);
    }
    const target = mode === "add" ? existing : selected;
    const store = existing && game.store === "manual" ? existing.store : game.store;
    const base = STORE_NAMES[store];
    let name = target?.name ?? base;
    if (!target) {
      let suffix = 2;
      while (instances.some((instance) => instance.name.trim().toLowerCase() === name.toLowerCase())) name = `${base} ${suffix++}`;
    }
    const refreshed: GameInstance = {
      ...game,
      id: target?.id ?? `game-${Date.now().toString(36)}-${Math.random().toString(36).slice(2, 7)}`,
      name, store, runtime: game.runtime,
      sourceFingerprint: undefined, sourceByteCount: undefined, sourceFileCount: undefined,
    };
    setSourceDraft(target ? instances.map((instance) => instance.id === target.id ? refreshed : instance) : [...instances, refreshed]);
    setSelectedId(refreshed.id);
    setNotice("Original checked. Save changes to record its files, size and fingerprint.");
  });

  const selectPersonal = () => {
    if (pending.current || picker) return;
    const parsed = parseGithubUrl(personalUrl.trim());
    if (!parsed) {
      setPersonalError("Enter owner/repository or a GitHub repository or release URL.");
      return;
    }
    setPersonalError("");
    const index = personalMods.findIndex((mod) => mod.repo.toLowerCase() === parsed.repo.toLowerCase());
    const previous = personalMods[index];
    setPicker({ ...parsed, repo: previous?.repo ?? parsed.repo, index: index < 0 ? undefined : index, name: previous?.name ?? parsed.repo.split("/")[1] });
  };

  const addLocal = () => run("Selecting local DLL…", async () => {
    const path = await pickLocalDll();
    if (!path) return;
    if (!/\.dll$/i.test(path)) throw new Error("Choose a single .dll plugin file.");
    const key = gamePathKey(path);
    if (localMods.some((candidate) => gamePathKey(candidate.path) === key)) throw new Error("This DLL is already a lobby default.");
    const file = path.split(/[\\/]/).at(-1) ?? path;
    setLocalDraft([...localMods, { path, name: file.replace(/\.dll$/i, ""), enabled: true }]);
  });

  const review = () => {
    if (!dirty || pending.current) return;
    const invalid = sourcesChanged && instances.find((instance) => instanceNameError(instance, instances));
    if (invalid) {
      showSection("Game sources");
      setSelectedId(invalid.id);
      setError(instanceNameError(invalid, instances));
      return;
    }
    if (tokenIntent === "set" && !token.trim()) {
      showSection("GitHub token");
      setError("Enter a token or cancel the replacement.");
      tokenInput.current?.focus();
      return;
    }
    setError("");
    setNotice("");
    setConfirmation("save");
  };

  const save = () => run("Saving changes…", async () => {
    const action: GithubTokenAction = tokenIntent === "set" ? { kind: "set", token: token.trim() }
      : tokenIntent === "clear" ? { kind: "clear" } : { kind: "unchanged" };
    const draft = { ...settings };
    if (sourcesChanged) draft.gameInstances = instances.map((instance) => ({ ...instance, name: instance.name.trim() }));
    if (personalChanged) draft.personalMods = personalMods;
    if (localChanged) draft.personalLocalMods = localMods;
    if (loggingChanged) draft.supportLogging = logging;
    await onSave(draft, action);
    setToken("");
    if (modalRef.current) onClose();
  });

  const reinstall = () => run("Reinstalling BepInEx…", async () => {
    if (!assigned || sourcesChanged || profileUsesTou) {
      throw new Error("This profile’s game or loader changed. Go back and check the assignment before reinstalling.");
    }
    const warning = await reinstallLoader(assigned.path, profileId, assigned.arch, fix, confirmation === "experimental");
    setConfirmation(null);
    if (warning) setError(warning);
    else setNotice("BepInEx reinstalled. Checking the isolated copy.");
  });

  return (
    <>
      <div className="fixed inset-0 z-50 grid place-items-center bg-black/60 p-5 max-[600px]:p-2"
        onClick={(event) => { if (event.target === event.currentTarget) close(); }}>
        <motion.div ref={modalRef} role="dialog" aria-modal="true" aria-labelledby="settings-title" tabIndex={-1}
          initial={reduce ? false : { opacity: 0, y: 6 }} animate={{ opacity: 1, y: 0 }} transition={{ duration: reduce ? 0 : 0.14 }}
          className="glass-strong flex h-[min(640px,calc(100dvh-3rem))] w-full max-w-[850px] flex-col overflow-hidden rounded-2xl text-[14px] text-ink">
          <header className="flex shrink-0 items-center gap-3 border-b border-white/10 px-5 py-3.5">
            <h2 id="settings-title" className="text-[22px] font-semibold">Settings</h2>
            <span className="min-w-0 flex-1 truncate border-l border-white/15 pl-3 text-[13px] text-ink-muted" title={profileName ?? profileId}>Profile: {profileName ?? profileId}</span>
            <button type="button" className={REMOVE} disabled={!!busy} onClick={close} aria-label={confirmation ? "Back to settings" : "Close settings"}><X size={18} weight="bold" /></button>
          </header>
          <div className="flex min-h-0 flex-1 max-[680px]:flex-col">
            <nav aria-label="Settings sections" className="scroll-region flex w-[188px] shrink-0 flex-col gap-1 overflow-y-auto border-r border-white/10 bg-black/10 p-3 max-[680px]:w-full max-[680px]:flex-row max-[680px]:overflow-x-auto max-[680px]:border-r-0 max-[680px]:border-b max-[680px]:p-2">
              {SECTIONS.map(([name, Icon]) => {
                const changed = (name === "Game sources" && sourcesChanged) || (name === "Lobby defaults" && (personalChanged || localChanged)) ||
                  (name === "GitHub token" && tokenIntent !== "unchanged") || (name === "Support" && loggingChanged);
                return (
                  <button type="button" key={name} disabled={!!busy || !!confirmation} data-autofocus={section === name ? true : undefined}
                    onClick={() => showSection(name)} aria-current={section === name ? "page" : undefined}
                    className={`ring-focus flex shrink-0 items-center gap-2.5 rounded-lg px-3 py-2.5 text-left text-[14px] font-medium disabled:opacity-60 ${section === name ? "bg-accent/15 text-accent" : "text-ink-muted hover:bg-white/5 hover:text-ink"}`}>
                    <Icon size={18} /> {name}
                    {changed && <span aria-label="Unsaved changes" className="ml-auto text-accent">*</span>}
                    {name === "Storage" && settings.storageWarning && <WarningCircle size={16} aria-label="Storage warning" className="ml-auto text-[#ffdc9c]" />}
                  </button>
                );
              })}
            </nav>
            <div key={confirmation ?? section} className="scroll-region flex-1 overflow-x-hidden overflow-y-auto px-6 py-5 max-[520px]:px-4">
              <h3 ref={headingRef} tabIndex={-1} className="mb-2 text-[19px] leading-6 font-semibold outline-none">{title}</h3>
              <fieldset disabled={!!busy} className="min-w-0 text-ink-muted [overflow-wrap:anywhere]">
                {confirmation === "discard" ? (
                  <p>Discard edits to sources, lobby defaults, your token or logging. Completed storage moves and loader installs won’t be undone.</p>
                ) : confirmation === "save" ? (
                  <div className="space-y-4">
                    <p>These changes will be saved together on this device.</p>
                    {sourcesChanged && <div className="space-y-2">
                      <h4 className={LABEL}>Game sources</h4>
                      {settings.gameInstances.filter((before) => !instances.some((game) => before.id === game.id)).map((game) => (
                        <p key={game.id}>Forget “{game.name}”. The original folder stays on disk.<span className={PATH}>{displayPath(game.path)}</span></p>
                      ))}
                      {instances.map((game) => {
                        const before = settings.gameInstances.find((other) => game.id === other.id);
                        if (before === game) return null;
                        return (
                          <div key={game.id}>
                            <p>{!before ? "Add" : before.path !== game.path ? "Change folder for" : !game.sourceFingerprint ? "Refresh" : "Rename"} {before && before.name !== game.name ? `“${before.name}” to ` : ""}“{game.name.trim()}” · {STORE_NAMES[game.store]} · {game.arch} · {game.runtime} · {game.build ?? "Unknown build"}</p>
                            {before && before.path !== game.path && <span className={PATH}>From: {displayPath(before.path)}</span>}
                            <span className={PATH}>{displayPath(game.path)}</span>
                          </div>
                        );
                      })}
                      <p className="text-[13px]">Source updates affect every profile assigned to that game. The original is read-only. Changed files may require a new isolated copy.</p>
                    </div>}
                    {(personalChanged || localChanged) && <div className="space-y-2">
                      <h4 className={LABEL}>Lobby defaults after saving</h4>
                      {personalMods.map((mod) => <p key={`${mod.repo}/${mod.tag}/${mod.asset}`}>{mod.enabled === false ? "Off" : "On"} · {mod.repo} · {mod.tag}<span className={PATH}>{mod.asset}</span></p>)}
                      {localMods.map((mod) => <p key={mod.path}>{mod.enabled === false ? "Off" : "On"} · {mod.name}<span className={PATH}>{displayPath(mod.path)}</span></p>)}
                      {!personalMods.length && !localMods.length && <p>No personal defaults.</p>}
                      <p className={WARNING}>Enabled plugins can run code on your computer when you play. Save only files and releases you trust. Removing a default does not delete its original file.</p>
                    </div>}
                    {tokenIntent !== "unchanged" && <p>{tokenIntent === "clear" ? "Remove the saved GitHub token." : settings.hasGithubToken ? "Replace the saved GitHub token." : "Store a GitHub token on this device."}</p>}
                    {loggingChanged && <p>{logging ? "Enable" : "Disable"} diagnostic logging and reset the current app log.</p>}
                  </div>
                ) : confirmation === "export" ? (
                  <div className="space-y-4">
                    <p>Save a copy of <span className="font-mono text-[13px]">LogOutput.log</span> from the isolated instance for <strong className="text-ink">{profileName ?? profileId}</strong>. You choose the destination.</p>
                    <p className={WARNING}>This log is not redacted. It may contain account names, private paths, connection details or secrets written by mods. Review it and remove private information before sharing.</p>
                  </div>
                ) : reviewingLoader && assigned ? (
                  <div className="space-y-4">
                    <p>Reinstall {confirmation === "experimental" ? "the latest experimental BepInEx build" : "BepInEx be.753"} for <strong className="text-ink">{profileName ?? profileId}</strong> {fix ? "with" : "without"} the optional UnityDoorstop 4.5.1 fix.</p>
                    <p>{assigned.name} · {assigned.arch} · {assigned.runtime}<span className={PATH}>{displayPath(assigned.path)}</span></p>
                    <p className={WARNING}>Stop the game first. This rebuilds the isolated copy immediately. Canceling settings later won’t undo it. The original game is untouched.</p>
                    {confirmation === "experimental" && <p>Experimental builds can break mods that work with the pinned loader.</p>}
                  </div>
                ) : section === "Game sources" ? (
                  <>
                    <p>Original game folders are read-only. Each profile runs from a separate copy.</p>
                    <div className="mt-4 flex items-center justify-between gap-2">
                      <p className={LABEL}>Saved games ({instances.length})</p>
                      <button type="button" className={BUTTON} onClick={() => void inspect("add")}><Plus size={15} weight="bold" />Add source</button>
                    </div>
                    <div className="mt-2 divide-y divide-white/10 border-y border-white/10">
                      {instances.map((instance) => {
                        const inUse = instance.id === profileGameInstanceId;
                        const active = selected?.id === instance.id;
                        return (
                          <div key={instance.id} className={`flex min-w-0 items-center gap-1 pr-2 ${active ? "bg-accent/10" : ""}`}>
                            <button type="button" aria-pressed={active} onClick={() => { setSelectedId(instance.id); setNotice(""); setError(""); }}
                              className="ring-focus flex min-w-0 flex-1 items-center gap-3 rounded-lg px-3 py-2.5 text-left hover:bg-white/5">
                              <GameController size={19} className={active ? "shrink-0 text-accent" : "shrink-0"} />
                              <span className="min-w-0 flex-1">
                                <span className="flex items-center gap-2"><span className="truncate font-semibold text-ink" title={instance.name}>{instance.name || "Unnamed instance"}</span>{inUse && <span className="shrink-0 text-[12px] text-accent">This profile</span>}</span>
                                <span className="block truncate text-[13px]">{STORE_NAMES[instance.store]} · {instance.arch} · {instance.runtime} · {instance.build ?? "Build unknown"}</span>
                              </span>
                            </button>
                            <button type="button" className={REMOVE} disabled={inUse} title={inUse ? "This profile uses this source. Change its folder instead." : "Forget source"}
                              aria-label={`Remove ${instance.name} from saved games`} onClick={() => {
                                setSourceDraft(instances.filter((candidate) => candidate.id !== instance.id));
                                setNotice(`“${instance.name}” will be forgotten on save. No game files will be removed.`);
                                setError("");
                              }}><TrashSimple size={17} /></button>
                          </div>
                        );
                      })}
                      {!instances.length && <p className="py-4">No games saved. Add the original folder containing Among Us.exe, or run setup below.</p>}
                    </div>
                    {selected && (
                      <div className="mt-4 space-y-3">
                        <label className={LABEL}>
                          <span className="flex justify-between">Instance name<span className="font-normal text-ink-faint">{selected.name.length}/{MAX_INSTANCE_NAME}</span></span>
                          <input className={`${INPUT} mt-1 block w-full font-normal`} value={selected.name} maxLength={MAX_INSTANCE_NAME} aria-label="Instance name"
                            aria-invalid={!!selectedNameError} aria-describedby={selectedNameError ? "instance-name-error" : undefined}
                            onChange={(event) => {
                              const name = event.target.value;
                              setSourceDraft(instances.map((game) => game === selected ? { ...game, name } : game));
                              setError("");
                            }} />
                        </label>
                        {selectedNameError && <p id="instance-name-error" className={ERROR}>{selectedNameError}</p>}
                        <div><p className={LABEL}>Original folder</p><span className={PATH}>{displayPath(selected.path)}</span></div>
                        <div className="flex flex-wrap gap-2">
                          <button type="button" className={BUTTON} onClick={() => void inspect("refresh")}><ArrowsClockwise size={16} />Check original</button>
                          <button type="button" className={BUTTON} onClick={() => void inspect("change")}><FolderOpen size={16} />Change folder</button>
                        </div>
                        {selected.sourceClean === false ? <p className={WARNING}>Mod files found: {selected.sourceModArtifacts?.join(", ") || "unknown files"}. Repair this copy in the store, then check again.</p>
                          : selected.sourceFingerprint ? <details className="text-[13px]">
                            <summary className="ring-focus w-fit cursor-pointer rounded font-medium text-accent">Recorded files and fingerprint</summary>
                            <p className="mt-2">{selected.sourceFileCount?.toLocaleString() ?? "Unknown"} files · {selected.sourceByteCount?.toLocaleString() ?? "Unknown"} bytes</p>
                            <span className={PATH}>{selected.sourceFingerprint}</span>
                          </details> : <p className="text-[13px]">{selected.sourceClean ? "New source record pending. Save changes to record the fingerprint." : "No fingerprint recorded. Check the original and save before building or repairing an instance."}</p>}
                        {selected.store === "msstore" && selected.writable === false && <p className="text-[13px]">This Microsoft Store folder is read-only. The isolated copy needs writable storage.</p>}
                      </div>
                    )}
                    <div className={`${SECTION} flex flex-wrap items-center justify-between gap-3`}>
                      <div className="min-w-[180px] flex-1"><p className={LABEL}>Setup assistant</p><p className="text-[13px]">{dirty ? "Save or discard your edits before running setup." : "Assign a game or change this profile’s mod setup."}</p></div>
                      <button type="button" disabled={dirty} className={BUTTON} onClick={onRunSetup}>Run setup</button>
                    </div>
                  </>
                ) : section === "Lobby defaults" ? (
                  <>
                    <p>Enabled personal mods join lobby profiles on this device when you apply a code. A lobby’s required version takes priority. Saving here does not install anything now.</p>
                    <div className={SECTION}>
                      <label htmlFor="personal-repo" className={LABEL}>GitHub repository or release URL</label>
                      <div className="mt-1.5 flex gap-2">
                        <input id="personal-repo" className={`${INPUT} flex-1`} maxLength={300} value={personalUrl} placeholder="owner/repository" spellCheck={false}
                          aria-invalid={!!personalError} aria-describedby={personalError ? "personal-error" : undefined}
                          onChange={(event) => { setPersonalUrl(event.target.value); setPersonalError(""); }}
                          onKeyDown={(event) => { if (event.key === "Enter" && !event.nativeEvent.isComposing) { event.preventDefault(); selectPersonal(); } }} />
                        <button type="button" className={BUTTON} disabled={!personalUrl.trim()} onClick={selectPersonal}>Pick version</button>
                      </div>
                      {personalError && <p role="alert" id="personal-error" className={`${ERROR} mt-2`}>{personalError}</p>}
                      <div className="mt-3 divide-y divide-white/10">
                        {personalMods.map((mod, index) => (
                          <div key={`${mod.repo}/${mod.tag}/${mod.asset}`} className="flex items-center gap-2 py-2.5">
                            <Toggle on={mod.enabled !== false} label={`Include ${mod.name ?? mod.repo} in lobby defaults`} disabled={!!busy}
                              onChange={() => setPersonalDraft(personalMods.map((entry) => entry === mod ? { ...mod, enabled: mod.enabled === false } : entry))} />
                            <div className="min-w-0 flex-1">
                              <p className="font-medium text-ink">{mod.repo} <TrustBadge trust={trustOf(mod.repo)} compact /></p>
                              <span className={PATH}>{mod.asset}</span>
                            </div>
                            <button type="button" className={`${BUTTON} max-w-[30%]`} aria-label={`Change ${mod.repo} version`} title={mod.tag}
                              onClick={() => setPicker({ repo: mod.repo, name: mod.name ?? mod.repo, index })}>
                              <span className="truncate font-mono text-[12px]">{mod.tag}</span><CaretDown size={13} className="shrink-0" />
                            </button>
                            <button type="button" aria-label={`Remove ${mod.repo} from lobby defaults`} className={REMOVE} onClick={() => setPersonalDraft(personalMods.filter((entry) => entry !== mod))}><TrashSimple size={17} /></button>
                          </div>
                        ))}
                        {!personalMods.length && <p className="text-[13px]">No personal GitHub mods.</p>}
                      </div>
                    </div>
                    <div className={SECTION}>
                      <div className="flex flex-wrap items-center justify-between gap-3">
                        <div className="min-w-[180px] flex-1"><p className={LABEL}>Local DLLs</p><p className="text-[13px]">Local files and paths never enter a shared code.</p></div>
                        <button type="button" className={BUTTON} onClick={() => void addLocal()}><FileCode size={16} />Add local DLL</button>
                      </div>
                      <div className="mt-2 divide-y divide-white/10">
                        {localMods.map((mod) => (
                          <div key={mod.path} className="flex items-center gap-2 py-2.5">
                            <Toggle on={mod.enabled !== false} label={`Include ${mod.name} in lobby defaults`} disabled={!!busy}
                              onChange={() => setLocalDraft(localMods.map((entry) => entry === mod ? { ...mod, enabled: mod.enabled === false } : entry))} />
                            <div className="min-w-0 flex-1"><p className="font-medium text-ink">{mod.name}</p><span className={PATH}>{displayPath(mod.path)}</span></div>
                            <button type="button" aria-label={`Remove ${mod.name} from local defaults`} className={REMOVE} onClick={() => setLocalDraft(localMods.filter((entry) => entry !== mod))}><TrashSimple size={17} /></button>
                          </div>
                        ))}
                        {!localMods.length && <p className="text-[13px]">No local DLLs.</p>}
                      </div>
                      <p className={`${WARNING} mt-4`}>Mods run code on your computer. Only add releases and DLLs you trust.</p>
                    </div>
                  </>
                ) : section === "GitHub token" ? (
                  <>
                    <p>Optional for authenticated GitHub requests. Most catalog checks do not require a token.</p>
                    <div className={`${SECTION} space-y-3`}>
                      <p className={LABEL}>{settings.hasGithubToken ? "Token saved in your system credential store" : "No token saved"}</p>
                      {tokenIntent === "unchanged" ? (
                        <div className="flex flex-wrap gap-2">
                          <button type="button" className={BUTTON} onClick={() => setTokenIntent("set")}>{settings.hasGithubToken ? "Replace token" : "Add token"}</button>
                          {settings.hasGithubToken && <button type="button" className={BUTTON} onClick={() => setTokenIntent("clear")}>Clear token</button>}
                        </div>
                      ) : (
                        <>
                          {tokenIntent === "clear" ? <p className={WARNING}>Saving will remove the token from this device.</p> : (
                            <label className={LABEL}>{settings.hasGithubToken ? "Replacement GitHub token" : "New GitHub token"}
                              <input ref={tokenInput} className={`${INPUT} mt-2 block w-full font-mono`} value={token} maxLength={512} type="password" spellCheck={false} autoComplete="new-password" autoCapitalize="none"
                                onChange={(event) => { setToken(event.target.value); setError(""); }} />
                            </label>
                          )}
                          <button type="button" className={BUTTON} onClick={() => { setToken(""); setTokenIntent("unchanged"); setError(""); }}>
                            {settings.hasGithubToken ? "Keep stored token" : "Cancel token entry"}
                          </button>
                        </>
                      )}
                      <p className="text-[13px]">The saved value is never shown here. It stays out of lobby codes and support snapshots.</p>
                    </div>
                  </>
                ) : section === "Storage" ? (
                  <>
                    <p>Isolated games and source records use this folder. Moving storage also moves the download cache. Profiles and settings stay in app data.</p>
                    <div className={`${SECTION} space-y-3`}>
                      <div><p className={LABEL}>Active folder</p><span className={PATH}>{displayPath(settings.activeStoragePath)}</span></div>
                      {settings.storagePath && <div><p className={LABEL}>Default location</p><span className={PATH}>{displayPath(settings.defaultStoragePath)}</span></div>}
                      {settings.storageWarning && <p role="alert" className={WARNING}>{actionableError(settings.storageWarning)}</p>}
                      <button type="button" className={BUTTON} disabled={sourcesChanged} onClick={() => setMoveOpen(true)}><HardDrives size={16} />Change location</button>
                      <p className="text-[13px]">{sourcesChanged ? "Save or discard game source edits before moving storage." : "Review the destination first. Moving storage takes effect separately from Save changes."}</p>
                    </div>
                  </>
                ) : section === "BepInEx" ? (
                  !assigned ? <p>No game assigned to this profile. Run setup under Game sources first.</p> : (
                    <>
                      <p>{assigned.name} · {assigned.arch} · {assigned.runtime}<span className={PATH}>{displayPath(assigned.path)}</span></p>
                      {sourcesChanged ? <p className={`${WARNING} mt-4`}>Save or discard game source changes before checking or reinstalling the loader.</p> : (
                        <>
                          <LoaderDetails key={assigned.path} instance={assigned} profileId={profileId} />
                          <div className={SECTION}>
                            {profileUsesTou ? <p>Town of Us controls this profile’s BepInEx and UnityDoorstop. Change or reinstall the Town of Us release in the profile.</p> : (
                              <>
                                <label className="flex items-start gap-2 text-[13px]">
                                  <input className="ring-focus mt-0.5 size-4 shrink-0 accent-accent" type="checkbox" checked={fix} onChange={(event) => setFix(event.target.checked)} />
                                  Include the optional UnityDoorstop 4.5.1 fix if the standard loader fails to start.
                                </label>
                                <button type="button" className={`${BUTTON} mt-3`} onClick={() => setConfirmation("loader")}><ArrowsClockwise size={16} />Reinstall BepInEx be.753</button>
                                <details className="mt-3 text-[13px]">
                                  <summary className="ring-focus w-fit cursor-pointer rounded text-accent">Advanced</summary>
                                  <button type="button" className={`${BUTTON} mt-2`} onClick={() => setConfirmation("experimental")}>Install latest experimental build</button>
                                </details>
                              </>
                            )}
                          </div>
                        </>
                      )}
                    </>
                  )
                ) : (
                  <>
                    <p>Keep troubleshooting files on this device. Nothing here sends a report. Check each file before sharing it.</p>
                    <div className={`${SECTION} space-y-3`}>
                      <div className="flex items-center justify-between gap-3">
                        <p className={LABEL}>Diagnostic logging · {logging ? "On" : "Off"}</p>
                        <Toggle on={logging} onChange={() => setLoggingDraft(!logging)} disabled={!!busy} label="Diagnostic logging" />
                      </div>
                      <p>Enable logging, save, then reproduce the problem. The app records command and launch events. Changing this switch resets the current app log on save.</p>
                      <p className="text-[13px]">Opening the folder refreshes the support snapshot. It excludes raw game logs. Review the folder for older files before sharing.</p>
                      <button type="button" className={BUTTON} disabled={loggingChanged} onClick={() => void run("Opening support folder…", onOpenSupportLogs)}><FolderOpen size={17} />Open logs</button>
                      {loggingChanged && <p className="text-[13px]">Save or discard the logging change first.</p>}
                    </div>
                    <div className={`${SECTION} space-y-3`}>
                      <p className={LABEL}>BepInEx error log</p>
                      <p className={WARNING}>This copies the active profile’s game log. Known credentials and paths are filtered, but mods can log other private details. Review the file before sharing.</p>
                      <button type="button" className={BUTTON} disabled={!assigned} onClick={() => setConfirmation("export")}><FileArrowDown size={17} />Save error log</button>
                      {!assigned && <p className="text-[13px]">Assign a game and launch this profile to create its log.</p>}
                    </div>
                  </>
                )}
              </fieldset>
            </div>
          </div>
          <footer className="shrink-0 border-t border-white/10 px-5 py-3.5">
            {error && <p role="alert" className={`scroll-region mb-3 max-h-[14dvh] overflow-y-auto ${ERROR}`}>{error}</p>}
            <div className="flex flex-wrap items-center justify-end gap-2">
              <p role="status" className="mr-auto flex min-w-0 flex-1 items-center gap-2 text-[13px] text-ink-muted [overflow-wrap:anywhere]">
                {!busy && notice && !confirmation && <CheckCircle size={17} weight="fill" className="shrink-0 text-crew-mint" />}
                {busy || (!confirmation && (notice || (dirty ? "Unsaved changes" : "No unsaved changes")))}
              </p>
              {confirmation ? (
                <>
                  <button type="button" className={BUTTON} disabled={!!busy} onClick={close}>{confirmation === "discard" ? "Keep editing" : "Back"}</button>
                  {confirmation === "discard" ? <button type="button" className={`${BUTTON} text-[#ffb4b4]`} onClick={onClose}>Discard changes</button>
                    : confirmation === "save" ? <button type="button" className={PRIMARY} disabled={!!busy || !dirty} onClick={() => void save()}>Save changes</button>
                    : confirmation === "export" ? <button type="button" className={PRIMARY} disabled={!!busy} onClick={() => void run("Saving error log…", async () => { await onSaveErrorLog(); setConfirmation(null); })}>Choose destination</button>
                    : <button type="button" className={PRIMARY} disabled={!!busy || !assigned || sourcesChanged || profileUsesTou} onClick={() => void reinstall()}>Reinstall now</button>}
                </>
              ) : (
                <>
                  <button type="button" className={BUTTON} disabled={!!busy} onClick={close}>{dirty ? "Cancel" : "Close"}</button>
                  <button type="button" className={PRIMARY} disabled={!!busy || !dirty} onClick={review}>Review changes</button>
                </>
              )}
            </div>
          </footer>
        </motion.div>
      </div>
      {moveOpen && <StorageMoveDialog activeStoragePath={settings.activeStoragePath} defaultStoragePath={settings.defaultStoragePath}
        storageWarning={settings.storageWarning} onMoveStorage={onMoveStorage} onClose={(moved) => {
          setMoveOpen(false);
          if (moved) { setNotice("Storage move finished. Check the active folder above."); setError(""); }
        }} />}
      {picker && <ReleasePicker open personal repo={picker.repo} modName={picker.name} trust={trustOf(picker.repo)} busy={!!busy}
        profileId={profileId} instance={assigned} currentVersion={picker.index === undefined ? undefined : personalMods[picker.index]?.tag}
        requestedTag={picker.requestedTag} requestedAsset={picker.requestedAsset} onClose={() => setPicker(null)}
        onPick={(repo, tag, asset) => {
          if (repo.toLowerCase() !== picker.repo.toLowerCase()) return;
          if (personalMods.some((mod, index) => index !== picker.index && mod.repo.toLowerCase() === repo.toLowerCase() && mod.tag === tag && mod.asset === asset)) {
            throw new Error("This release file is already a lobby default.");
          }
          const previous = picker.index === undefined ? undefined : personalMods[picker.index];
          const replacement = { repo: picker.repo, tag, asset, name: picker.name, enabled: previous?.enabled ?? true };
          setPersonalDraft(previous ? personalMods.map((entry) => entry === previous ? replacement : entry) : [...personalMods, replacement]);
          setPersonalUrl("");
          setPicker(null);
        }} />}
    </>
  );
}
