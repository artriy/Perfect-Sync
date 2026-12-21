import { useEffect, useRef, useState } from "react";
import { motion, useReducedMotion } from "motion/react";
import { CaretRight, CheckCircle, FolderOpen, GameController, GearSix, HardDrives, WarningCircle } from "@phosphor-icons/react";
import logo from "../../docs/assets/logo-mark.svg";
import { inspectGame, listTouSetupOptions, pickFolder } from "../lib/bridge";
import { touAssetMatches, touBundleFiles } from "../lib/bundles";
import { displayPath } from "../lib/displayPath";
import { gamePathKey, runtimeName } from "../lib/gamePath";
import { RuntimeSelect } from "./RuntimeSelect";
import { useModalFocus } from "../lib/useModalFocus";
import type { GameInstall, ModInstallOption, Runtime, Store } from "../lib/types";

export type SetupSelection =
  | { kind: "bepinex" }
  | { kind: "tou"; tag: string; assetName: string };

interface SetupModalProps {
  open: boolean;
  migrationRequired?: boolean;
  reconfigure?: boolean;
  profileName?: string;
  profileUsesTou?: boolean;
  detected: GameInstall[];
  savedGames: GameInstall[];
  activeStoragePath: string;
  defaultStoragePath: string;
  storageWarning?: string;
  onMoveStorage: (storagePath?: string, pendingGamePath?: string) => Promise<void>;
  onFinish: (
    gamePath?: string,
    arch?: string,
    store?: string,
    runtime?: Runtime,
    selection?: SetupSelection,
  ) => Promise<boolean>;
  onDismiss: () => Promise<void>;
}

const SECONDARY = "ring-focus control inline-flex min-h-9 max-w-full items-center justify-center gap-2 px-3 py-1.5 font-semibold disabled:opacity-50";
const PRIMARY = "ring-focus primary inline-flex min-h-10 max-w-full items-center justify-center gap-2 px-4 py-2 font-bold disabled:opacity-50";
const ERROR = "text-[14px] text-danger [overflow-wrap:anywhere]";
const PATH = "block select-text font-mono text-[13px] leading-5 text-ink-muted [overflow-wrap:anywhere]";
const LABEL = "block text-[16px] leading-6 font-semibold text-ink";
const STORES: Record<Store, string> = {
  steam: "Steam",
  epic: "Epic Games",
  msstore: "Microsoft Store",
  itch: "itch.io",
  manual: "Direct launch",
};
const STEPS = [["Game folder", GameController], ["Mod setup", GearSix], ["Review", CheckCircle]] as const;
type SetupKind = SetupSelection["kind"] | "source";
type ReleaseList = { target: string; options: ModInstallOption[]; error?: string };

function errorMessage(error: unknown) {
  return error instanceof Error ? error.message : String(error);
}

type StorageMoveProps = Pick<SetupModalProps, "activeStoragePath" | "defaultStoragePath" | "onMoveStorage" | "storageWarning"> & {
  onClose: (moved: boolean) => void;
};

