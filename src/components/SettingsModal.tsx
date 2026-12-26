import { useEffect, useRef, useState } from "react";
import { motion, useReducedMotion } from "motion/react";
import {
  ArrowsClockwise, CaretDown, CaretRight, CheckCircle, FileArrowDown, FileCode, FolderOpen,
  GameController, GearSix, GithubLogo, HardDrives, Plus, TrashSimple, WarningCircle, X,
} from "@phosphor-icons/react";
import logo from "../../docs/assets/logo-mark.svg";
import { inspectGame, loaderStatus, pickFolder, pickLocalDll, reinstallLoader, type LoaderStatus } from "../lib/bridge";
import { displayPath } from "../lib/displayPath";
import { gamePathKey, runtimeName } from "../lib/gamePath";
import { RuntimeSelect } from "./RuntimeSelect";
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
const PRIMARY = "ring-focus primary inline-flex min-h-10 max-w-full items-center justify-center gap-2 px-4 py-2 font-bold disabled:opacity-50";
const BUTTON = "ring-focus control inline-flex min-h-9 max-w-full items-center justify-center gap-2 px-3 py-1.5 font-semibold disabled:opacity-50";
const REMOVE = "ring-focus grid size-9 shrink-0 place-items-center rounded-[5px] text-ink-muted hover:bg-control hover:text-danger disabled:opacity-40";
const INPUT = "ring-focus control min-h-9 min-w-0 max-w-full px-3 py-1.5 text-[15px] font-normal placeholder:text-ink-faint disabled:opacity-50";
const PATH = "block select-text font-mono text-[13px] leading-5 text-ink-muted [overflow-wrap:anywhere]";
const LABEL = "block text-[16px] leading-6 font-semibold text-ink";
const ERROR = "text-[14px] text-danger [overflow-wrap:anywhere]";
const WARNING = "border-l-2 border-warning pl-3 text-[14px] text-warning [overflow-wrap:anywhere]";
const ROW = "group-row flex flex-wrap items-center justify-between gap-x-4 gap-y-2 py-3";
const SUMMARY = "ring-focus flex w-fit max-w-full items-center gap-1 rounded text-[14px] font-semibold text-ink-dim hover:text-ink [&::-webkit-details-marker]:hidden";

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
    <div className="group-row py-3">
      <p role="alert" className={ERROR}>Could not check the loader. {error}</p>
      <button type="button" className={`${BUTTON} mt-2`} onClick={() => setAttempt((n) => n + 1)}>Retry status check</button>
    </div>
  );
  if (!status) return <p role="status" className="group-row py-3">Checking the isolated copy…</p>;
  const checks: Array<[string, boolean, string?]> = [
    ["Profile instance", status.workspaceReady],
    ["Doorstop (winhttp.dll)", status.winhttp],
    ["BepInEx core", status.preloader],
    [`Loader${status.installedVersion ? ` ${status.installedVersion}` : ""}`, status.current],
    [".NET runtime", status.dotnet],
  ];
  if (instance.store === "steam") checks.push(["Steam launch fix", status.steamAppid, "Absent"]);
  if (status.runtime !== "native") checks.push([`${runtimeName(status.runtime)} winhttp override`, status.runtimeReady]);
  return (
    <>
      {(!status.gameFound || !status.workspaceReady) && <div className="group-row space-y-2 py-3">
        {!status.gameFound && <p className={WARNING}>The original game is unavailable. Reconnect its drive before repairing.</p>}
        {!status.workspaceReady && <p className={WARNING}>This profile’s copy is not prepared for its current mods.</p>}
      </div>}
      <dl className="group-row px-0">
        {checks.map(([name, ok, inactive]) => (
          <div className={ROW} key={name}>
            <dt className={LABEL}>{name}</dt>
            <dd className={`flex shrink-0 items-center gap-1.5 ${ok ? "text-ink-dim" : inactive ? "text-ink-muted" : "text-warning"}`}>
              {ok && <CheckCircle size={17} aria-hidden="true" />}
              {ok ? "Found" : inactive ?? "Missing"}
            </dd>
          </div>
        ))}
      </dl>
      <div className="group-row py-3">
        <p>Plugins: {status.profilePlugins} in profile · {status.gamePlugins} in isolated copy</p>
        {status.workspacePath && <span className={PATH}>{displayPath(status.workspacePath)}</span>}
      </div>
    </>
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
  const confirmationTrigger = useRef<HTMLElement | null>(null);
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

  const requestConfirmation = (action: Confirmation) => {
    confirmationTrigger.current = document.activeElement instanceof HTMLElement ? document.activeElement : null;
    setConfirmation(action);
  };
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
      requestConfirmation("discard");
    } else onClose();
  };
  useModalFocus(true, modalRef, close);
  useEffect(() => {
    if (confirmation) {
      headingRef.current?.focus();
    } else if (confirmationTrigger.current) {
      const trigger = confirmationTrigger.current;
      confirmationTrigger.current = null;
      const target = modalRef.current?.contains(trigger) && !trigger.matches(":disabled") ? trigger : headingRef.current;
      target?.focus();
      target?.scrollIntoView({ block: "nearest" });
    } else if (tokenIntent === "set" && section === "GitHub token") {
      tokenInput.current?.focus();
    }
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
      name, store, runtime: existing && game.runtimeOptions?.includes(existing.runtime) ? existing.runtime : game.runtime,
      linux: mode === "refresh" ? selected.linux : undefined,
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
    requestConfirmation("save");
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
    const warning = await reinstallLoader(assigned.path, profileId, assigned.arch, confirmation === "experimental");
    setConfirmation(null);
    if (warning) setError(warning);
    else setNotice("BepInEx reinstalled. Checking the isolated copy.");
  });

  return (
    <>
      <div className="fixed inset-0 z-50 grid grid-cols-1 grid-rows-1 place-items-center bg-black/60 p-5 max-[1160px]:p-2 max-[1121px]:p-0"
        onClick={(event) => { if (event.target === event.currentTarget) close(); }}>
        <motion.div ref={modalRef} role="dialog" aria-modal="true" aria-labelledby="settings-title" tabIndex={-1}
          initial={reduce ? false : { opacity: 0, y: 6 }} animate={{ opacity: 1, y: 0 }} transition={{ duration: reduce ? 0 : 0.18 }}
          className="panel scroll-region flex h-full max-h-[742px] w-full max-w-[1120px] flex-col overflow-y-auto text-[15px] leading-5.5 max-[1121px]:max-h-none max-[1121px]:rounded-none max-[1121px]:border-0">
          <header className="mx-7 flex shrink-0 items-center gap-3 border-b border-line py-4 max-[760px]:mx-4 max-[760px]:gap-2 max-[760px]:py-2 [@media(max-height:735px)]:py-2.5 [@media(max-height:510px)]:py-1">
            <img src={logo} alt="" className="size-9 shrink-0 max-[420px]:size-7" />
            <span className="shrink-0 text-[26px] leading-8 font-bold tracking-tight max-[760px]:text-[20px]">Perfect Sync</span>
            <span className="min-w-0 flex-1 truncate text-right text-ink-muted" title={profileName ?? profileId}>Profile: {profileName ?? profileId}</span>
            <button type="button" className="ring-focus grid size-10 shrink-0 place-items-center rounded-[5px] text-ink-dim hover:bg-[#a62e31] hover:text-ink disabled:opacity-50" disabled={!!busy} onClick={close} aria-label={confirmation ? "Back to settings" : "Close settings"}><X size={25} aria-hidden="true" /></button>
          </header>
          <div className="mt-4 flex min-h-28 flex-1 max-[760px]:mt-2 max-[760px]:min-h-44 max-[760px]:flex-col max-[760px]:gap-3">
            <nav aria-label="Settings sections" className="scroll-region mx-4 grid max-h-[26dvh] shrink-0 grid-cols-2 gap-1 overflow-y-auto border-b border-line py-1 pb-3 min-[540px]:grid-cols-3 min-[760px]:mx-0 min-[760px]:flex min-[760px]:max-h-none min-[760px]:w-[max(224px,23.5%)] min-[760px]:flex-col min-[760px]:gap-1.5 min-[760px]:border-r min-[760px]:border-b-0 min-[760px]:px-3 min-[1040px]:px-5">
              <h2 id="settings-title" className="mb-4 px-3 text-[18px] text-ink-muted max-[760px]:sr-only">Settings</h2>
              {SECTIONS.map(([name, Icon]) => {
                const changed = (name === "Game sources" && sourcesChanged) || (name === "Lobby defaults" && (personalChanged || localChanged)) ||
                  (name === "GitHub token" && tokenIntent !== "unchanged") || (name === "Support" && loggingChanged);
                return (
                  <button type="button" key={name} disabled={!!busy || !!confirmation} data-autofocus={section === name ? true : undefined}
                    onClick={() => showSection(name)} aria-current={section === name ? "page" : undefined}
                    className="nav-choice ring-focus flex min-h-[53px] shrink-0 items-center gap-2 px-3 py-2 text-left text-[18px] aria-[current=page]:font-bold disabled:opacity-60 max-[760px]:min-h-9 max-[760px]:gap-1 max-[760px]:px-1.5 max-[760px]:py-1 max-[760px]:text-[15px]">
                    <Icon size={21} aria-hidden="true" className="shrink-0 max-[760px]:size-4 max-[360px]:hidden" />
                    <span className="flex-1">{name}{changed && <span aria-label="Unsaved changes">*</span>}</span>
                    {name === "Storage" && settings.storageWarning && <WarningCircle size={17} aria-label="Storage warning" className="shrink-0" />}
                    {section === name && <CaretRight size={17} aria-hidden="true" className="shrink-0" />}
                  </button>
                );
              })}
            </nav>
            <div key={confirmation ?? section} tabIndex={0} role="region" aria-labelledby="settings-page"
              className="scroll-region flex-1 overflow-y-auto px-7 pb-3.5 max-[960px]:px-4">
              <h3 id="settings-page" ref={headingRef} tabIndex={-1} className="mb-1 text-[26px] leading-8 font-bold outline-none max-[500px]:text-[23px]">{title}</h3>
              <fieldset disabled={!!busy} className="min-w-0 space-y-6 text-ink-muted [overflow-wrap:anywhere]">
                {confirmation === "discard" ? (
                  <div className="group-surface mt-5">
                    <p className="group-row py-3">Discard edits to sources, lobby defaults, your token or logging. Completed storage moves and loader installs won’t be undone.</p>
                  </div>
                ) : confirmation === "save" ? (
                  <>
                    <p>These changes will be saved together on this device.</p>
                    {sourcesChanged && <section>
                      <div className="section-heading"><h4>Game sources</h4></div>
                      <div className="group-surface">
                        {settings.gameInstances.filter((before) => !instances.some((game) => before.id === game.id)).map((game) => (
                          <p className="group-row py-3" key={game.id}>Forget “{game.name}”. The original folder stays on disk.<span className={PATH}>{displayPath(game.path)}</span></p>
                        ))}
                        {instances.map((game) => {
                          const before = settings.gameInstances.find((other) => game.id === other.id);
                          if (before === game) return null;
                          return (
                            <div className="group-row py-3" key={game.id}>
                              <p>{!before ? "Add" : before.path !== game.path ? "Change folder for" : before.runtime !== game.runtime ? "Change runtime for" : !game.sourceFingerprint ? "Refresh" : "Rename"} {before && before.name !== game.name ? `“${before.name}” to ` : ""}“{game.name.trim()}” · {STORE_NAMES[game.store]} · {game.arch} · {runtimeName(game.runtime)} · {game.build ?? "Unknown build"}</p>
                              {before && before.path !== game.path && <span className={PATH}>From: {displayPath(before.path)}</span>}
                              <span className={PATH}>{displayPath(game.path)}</span>
                            </div>
                          );
                        })}
                      </div>
                      <p className="mt-2 text-[14px]">Source updates affect every profile assigned to that game. The original is read-only. Changed files may require a new isolated copy.</p>
                    </section>}
                    {(personalChanged || localChanged) && <section>
                      <div className="section-heading"><h4>Lobby defaults after saving</h4></div>
                      <div className="group-surface">
                        {personalMods.map((mod) => <p className="group-row py-3" key={`${mod.repo}/${mod.tag}/${mod.asset}`}>{mod.enabled === false ? "Off" : "On"} · {mod.repo} · {mod.tag}<span className={PATH}>{mod.asset}</span></p>)}
                        {localMods.map((mod) => <p className="group-row py-3" key={mod.path}>{mod.enabled === false ? "Off" : "On"} · {mod.name}<span className={PATH}>{displayPath(mod.path)}</span></p>)}
                        {!personalMods.length && !localMods.length && <p className="group-row py-3">No personal defaults.</p>}
                      </div>
                      <p className={`${WARNING} mt-3`}>Enabled plugins can run code on your computer when you play. Save only files and releases you trust. Removing a default does not delete its original file.</p>
                    </section>}
                    {(tokenIntent !== "unchanged" || loggingChanged) && <section>
                      <div className="section-heading"><h4>Device settings</h4></div>
                      <div className="group-surface">
                        {tokenIntent !== "unchanged" && <p className="group-row py-3">{tokenIntent === "clear" ? "Remove the saved GitHub token." : settings.hasGithubToken ? "Replace the saved GitHub token." : "Store a GitHub token on this device."}</p>}
                        {loggingChanged && <p className="group-row py-3">{logging ? "Enable" : "Disable"} diagnostic logging and reset the current app log.</p>}
                      </div>
                    </section>}
                  </>
                ) : confirmation === "export" ? (
                  <>
                    <div className="group-surface mt-5">
                      <p className="group-row py-3">Save a copy of <span className="font-mono text-[13px]">LogOutput.log</span> from the isolated instance for <strong className="text-ink">{profileName ?? profileId}</strong>. You choose the destination.</p>
                    </div>
                    <p className={WARNING}>This log is not redacted. It may contain account names, private paths, connection details or secrets written by mods. Review it and remove private information before sharing.</p>
                  </>
                ) : reviewingLoader && assigned ? (
                  <>
                    <div className="group-surface mt-5">
                      <p className="group-row py-3">Reinstall {confirmation === "experimental" ? "the latest experimental BepInEx build" : "BepInEx be.753"} for <strong className="text-ink">{profileName ?? profileId}</strong>.</p>
                      <p className="group-row py-3">{assigned.name} · {assigned.arch} · {runtimeName(assigned.runtime)}<span className={PATH}>{displayPath(assigned.path)}</span></p>
                    </div>
                    <p className={WARNING}>Stop the game first. This rebuilds the isolated copy immediately. Canceling settings later won’t undo it. The original game is untouched.</p>
                    {confirmation === "experimental" && <p>Experimental builds can break mods that work with the pinned loader.</p>}
                  </>
                ) : section === "Game sources" ? (
                  <>
                    <p className="mb-5">Original game folders are read-only. Each profile runs from a separate copy.</p>
                    <section>
                      <div className="section-heading">
                        <h4>Saved games</h4>
                        <span>{instances.length}</span>
                        <button type="button" className={`${BUTTON} ml-auto`} onClick={() => void inspect("add")}><Plus size={18} aria-hidden="true" />Add source</button>
                      </div>
                      <div className="group-surface p-1.5">
                        {instances.map((instance) => {
                          const inUse = instance.id === profileGameInstanceId;
                          const active = selected?.id === instance.id;
                          return (
                            <div key={instance.id} className={`relative flex items-center gap-1 rounded-[5px] pr-1.5 ${active ? "bg-[#313131] before:absolute before:inset-y-2.5 before:left-0 before:rounded-full before:border-l-[3px] before:border-accent" : "hover:bg-row-hover"}`}>
                              <button type="button" aria-pressed={active} onClick={() => { setSelectedId(instance.id); setNotice(""); setError(""); }}
                                className="ring-focus flex min-w-0 flex-1 items-center gap-3 rounded-[5px] px-2.5 py-2 text-left max-[500px]:gap-2">
                                <GameController size={21} aria-hidden="true" className="shrink-0 text-ink-dim max-[380px]:hidden" />
                                <span className="min-w-0 flex-1">
                                  <span className="flex flex-wrap items-center gap-x-2.5">
                                    <span className="truncate text-[16px] font-semibold text-ink" title={instance.name}>{instance.name || "Unnamed instance"}</span>
                                    {inUse && <span className="text-[13px] text-ink-dim">This profile</span>}
                                  </span>
                                  <span className="block text-[14px] leading-5">{STORE_NAMES[instance.store]} · {instance.arch} · {runtimeName(instance.runtime)} · {instance.build ?? "Build unknown"}</span>
                                </span>
                                {active && <CheckCircle aria-hidden="true" size={20} className="shrink-0 text-ink" />}
                              </button>
                              <button type="button" className={REMOVE} disabled={inUse} title={inUse ? "This profile uses this source. Change its folder instead." : "Forget source"}
                                aria-label={`Remove ${instance.name} from saved games`} onClick={() => {
                                  setSourceDraft(instances.filter((candidate) => candidate.id !== instance.id));
                                  setNotice(`“${instance.name}” will be forgotten on save. No game files will be removed.`);
                                  setError("");
                                }}><TrashSimple size={19} aria-hidden="true" /></button>
                            </div>
                          );
                        })}
                        {!instances.length && <p className="px-2.5 py-3">No games saved. Add the original folder containing Among Us.exe, or run setup below.</p>}
                      </div>
                    </section>
                    {selected && (
                      <section key={selected.id}>
                        <div className="section-heading"><h4 className="max-w-full truncate" title={selected.name}>{selected.name.trim() || "Unnamed instance"}</h4><span>Source details</span></div>
                        <div className="group-surface">
                          <div className={ROW}>
                            <label htmlFor="instance-name" className={LABEL}>Instance name <span className="ml-1 text-[13px] font-normal text-ink-faint">{selected.name.length}/{MAX_INSTANCE_NAME}</span></label>
                            <input id="instance-name" className={`${INPUT} flex-[1_1_13rem] min-[500px]:max-w-[334px]`} value={selected.name} maxLength={MAX_INSTANCE_NAME} aria-label="Instance name"
                              aria-invalid={!!selectedNameError} aria-describedby={selectedNameError ? "instance-name-error" : undefined}
                              onChange={(event) => {
                                const name = event.target.value;
                                setSourceDraft(instances.map((game) => game === selected ? { ...game, name } : game));
                                setError("");
                              }} />
                            {selectedNameError && <p id="instance-name-error" className={`${ERROR} w-full`}>{selectedNameError}</p>}
                          </div>
                          <RuntimeSelect value={selected.runtime} options={selected.runtimeOptions ?? settings.runtimeOptions?.[selected.id]}
                            onChange={(runtime) => {
                              setSourceDraft(instances.map((game) => game === selected ? { ...game, runtime } : game));
                              setError("");
                            }} />
                          <div className={ROW}>
                            <div className="min-w-0 flex-[1_1_15rem]"><p className={LABEL}>Original folder</p><span className={PATH}>{displayPath(selected.path)}</span></div>
                            <div className="ml-auto flex flex-wrap justify-end gap-2">
                              <button type="button" className={BUTTON} onClick={() => void inspect("refresh")}><ArrowsClockwise size={17} aria-hidden="true" />Check original</button>
                              <button type="button" className={BUTTON} onClick={() => void inspect("change")}><FolderOpen size={17} aria-hidden="true" />Change folder</button>
                            </div>
                            {selected.sourceClean === false ? <p className={`${WARNING} w-full`}>Mod files found: {selected.sourceModArtifacts?.join(", ") || "unknown files"}. Repair this copy in the store, then check again.</p>
                              : selected.sourceFingerprint ? <details className="group-disclosure group w-full min-w-0 text-[13px]">
                                <summary tabIndex={0} className={SUMMARY}><CaretRight size={15} aria-hidden="true" className="shrink-0 group-open:rotate-90" />Recorded files and fingerprint</summary>
                                <p className="mt-2">{selected.sourceFileCount?.toLocaleString() ?? "Unknown"} files · {selected.sourceByteCount?.toLocaleString() ?? "Unknown"} bytes</p>
                                <span className={PATH}>{selected.sourceFingerprint}</span>
                              </details> : <p className="w-full text-[13px]">{selected.sourceClean ? "New source record pending. Save changes to record the fingerprint." : "No fingerprint recorded. Check the original and save before building or repairing an instance."}</p>}
                            {selected.store === "msstore" && selected.writable === false && <p className="w-full text-[13px]">This Microsoft Store folder is read-only. The isolated copy needs writable storage.</p>}
                          </div>
                        </div>
                      </section>
                    )}
                    <div className="group-surface">
                      <div className={ROW}>
                        <div className="flex-[1_1_13rem]"><h4 className={LABEL}>Setup assistant</h4><p className="text-[14px]">{dirty ? "Save or discard your edits before running setup." : "Assign a game or change this profile’s mod setup."}</p></div>
                        <button type="button" disabled={dirty} className={BUTTON} onClick={onRunSetup}>Run setup</button>
                      </div>
                    </div>
                  </>
                ) : section === "Lobby defaults" ? (
                  <>
                    <p>Enabled personal mods join lobby profiles on this device when you apply a code. A lobby’s required version takes priority. Saving here does not install anything now.</p>
                    <section>
                      <div className="section-heading"><h4>GitHub mods</h4><span>{personalMods.length}</span></div>
                      <div className="group-surface">
                        <div className="group-row py-3">
                          <label htmlFor="personal-repo" className={LABEL}>GitHub repository or release URL</label>
                          <div className="mt-2 flex flex-wrap justify-end gap-2">
                            <input id="personal-repo" className={`${INPUT} flex-[1_1_12rem]`} maxLength={300} value={personalUrl} placeholder="owner/repository" spellCheck={false}
                              aria-invalid={!!personalError} aria-describedby={personalError ? "personal-error" : undefined}
                              onChange={(event) => { setPersonalUrl(event.target.value); setPersonalError(""); }}
                              onKeyDown={(event) => { if (event.key === "Enter" && !event.nativeEvent.isComposing) { event.preventDefault(); selectPersonal(); } }} />
                            <button type="button" className={BUTTON} disabled={!personalUrl.trim()} onClick={selectPersonal}>Pick version</button>
                          </div>
                          {personalError && <p role="alert" id="personal-error" className={`${ERROR} mt-2`}>{personalError}</p>}
                        </div>
                        {personalMods.map((mod, index) => (
                          <div key={`${mod.repo}/${mod.tag}/${mod.asset}`} className={ROW}>
                            <div className="min-w-0 flex-[1_1_13rem]">
                              <p className={LABEL}>{mod.repo} <TrustBadge trust={trustOf(mod.repo)} compact /></p>
                              <span className={PATH}>{mod.asset}</span>
                            </div>
                            <div className="ml-auto flex min-w-0 max-w-full flex-wrap items-center justify-end gap-2">
                              <button type="button" className={`${BUTTON} min-w-0`} aria-label={`Change ${mod.repo} version`} title={mod.tag}
                                onClick={() => setPicker({ repo: mod.repo, name: mod.name ?? mod.repo, index })}>
                                <span className="max-w-32 truncate font-mono text-[13px]">{mod.tag}</span><CaretDown size={15} aria-hidden="true" className="shrink-0" />
                              </button>
                              <Toggle on={mod.enabled !== false} label={`Include ${mod.name ?? mod.repo} in lobby defaults`} disabled={!!busy}
                                onChange={() => setPersonalDraft(personalMods.map((entry) => entry === mod ? { ...mod, enabled: mod.enabled === false } : entry))} />
                              <button type="button" aria-label={`Remove ${mod.repo} from lobby defaults`} className={REMOVE} onClick={() => setPersonalDraft(personalMods.filter((entry) => entry !== mod))}><TrashSimple size={19} aria-hidden="true" /></button>
                            </div>
                          </div>
                        ))}
                        {!personalMods.length && <p className="group-row py-3 text-[14px]">No personal GitHub mods.</p>}
                      </div>
                    </section>
                    <section>
                      <div className="section-heading">
                        <h4>Local DLLs</h4><span>{localMods.length}</span>
                        <button type="button" className={`${BUTTON} ml-auto`} onClick={() => void addLocal()}><FileCode size={17} aria-hidden="true" />Add local DLL</button>
                      </div>
                      <div className="group-surface">
                        {localMods.map((mod) => (
                          <div key={mod.path} className={ROW}>
                            <div className="min-w-0 flex-[1_1_13rem]"><p className={LABEL}>{mod.name}</p><span className={PATH}>{displayPath(mod.path)}</span></div>
                            <div className="ml-auto flex items-center gap-2">
                              <Toggle on={mod.enabled !== false} label={`Include ${mod.name} in lobby defaults`} disabled={!!busy}
                                onChange={() => setLocalDraft(localMods.map((entry) => entry === mod ? { ...entry, enabled: mod.enabled === false } : entry))} />
                              <button type="button" aria-label={`Remove ${mod.name} from local defaults`} className={REMOVE} onClick={() => setLocalDraft(localMods.filter((entry) => entry !== mod))}><TrashSimple size={19} aria-hidden="true" /></button>
                            </div>
                          </div>
                        ))}
                        {!localMods.length && <p className="group-row py-3 text-[14px]">No local DLLs.</p>}
                      </div>
                      <p className="mt-2 text-[14px]">Local files and paths never enter a shared code.</p>
                    </section>
                    <p className={WARNING}>Mods run code on your computer. Only add releases and DLLs you trust.</p>
                  </>
                ) : section === "GitHub token" ? (
                  <>
                    <p>Optional for authenticated GitHub requests. Most catalog checks do not require a token.</p>
                    <section>
                      <div className="section-heading"><h4>Credentials</h4></div>
                      <div className="group-surface">
                        <div className={ROW}>
                          <div className="min-w-0 flex-[1_1_16rem]">
                            <p className={LABEL}>{settings.hasGithubToken ? "Token saved in your system credential store" : "No token saved"}</p>
                            <p>The saved value is never shown here. It stays out of lobby codes and support snapshots.</p>
                          </div>
                          {tokenIntent === "unchanged" && <div className="ml-auto flex flex-wrap justify-end gap-2">
                            <button type="button" className={BUTTON} onClick={() => setTokenIntent("set")}>{settings.hasGithubToken ? "Replace token" : "Add token"}</button>
                            {settings.hasGithubToken && <button type="button" className={BUTTON} onClick={() => setTokenIntent("clear")}>Clear token</button>}
                          </div>}
                        </div>
                        {tokenIntent !== "unchanged" && <div className={ROW}>
                          {tokenIntent === "clear" ? <p className={WARNING}>Saving will remove the token from this device.</p> : (
                            <label className={`${LABEL} w-full`}>{settings.hasGithubToken ? "Replacement GitHub token" : "New GitHub token"}
                              <input ref={tokenInput} className={`${INPUT} mt-2 block w-full font-mono`} value={token} maxLength={512} type="password" spellCheck={false} autoComplete="new-password" autoCapitalize="none"
                                onChange={(event) => { setToken(event.target.value); setError(""); }} />
                            </label>
                          )}
                          <button type="button" className={`${BUTTON} ml-auto`} onClick={() => { setToken(""); setTokenIntent("unchanged"); setError(""); }}>
                            {settings.hasGithubToken ? "Keep stored token" : "Cancel token entry"}
                          </button>
                        </div>}
                      </div>
                    </section>
                  </>
                ) : section === "Storage" ? (
                  <>
                    <p>Isolated games and source records use this folder. Moving storage also moves the download cache. Profiles and settings stay in app data.</p>
                    <section>
                      <div className="section-heading"><h4>Storage location</h4></div>
                      <div className="group-surface">
                        <div className={ROW}>
                          <div className="min-w-0 flex-[1_1_16rem]">
                            <p className={LABEL}>Active folder</p>
                            <span className={PATH}>{displayPath(settings.activeStoragePath)}</span>
                          </div>
                          <button type="button" className={BUTTON} disabled={sourcesChanged} onClick={() => setMoveOpen(true)}><HardDrives size={18} aria-hidden="true" />Change location</button>
                          {settings.storageWarning && <p role="alert" className={`${WARNING} w-full`}>{actionableError(settings.storageWarning)}</p>}
                        </div>
                        {settings.storagePath && <div className="group-row py-3"><p className={LABEL}>Default location</p><span className={PATH}>{displayPath(settings.defaultStoragePath)}</span></div>}
                      </div>
                      <p className="mt-2 text-[14px]">{sourcesChanged ? "Save or discard game source edits before moving storage." : "Review the destination first. Moving storage takes effect separately from Save changes."}</p>
                    </section>
                  </>
                ) : section === "BepInEx" ? (
                  !assigned ? <p>No game assigned to this profile. Run setup under Game sources first.</p> : (
                    <>
                      <p className="text-ink-dim">{assigned.name} · {assigned.arch} · {runtimeName(assigned.runtime)}<span className={PATH}>{displayPath(assigned.path)}</span></p>
                      {sourcesChanged ? <p className={WARNING}>Save or discard game source changes before checking or reinstalling the loader.</p> : (
                        <>
                          <section>
                            <div className="section-heading"><h4>Loader status</h4></div>
                            <div className="group-surface"><LoaderDetails key={assigned.path} instance={assigned} profileId={profileId} /></div>
                          </section>
                          <section>
                            <div className="section-heading"><h4>Manage loader</h4></div>
                            <div className="group-surface">
                              {profileUsesTou ? <p className="group-row py-3">Town of Us controls this profile’s BepInEx and UnityDoorstop. Change or reinstall the Town of Us release in the profile.</p> : (
                                <div className={ROW}>
                                  <p className={LABEL}>Profile loader</p>
                                  <button type="button" className={BUTTON} onClick={() => requestConfirmation("loader")}><ArrowsClockwise size={18} aria-hidden="true" />Reinstall BepInEx be.753</button>
                                  <details className="group-disclosure group w-full">
                                    <summary tabIndex={0} className={SUMMARY}><CaretRight size={15} aria-hidden="true" className="shrink-0 group-open:rotate-90" />Advanced</summary>
                                    <div className="mt-2 flex justify-end">
                                      <button type="button" className={BUTTON} onClick={() => requestConfirmation("experimental")}>Install latest experimental build</button>
                                    </div>
                                  </details>
                                </div>
                              )}
                            </div>
                          </section>
                        </>
                      )}
                    </>
                  )
                ) : (
                  <>
                    <p>Keep troubleshooting files on this device. Nothing here sends a report. Check each file before sharing it.</p>
                    <div className="group-surface">
                      <div className={ROW}>
                        <div className="flex-[1_1_15rem]">
                          <h4 className={LABEL}>Diagnostic logging</h4>
                          <p>Enable logging, save, then reproduce the problem. The app records command and launch events. Changing this switch resets the current app log on save.</p>
                        </div>
                        <Toggle on={logging} onChange={() => setLoggingDraft(!logging)} disabled={!!busy} label="Diagnostic logging" />
                      </div>
                    </div>
                    <section>
                      <div className="section-heading"><h4>Support files</h4></div>
                      <div className="group-surface">
                        <div className={ROW}>
                          <div className="flex-[1_1_15rem]">
                            <p className={LABEL}>Support folder</p>
                            <p>Opening the folder refreshes the support snapshot. It excludes raw game logs. Review the folder for older files before sharing.</p>
                            {loggingChanged && <p className="mt-1 text-warning">Save or discard the logging change first.</p>}
                          </div>
                          <button type="button" className={BUTTON} disabled={loggingChanged} onClick={() => void run("Opening support folder…", onOpenSupportLogs)}><FolderOpen size={18} aria-hidden="true" />Open logs</button>
                        </div>
                        <div className={ROW}>
                          <div className="flex-[1_1_15rem]">
                            <p className={LABEL}>BepInEx error log</p>
                            <p className="mt-1 text-[14px] text-warning">This copies the active profile’s game log. Known credentials and paths are filtered, but mods can log other private details. Review the file before sharing.</p>
                            {!assigned && <p className="mt-1">Assign a game and launch this profile to create its log.</p>}
                          </div>
                          <button type="button" className={BUTTON} disabled={!assigned} onClick={() => requestConfirmation("export")}><FileArrowDown size={18} aria-hidden="true" />Save error log</button>
                        </div>
                      </div>
                    </section>
                  </>
                )}
              </fieldset>
            </div>
          </div>
          <footer className="mx-7 shrink-0 border-t border-line py-3.5 max-[760px]:mx-4 max-[760px]:py-2 [@media(max-height:735px)]:py-2.5 [@media(max-height:510px)]:py-1.5">
            {error && <p role="alert" tabIndex={0} className={`scroll-region mb-2 max-h-[14dvh] overflow-y-auto ${ERROR}`}>{error}</p>}
            <div className="flex flex-wrap items-center justify-end gap-2">
              <p role="status" className="scroll-region mr-auto flex max-h-[14dvh] flex-[1_1_11rem] items-start gap-2 overflow-y-auto text-[14px] text-ink-muted [overflow-wrap:anywhere] empty:hidden">
                {!busy && notice && !confirmation && <CheckCircle size={18} aria-hidden="true" className="shrink-0 text-ink" />}
                {busy || (!confirmation && (notice || (dirty ? "Unsaved changes" : "No unsaved changes")))}
              </p>
              {confirmation ? (
                <>
                  <button type="button" className={BUTTON} disabled={!!busy} onClick={close}>{confirmation === "discard" ? "Keep editing" : "Back"}</button>
                  {confirmation === "discard" ? <button type="button" className={BUTTON} onClick={onClose}><span className="text-danger">Discard changes</span></button>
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