export function StorageMoveDialog({
  activeStoragePath, defaultStoragePath, storageWarning, onMoveStorage, onClose,
}: StorageMoveProps) {
  const modalRef = useRef<HTMLDivElement>(null);
  const pending = useRef(false);
  const [busy, setBusy] = useState<"picker" | "move" | null>(null);
  const [target, setTarget] = useState<string | null>(null);
  const [error, setError] = useState("");
  const isDefault = gamePathKey(activeStoragePath) === gamePathKey(defaultStoragePath);
  const unchanged = !!target && gamePathKey(target) === gamePathKey(activeStoragePath);
  const cancel = () => {
    if (!pending.current) onClose(false);
  };
  useModalFocus(true, modalRef, cancel);

  const choose = async () => {
    if (pending.current) return;
    pending.current = true;
    setBusy("picker");
    setError("");
    try {
      const folder = await pickFolder("Choose a Perfect Sync storage folder");
      if (folder) setTarget(folder);
    } catch (reason) {
      setError(`Could not select a folder. ${errorMessage(reason)}`);
    } finally {
      pending.current = false;
      setBusy(null);
    }
  };

  const move = async () => {
    if (pending.current || !target || unchanged) return;
    pending.current = true;
    setBusy("move");
    setError("");
    try {
      await onMoveStorage(gamePathKey(target) === gamePathKey(defaultStoragePath) ? undefined : target);
      if (modalRef.current) onClose(true);
    } catch (reason) {
      setError(`Storage move failed. ${errorMessage(reason)} Keep both copies if the active folder is uncertain.`);
    } finally {
      pending.current = false;
      setBusy(null);
    }
  };

  return (
    <div className="fixed inset-0 z-[62] grid grid-cols-1 place-items-center bg-black/60 p-5 max-[600px]:p-2">
      <div ref={modalRef} role="dialog" aria-modal="true" aria-labelledby="move-title" tabIndex={-1}
        className="panel scroll-region flex max-h-[calc(100dvh-2.5rem)] w-full min-w-0 max-w-[620px] flex-col overflow-y-auto px-6 text-[15px] leading-5.5 max-[600px]:max-h-[calc(100dvh-1rem)] max-[600px]:px-4">
        <h2 id="move-title" className="flex shrink-0 items-center gap-3 border-b border-line py-4 text-[26px] leading-8 font-bold max-[500px]:py-2 max-[500px]:text-[23px]">
          <HardDrives size={25} aria-hidden="true" className="shrink-0" />Move managed storage
        </h2>
        <div className="scroll-region -mx-2 min-h-24! space-y-6 overflow-y-auto px-2 py-4 text-ink-muted">
          <p>Move all isolated game copies, source records and downloaded packages. Profiles and settings stay in app data. <strong className="font-semibold text-ink">This takes effect immediately, even if you cancel later.</strong></p>
          {storageWarning && <p role="alert" className={ERROR}>{storageWarning}</p>}
          <div className="group-surface">
            <div className="group-row py-3">
              <p className={LABEL}>From</p>
              <span className={PATH}>{displayPath(activeStoragePath)}</span>
            </div>
            <div className="group-row py-3">
              <p className={LABEL}>To</p>
              {target ? <span className={PATH}>{displayPath(target)}</span> : <p>Choose an empty folder outside your game and current storage.</p>}
              {unchanged && <p role="alert" className={ERROR}>This is the current folder. Choose a different location.</p>}
              <div className="mt-3 flex flex-wrap justify-end gap-2">
                <button type="button" className={SECONDARY} disabled={!!busy} onClick={() => void choose()}>
                  <FolderOpen size={18} aria-hidden="true" /> {busy === "picker" ? "Choosing…" : "Choose folder"}
                </button>
                {!isDefault && <button type="button" className={SECONDARY} disabled={!!busy} onClick={() => { setError(""); setTarget(defaultStoragePath); }}>Restore default</button>}
              </div>
            </div>
          </div>
          <p className="border-l-2 border-warning pl-3 text-[14px] text-warning">Stop the game first. Keep both drives connected until the move finishes.</p>
        </div>
        {error && <p role="alert" tabIndex={0} className={`${ERROR} scroll-region mb-3 max-h-[16dvh] shrink-0 overflow-y-auto`}>{error}</p>}
        <div className="flex shrink-0 flex-wrap items-center justify-end gap-2 border-t border-line py-4">
          <button type="button" className={SECONDARY} disabled={!!busy} onClick={cancel}>Cancel</button>
          <button type="button" className={PRIMARY} disabled={!!busy || !target || unchanged} onClick={() => void move()}>
            {busy === "move" ? "Moving storage…" : "Move storage now"}
          </button>
        </div>
      </div>
    </div>
  );
}

export function SetupModal(props: SetupModalProps) {
  return props.open ? <SetupSession {...props} /> : null;
}

function SetupSession({
  migrationRequired, reconfigure, profileName, profileUsesTou, detected, savedGames,
  activeStoragePath, defaultStoragePath, storageWarning, onMoveStorage, onFinish, onDismiss,
}: SetupModalProps) {
  const reduce = useReducedMotion();
  const modalRef = useRef<HTMLDivElement>(null);
  const stepRef = useRef<HTMLHeadingElement>(null);
  const pending = useRef(false);
  const [busy, setBusy] = useState<"inspect" | "finish" | "dismiss" | null>(null);
  const [error, setError] = useState("");
  const [step, setStep] = useState(0);
  const [game, setGame] = useState<GameInstall | null>(null);
  const [candidate, setCandidate] = useState<GameInstall | null>(null);
  const [store, setStore] = useState<Store>("manual");
  const [moveOpen, setMoveOpen] = useState(false);
  const [moved, setMoved] = useState(false);
  const [kind, setKind] = useState<SetupKind>(migrationRequired || reconfigure || profileUsesTou ? "source" : "bepinex");
  const [releases, setReleases] = useState<ReleaseList | null>(null);
  const [retry, setRetry] = useState(0);
  const [optionIndex, setOptionIndex] = useState(0);
  const stale = candidate && !detected.some((entry) =>
    gamePathKey(entry.path) === gamePathKey(candidate.path) && entry.arch === candidate.arch &&
    entry.store === candidate.store && entry.runtime === candidate.runtime && entry.build === candidate.build,
  );
  const incompatible = game?.arch === "x86" && game.runtime === "native" && (store === "epic" || store === "msstore");
  const target = game && !stale && kind === "tou" && !incompatible ? `${game.path}\0${game.arch}\0${store}\0${game.runtime}` : "";
  const current = target && releases?.target === target ? releases : null;
  const asset = current?.options[optionIndex];
  const valid = game && !stale && game.sourceClean !== false && (kind !== "tou" || !!asset) && (kind !== "bepinex" || !profileUsesTou);

  const dismiss = async () => {
    if (pending.current || moveOpen) return;
    pending.current = true;
    setBusy("dismiss");
    setError("");
    try {
      await onDismiss();
    } catch (reason) {
      setError(`Could not close setup. ${errorMessage(reason)}`);
    } finally {
      pending.current = false;
      setBusy(null);
    }
  };
  useModalFocus(true, modalRef, () => void dismiss());

  useEffect(() => {
    stepRef.current?.focus();
  }, [step]);

  useEffect(() => {
    if (!target || !game || !game.runtime) return;
    let active = true;
    setReleases(null);
    setOptionIndex(0);
    const runtime = game.runtime;
    listTouSetupOptions(game.arch, store, runtime).then((available) => {
      if (!active) return;
      const options = available.filter((option) => option.tag.trim() && touAssetMatches(option.assetName, game.arch, store, runtime));
      setReleases({ target, options, error: options.length ? undefined : `No compatible release for ${STORES[store]} · ${game.arch} · ${runtimeName(runtime)}.` });
    }).catch((reason: unknown) => {
      if (active) setReleases({ target, options: [], error: `Could not load releases. ${errorMessage(reason)}` });
    });
    return () => { active = false; };
  }, [target, game, store, retry]);

  const inspect = async (candidate?: GameInstall) => {
    if (pending.current) return;
    pending.current = true;
    setBusy("inspect");
    setError("");
    try {
      const path = candidate?.path ?? await pickFolder();
      if (!path || !modalRef.current) return;
      const source = await inspectGame(path);
      if (source.sourceClean === false || source.sourceModArtifacts?.length) {
        throw new Error(`Mod files found${source.sourceModArtifacts?.length ? `: ${source.sourceModArtifacts.slice(0, 4).join(", ")}` : ""}. Verify or repair Among Us in its store, then check again. Perfect Sync won’t remove files from this folder.`);
      }
      if ((source.arch !== "x86" && source.arch !== "x64") || !source.runtime) {
        throw new Error("Could not identify the game architecture or runtime. Choose a supported Windows x86 or x64 copy of Among Us.");
      }
      const pathKey = gamePathKey(source.path);
      const same = game && gamePathKey(game.path) === pathKey && game.arch === source.arch;
      const previous = same ? game.runtime : savedGames.find((entry) => gamePathKey(entry.path) === pathKey)?.runtime;
      setStore(source.store !== "manual" ? source.store : same ? store : candidate?.store ?? "manual");
      setReleases(null);
      setCandidate(candidate ?? null);
      setGame(previous && source.runtimeOptions?.includes(previous) ? { ...source, runtime: previous } : source);
      setStep(1);
    } catch (reason) {
      setError(`Could not use this folder. ${errorMessage(reason)} Choose the original folder containing Among Us.exe.`);
    } finally {
      pending.current = false;
      setBusy(null);
    }
  };

  const finish = async () => {
    if (!game || !valid || pending.current || moveOpen) return;
    const selection: SetupSelection | undefined = kind === "tou" && asset
      ? { kind: "tou", tag: asset.tag, assetName: asset.assetName }
      : kind === "bepinex" ? { kind: "bepinex" } : undefined;
    pending.current = true;
    setBusy("finish");
    setError("");
    try {
      const complete = await onFinish(game.path, game.arch, store, game.runtime, selection);
      if (!complete) setError("Setup stopped. Check the profile before trying again. Changes already saved may remain.");
    } catch (reason) {
      setError(`Setup did not finish. ${errorMessage(reason)} Check the profile before retrying. Earlier changes may have been saved.`);
    } finally {
      pending.current = false;
      setBusy(null);
    }
  };

  const heading = migrationRequired ? "Reconnect your original game" : reconfigure ? "Change profile setup" : "Set up Perfect Sync";
  const sourceOnly = migrationRequired || reconfigure || profileUsesTou ? "Keep current mods" : "Save game only";
  const choices: Array<[SetupKind, string, string]> = [
    ["bepinex", "BepInEx only", profileUsesTou ? "Town of Us controls this loader. Disable it in the profile first." : "Prepare the loader for a friend’s code or add mods later."],
    ["tou", "Town of Us: Mira", incompatible ? `No native x86 package for ${STORES[store]}. Check the store or game folder.` : "Install a complete release with its own loader, plugins and cosmetics."],
    ["source", sourceOnly, "Record this game without downloading a loader or changing mods."],
  ];

  return (
    <>
      <div className="fixed inset-0 z-[55] grid grid-cols-1 grid-rows-1 place-items-center bg-black/60 p-5 max-[1160px]:p-2">
        <motion.div ref={modalRef} role="dialog" aria-modal="true" aria-labelledby="setup-title" tabIndex={-1}
          initial={reduce ? false : { opacity: 0, y: 6 }} animate={{ opacity: 1, y: 0 }} transition={{ duration: reduce ? 0 : 0.18 }}
          className="panel scroll-region grid h-full max-h-[742px] w-full max-w-[1120px] grid-cols-[23.5%_minmax(0,1fr)] grid-rows-[auto_minmax(6rem,1fr)_auto] gap-y-4 overflow-y-auto text-[15px] leading-5.5 max-[760px]:grid-cols-1 max-[760px]:grid-rows-[auto_auto_minmax(6rem,1fr)_auto] max-[760px]:gap-y-3">
          <header className="col-span-full mx-7 flex shrink-0 flex-wrap items-center gap-x-3 gap-y-1 border-b border-line py-4 max-[760px]:mx-4 max-[760px]:py-2 [@media(max-height:510px)]:py-1">
            <img src={logo} alt="" className="size-10 shrink-0" />
            <div className="min-w-0 flex-1">
              <h2 id="setup-title" className="text-[23px] leading-7 font-bold max-[600px]:text-[20px]">{heading}</h2>
              <p className="text-[14px] text-ink-muted">Your original game stays untouched.</p>
            </div>
            <p className="max-w-[42%] truncate text-ink-muted max-[600px]:w-full max-[600px]:max-w-full max-[600px]:pl-13" title={profileName}>
              {profileName ? `Profile: ${profileName}` : "Active profile"}
            </p>
          </header>
          <ol className="scroll-region flex shrink-0 flex-col gap-1.5 overflow-y-auto border-r border-line px-4 text-[18px] text-ink-dim max-[760px]:mx-4 max-[760px]:flex-row max-[760px]:gap-1 max-[760px]:border-r-0 max-[760px]:border-b max-[760px]:px-0 max-[760px]:pb-3 max-[760px]:text-[15px]">
            {STEPS.map(([label, Icon], index) => (
              <li key={label} aria-current={step === index ? "step" : undefined}
                className={`flex min-h-12 items-center gap-2 rounded-[5px] px-3 py-2 max-[760px]:min-h-9 max-[760px]:flex-1 max-[760px]:justify-center max-[760px]:gap-1 max-[760px]:px-1 max-[760px]:text-center ${step === index ? "bg-accent font-bold text-on-accent" : ""}`}>
                {index < step
                  ? <CheckCircle size={21} aria-hidden="true" className="shrink-0 max-[520px]:hidden" />
                  : <Icon size={21} aria-hidden="true" className="shrink-0 max-[520px]:hidden" />}
                {label}
                {step === index && <CaretRight size={17} aria-hidden="true" className="shrink-0 min-[760px]:ml-auto max-[380px]:hidden" />}
              </li>
            ))}
          </ol>
          <div key={step} className="scroll-region overflow-y-auto px-7 pb-1 [overflow-wrap:anywhere] max-[960px]:px-4">
            <h3 ref={stepRef} data-autofocus tabIndex={-1} className="mb-1 text-[26px] leading-8 font-bold outline-none max-[500px]:text-[23px]">
              {step === 0 ? "Where is Among Us installed?" : step === 1 ? "What should this profile use?" : "Check what will change"}
            </h3>
            {step === 0 ? (
              <>
                <p className="text-ink-muted">Choose the original folder containing <span className="font-mono text-[13px] text-ink">Among Us.exe</span>. Mods run in a separate copy for each profile.</p>
                {migrationRequired && <p className="mt-3 border-l-2 border-warning pl-3 text-[14px] text-ink-dim">This upgrade needs a record of the original files before it can build or repair an instance. Keep your profiles and installed mods. Select the same game you used before.</p>}
                <div className="section-heading mt-6"><h4>Detected games</h4><span className="text-ink-muted">{detected.length}</span></div>
                <div className="group-surface">
                  {detected.map((candidate) => (
                    <button type="button" key={candidate.path} disabled={!!busy} onClick={() => void inspect(candidate)}
                      className="group-row ring-focus group flex w-full items-center gap-3 py-3 text-left first:rounded-t-xl last:rounded-b-xl enabled:hover:bg-row-hover disabled:opacity-50">
                      <span className="min-w-0 flex-1">
                        <span className="flex flex-wrap items-baseline gap-x-2">
                          <span className={LABEL}>{STORES[candidate.store]}</span>
                          <span className="text-[14px] text-ink-muted">{candidate.arch} · {candidate.runtime ? runtimeName(candidate.runtime) : "Runtime unchecked"}{candidate.build ? ` · ${candidate.build}` : ""}</span>
                        </span>
                        <span className={PATH}>{displayPath(candidate.path)}</span>
                      </span>
                      <span className="control flex min-h-9 shrink-0 items-center gap-1 px-3 font-semibold group-hover:bg-hover">Select<CaretRight size={16} aria-hidden="true" /></span>
                    </button>
                  ))}
                  {!detected.length && <p className="group-row py-4 text-ink-muted">No game listed yet. Browse to your installation, including the correct bottle or Wine prefix.</p>}
                </div>
                <p className="mt-4 text-[14px] text-ink-muted">The game’s executable determines x86 or x64, not your computer. If the folder already contains mods, verify or repair it in the store first.</p>
              </>
            ) : game && (
              <>
                <div className="group-surface mt-4">
                  <div className="group-row py-3">
                    <p className={LABEL}>{STORES[store]} · {game.arch} · {runtimeName(game.runtime)} · {game.build ? `Build ${game.build}` : "Build unknown"}</p>
                    <span className={PATH}>{displayPath(game.path)}</span>
                    {store === "manual" && <p className="mt-2 text-[14px] text-warning">Direct launch skips store sign-in. Select your store if you bought the game there.</p>}
                    {store === "epic" && <p className="mt-1 text-[14px] text-ink-muted">Uses EpicGamesStarter for Epic sign-in.</p>}
                  </div>
                  {step === 1 && game.runtime && (
                    <RuntimeSelect value={game.runtime} options={game.runtimeOptions} disabled={!!busy} onChange={(runtime) => {
                      setGame({ ...game, runtime });
                      setReleases(null);
                      setError("");
                    }} />
                  )}
                  {step === 1 && game.store === "manual" && (
                    <label className="group-row flex flex-wrap items-center justify-between gap-2 py-3">
                      <span className={LABEL}>Store for this copy</span>
                      <select className="control ring-focus min-h-9 min-w-0 max-w-full px-3 py-1.5 disabled:opacity-50" value={store} disabled={!!busy} onChange={(event) => { setStore(event.target.value as Store); setReleases(null); }}>
                        {Object.entries(STORES).map(([value, label]) => <option className="bg-control" key={value} value={value}>{label}</option>)}
                      </select>
                    </label>
                  )}
                </div>
                <div className="section-heading mt-6"><h4 id="setup-mods">{step === 1 ? "Mod setup" : "Profile changes"}</h4></div>
                {step === 1 ? (
                  <fieldset className="group-surface min-w-0" aria-labelledby="setup-mods" disabled={!!busy}>
                    {choices.map(([value, label, detail]) => {
                      const blocked = (value === "bepinex" && profileUsesTou) || (value === "tou" && incompatible);
                      return (
                        <label key={value} className={`group-row flex items-center justify-between gap-4 py-3 first:rounded-t-xl last:rounded-b-xl ${blocked || busy ? "cursor-not-allowed" : "cursor-pointer hover:bg-row-hover"}`}>
                          <span>
                            <span className={LABEL}>{label}</span>
                            <span className={`block ${blocked ? "text-warning" : "text-ink-muted"}`}>{detail}</span>
                          </span>
                          <input type="radio" name="setup-kind" value={value} checked={value === kind} disabled={blocked}
                            className="ring-focus mr-2 size-5 shrink-0 accent-accent" onChange={() => { setKind(value); setReleases(null); setError(""); }} />
                        </label>
                      );
                    })}
                  </fieldset>
                ) : (
                  <div className="group-surface text-ink-muted">
                    <p className="group-row py-3">Save a read-only record of this game’s path, build, file count, size and fingerprint. Assign this game to <strong className="text-ink">{profileName ?? "the active profile"}</strong>.</p>
                    {kind === "source" && <p className="group-row py-3">No download or rebuild now. Existing mods stay in place. Preparing a new copy may require an internet connection later.</p>}
                    {kind === "bepinex" && <p className="group-row py-3">Prepare this profile’s isolated copy and set up BepInEx for {game.arch}. Existing mods stay in the profile.</p>}
                    {kind === "tou" && asset && (
                      <div className="group-row py-3">
                        <p className={LABEL}>Install Town of Us: Mira {asset.tag}</p>
                        <span className={PATH}>AU-Avengers/TOU-Mira · {asset.assetName}</span>
                        <p className="my-2">This release controls BepInEx, UnityDoorstop, bundled plugins, configuration and cosmetics while enabled. It replaces any previous Town of Us release in this profile.</p>
                        <span className={PATH}>{touBundleFiles(asset.tag).join(" · ")}</span>
                      </div>
                    )}
                  </div>
                )}
                {step === 1 && kind === "tou" && !incompatible && !stale && (
                  <div className="group-disclosure mt-3">
                    {!current ? <p role="status" className="text-ink-muted">Finding compatible releases…</p> : current.error ? (
                      <div role="alert" className={ERROR}>
                        <p>{current.error} Check your connection or save just the game for now.</p>
                        <button type="button" className={`${SECONDARY} mt-2`} onClick={() => { setReleases(null); setRetry((value) => value + 1); }}>Retry releases</button>
                      </div>
                    ) : (
                      <label className="flex flex-wrap items-center justify-between gap-2">
                        <span className={LABEL}>Town of Us release</span>
                        <select value={optionIndex} className="ring-focus control min-h-9 min-w-0 max-w-full flex-[1_1_16rem] truncate px-3 py-2" onChange={(event) => setOptionIndex(Number(event.target.value))}>
                          {current.options.map((option, index) => (
                            <option key={`${option.tag}/${option.assetName}`} value={index} className="bg-control">
                              {option.tag} · {option.size > 0 ? `${(option.size / 1048576).toFixed(1)} MiB` : "Size unknown"} · {option.assetName}
                            </option>
                          ))}
                        </select>
                      </label>
                    )}
                  </div>
                )}
                {step === 2 && (
                  <div className="group-surface mt-6">
                    <div className="group-row flex flex-wrap items-center justify-between gap-3 py-3">
                      <div className="min-w-0 flex-[1_1_16rem]">
                        <p className={LABEL}>Isolated games and source records</p>
                        <span className={PATH}>{displayPath(activeStoragePath)}</span>
                      </div>
                      <button type="button" className={SECONDARY} disabled={!!busy} onClick={() => setMoveOpen(true)}><HardDrives size={18} aria-hidden="true" />Change storage</button>
                      {storageWarning ? <p role="alert" className={`${ERROR} w-full`}>{storageWarning}</p> : moved && <p role="status" className="w-full text-[14px] text-ink-dim">Storage moved. Canceling setup won’t undo this move.</p>}
                    </div>
                  </div>
                )}
              </>
            )}
          </div>
          <footer className="col-span-full mx-7 min-w-0 shrink-0 border-t border-line py-3.5 max-[760px]:mx-4 max-[760px]:py-2 [@media(max-height:510px)]:py-1.5">
            {step > 0 && stale && !busy && <p role="alert" className={`${ERROR} mb-3`}>The detected game changed. Go back to Game folder and choose the original again.</p>}
            {error && <div role="alert" tabIndex={0} className={`scroll-region mb-3 flex max-h-[16dvh] items-start gap-2 overflow-y-auto ${ERROR}`}><WarningCircle size={18} aria-hidden="true" className="shrink-0" />{error}</div>}
            <div className="flex flex-wrap items-center justify-end gap-2">
              <button type="button" className="ring-focus mr-auto rounded-[5px] px-1 py-2 font-semibold text-ink-dim hover:text-ink disabled:opacity-50" disabled={!!busy} onClick={() => void dismiss()}>
                {busy === "dismiss" ? "Closing…" : reconfigure ? "Cancel" : migrationRequired ? "Do this later" : "Skip setup"}
              </button>
              {step > 0 && <button type="button" disabled={!!busy} className={SECONDARY} onClick={() => { setError(""); setStep(step - 1); }}>Back</button>}
              {step === 0 ? (
                <button type="button" className={detected.length ? SECONDARY : PRIMARY} disabled={!!busy} onClick={() => void inspect()}>
                  <FolderOpen size={18} aria-hidden="true" /> {busy === "inspect" ? "Checking game…" : "Browse for game"}
                </button>
              ) : (
                <button type="button" className={PRIMARY} disabled={!!busy || !valid} onClick={() => step === 1 ? setStep(2) : void finish()}>
                  {busy === "finish" ? "Applying setup…" : step === 1 ? "Review setup" : kind === "tou" ? "Install Town of Us" : kind === "source" ? "Save game" : "Set up BepInEx"}
                </button>
              )}
            </div>
          </footer>
        </motion.div>
      </div>
      {moveOpen && <StorageMoveDialog activeStoragePath={activeStoragePath} defaultStoragePath={defaultStoragePath} storageWarning={storageWarning}
        onMoveStorage={(target) => onMoveStorage(target, game?.path ?? candidate?.path)} onClose={(changed) => { setMoveOpen(false); if (changed) setMoved(true); }} />}
    </>
  );
}
