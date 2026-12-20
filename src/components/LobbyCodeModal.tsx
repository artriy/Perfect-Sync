import { useEffect, useRef, useState } from "react";
import { motion, useReducedMotion } from "motion/react";
import { ArrowLeft, ArrowRight, LinkSimple, MapTrifold, Play, Warning, X } from "@phosphor-icons/react";
import { extractLobbyCode, previewCode, type Preview } from "../lib/bridge";
import { fileTrust, isTou, isTouProvider, touBundleFiles } from "../lib/bundles";
import { displayPath } from "../lib/displayPath";
import type { ModTag, PersonalLocalMod, PersonalMod, Profile, ProfileMod, Trust } from "../lib/types";
import { useModalFocus } from "../lib/useModalFocus";
import { Pill, primaryTag } from "./Pill";
import { ProfileMark } from "./ProfileMark";
import { TrustBadge } from "./TrustBadge";

interface LobbyCodeModalProps {
  open: boolean;
  initialCode?: string;
  target: string;
  profile: Profile;
  installed: [string, string][];
  trustOf: (id: string) => Trust;
  personalMods: PersonalMod[];
  personalLocalMods?: PersonalLocalMod[];
  busyReason?: string;
  onClose: () => void;
  onApply: (launch: boolean, code: string, mods: readonly { repo?: string }[], confirmed: boolean) => void;
}

type LobbySessionProps = Omit<LobbyCodeModalProps, "open">;

type Submission = { code: string };
type Decoded = { submission: Submission; installed: [string, string][] } & ({ preview: Preview } | { error: string });

const secondaryButton = "ring-focus control inline-flex min-h-9 items-center justify-center gap-2 px-4 py-2 font-medium disabled:cursor-not-allowed disabled:opacity-45";
const primaryButton = "ring-focus primary inline-flex min-h-9 items-center justify-center gap-2 px-4 py-2 font-bold disabled:cursor-not-allowed disabled:opacity-45";
const closeButton = "ring-focus grid size-9 shrink-0 place-items-center rounded-md text-ink-dim hover:bg-control hover:text-ink";
const dialog = "panel flex max-h-[calc(100dvh-2rem)] min-w-0 max-w-full flex-col overflow-y-auto text-[15px] wrap-anywhere";

export function LobbyCodeModal({ open, ...props }: LobbyCodeModalProps) {
  return open ? <LobbySession key={props.initialCode} {...props} /> : null;
}

function LobbySession(props: LobbySessionProps) {
  const { initialCode, installed, onClose } = props;
  const [input, setInput] = useState(initialCode ?? "");
  const [submission, setSubmission] = useState(() => initialCode ? { code: extractLobbyCode(initialCode) ?? initialCode } : null);
  const [decoded, setDecoded] = useState<Decoded | null>(null);
  const [invalid, setInvalid] = useState(false);
  const current = decoded && decoded.submission === submission && decoded.installed === installed ? decoded : null;
  const preview = current && "preview" in current ? current.preview : null;
  const checking = !!submission && !current;
  const error = invalid ? "Paste the whole PERFECT- code, including the four characters after the dot." : current && "error" in current ? current.error : null;

  useEffect(() => {
    if (!submission) return;
    let active = true;
    queueMicrotask(() => {
      if (!active) return;
      previewCode(submission.code, installed).then(
        (preview) => { if (active) setDecoded({ submission, installed, preview }); },
        (reason: unknown) => { if (active) setDecoded({ submission, installed, error: String(reason) }); },
      );
    });
    return () => { active = false; };
  }, [submission, installed]);

  const changeCode = (value: string) => {
    setInput(value);
    setInvalid(false);
    setSubmission(null);
    setDecoded(null);
  };

  const review = () => {
    if (checking) return;
    const extracted = extractLobbyCode(input);
    if (!extracted) {
      setInvalid(true);
      return;
    }
    setInvalid(false);
    setInput(extracted);
    setDecoded(null);
    setSubmission({ code: extracted });
  };

  if (preview && submission) return <LobbyReview {...props} preview={preview} code={submission.code} onBack={() => changeCode(input)} />;
  return (
    <CodeEntry
      value={input}
      onChange={changeCode}
      error={error}
      checking={checking}
      onReview={review}
      onClose={onClose}
    />
  );
}

function CodeEntry({ value, onChange, error, checking, onReview, onClose }: {
  value: string;
  onChange: (value: string) => void;
  error: string | null;
  checking: boolean;
  onReview: () => void;
  onClose: () => void;
}) {
  const modalRef = useRef<HTMLDivElement>(null);
  const inputRef = useRef<HTMLTextAreaElement>(null);
  const reduce = useReducedMotion();
  useModalFocus(true, modalRef, onClose);
  useEffect(() => {
    if (error) inputRef.current?.focus();
  }, [error]);

  return (
    <div className="fixed inset-0 z-50 grid grid-cols-1 place-items-center bg-black/60 p-4" onClick={(event) => event.target === event.currentTarget && onClose()}>
      <motion.div
        ref={modalRef}
        role="dialog"
        aria-modal="true"
        aria-labelledby="lobby-title"
        tabIndex={-1}
        initial={reduce ? false : { opacity: 0, y: 6 }}
        animate={{ opacity: 1, y: 0 }}
        transition={{ duration: 0.18 }}
        className={`${dialog} w-[600px]`}
      >
        <header className="mx-5 flex shrink-0 items-center gap-3 border-b border-line py-4">
          <LinkSimple size={24} className="shrink-0" aria-hidden="true" />
          <h2 id="lobby-title" className="flex-1 text-[23px] leading-tight font-bold">Join a lobby</h2>
          <button type="button" onClick={onClose} aria-label="Close lobby code dialog" className={closeButton}><X size={22} aria-hidden="true" /></button>
        </header>
        <div className="scroll-region min-h-0 overflow-y-auto p-5 [@media(max-height:440px)]:shrink-0">
          <label htmlFor="lobby-code" className="block text-lg leading-tight font-bold">Lobby code or link</label>
          <p id="lobby-hint" className="mt-1 text-ink-dim">Paste what your host sent. You can review every mod before installing.</p>
          <textarea
            id="lobby-code"
            ref={inputRef}
            data-autofocus
            value={value}
            onChange={(event) => onChange(event.target.value)}
            onKeyDown={(event) => {
              if (event.key === "Enter" && !event.shiftKey && !event.nativeEvent.isComposing) {
                event.preventDefault();
                onReview();
              }
            }}
            rows={4}
            spellCheck={false}
            autoCapitalize="off"
            autoComplete="off"
            placeholder="PERFECT-…"
            aria-invalid={!!error}
            aria-describedby={error ? "lobby-hint lobby-error" : "lobby-hint"}
            className="ring-focus control scroll-region mt-4 block w-full resize-none border border-transparent p-3 font-mono text-sm leading-5 break-all placeholder:text-ink-muted aria-invalid:border-danger"
          />
          {error && <p id="lobby-error" role="alert" className="mt-3 text-sm text-danger">{error}</p>}
        </div>
        <footer className="mx-5 flex shrink-0 flex-wrap justify-end gap-2 border-t border-line py-4">
          <button type="button" onClick={onClose} className={secondaryButton}>Cancel</button>
          <button type="button" onClick={onReview} disabled={!value.trim() || checking} className={primaryButton}>
            <span role="status">{checking ? "Reading code…" : error ? "Try again" : "Review lobby"}</span>
            {!checking && <ArrowRight size={16} weight="bold" aria-hidden="true" />}
          </button>
        </footer>
      </motion.div>
    </div>
  );
}

interface LobbyMod {
  name: string;
  repo?: string;
  from?: string;
  version?: string;
  asset?: string;
  tag?: ModTag;
  path?: string;
  source: "code" | "personal" | "local";
  trust: Trust;
}

interface LobbyReviewProps extends LobbySessionProps {
  code: string;
  preview: Preview;
  onBack: () => void;
}

function LobbyReview({ code, preview, target, profile, personalMods, personalLocalMods, trustOf, busyReason, onBack, onClose, onApply }: LobbyReviewProps) {
  const reduce = useReducedMotion();
  const modalRef = useRef<HTMLDivElement>(null);
  const [request, setRequest] = useState<{ launch: boolean; code: string; preview: Preview; scope: string } | null>(null);
  useModalFocus(true, modalRef, onClose);

  const currentMods = new Map<string, ProfileMod>();
  for (const mod of profile.mods) {
    currentMods.set(mod.packageId.toLowerCase(), mod);
    if (mod.repo) currentMods.set(mod.repo.toLowerCase(), mod);
  }
  const shared: LobbyMod[] = preview.items.map((item) => ({
    name: item.name,
    repo: item.repo,
    from: item.from,
    version: item.to,
    asset: item.asset,
    tag: item.tags.length ? primaryTag(item.tags) : undefined,
    trust: item.trust ?? "flagged",
    source: "code",
  }));
  const included = new Set(shared.map((mod) => (mod.repo ?? mod.name).toLowerCase()));
  const bundled = shared.some((mod) => isTou(mod.repo ?? mod.name));
  const pinsProvider = shared.some((mod) => isTouProvider(mod.repo ?? mod.name));
  const skipPersonalBundle = pinsProvider && !bundled && personalMods.some((mod) => mod.enabled !== false && isTou(mod.repo));
  const additions: LobbyMod[] = [];
  for (const mod of personalMods) {
    if (mod.enabled === false) continue;
    const id = mod.repo.toLowerCase();
    if (included.has(id) || (bundled && isTouProvider(id)) || (pinsProvider && isTou(id))) continue;
    included.add(id);
    additions.push({ name: mod.name ?? mod.repo, repo: mod.repo, version: mod.tag, asset: mod.asset, trust: trustOf(mod.repo) === "flagged" ? "flagged" : fileTrust(mod.repo, mod.asset), source: "personal" });
  }
  for (const local of personalLocalMods ?? []) {
    if (local.enabled !== false) additions.push({ name: local.name, path: local.path, source: "local", trust: "flagged" });
  }
  const mods = shared.concat(additions);
  const flagged = mods.filter((mod) => mod.trust === "flagged");
  const blocked = busyReason || (bundled && pinsProvider
    ? "This code pins both Town of Us and a DLL it supplies. Ask the host for a code with one version of each DLL."
    : !target ? "Choose an Among Us installation in Settings before applying this lobby." : "");
  const maps = preview.levelImposterMaps;
  const needsReview = flagged.length > 0 || preview.warnings.length > 0;
  const scope = needsReview ? JSON.stringify([target, profile.id, profile.gameInstanceId, mods]) : "";
  const confirming = request !== null && request.code === code && request.preview === preview && request.scope === scope && !blocked;
  useEffect(() => {
    if (request && !confirming) setRequest(null);
  }, [request, confirming]);

  const apply = (launch: boolean) => {
    if (blocked || request) return;
    if (needsReview) setRequest({ launch, code, preview, scope });
    else onApply(launch, code, mods, false);
  };

  const confirm = () => {
    if (!request || !confirming || !needsReview) return;
    setRequest(null);
    onApply(request.launch, code, mods, true);
  };

  return (
    <div className="fixed inset-0 z-50 grid grid-cols-1 place-items-center bg-black/60 p-4" onClick={(event) => event.target === event.currentTarget && !confirming && onClose()}>
      <motion.div
        ref={modalRef}
        role="dialog"
        aria-modal="true"
        aria-labelledby="lobby-review-title"
        aria-describedby="lobby-impact"
        tabIndex={-1}
        initial={reduce ? false : { opacity: 0, y: 6 }}
        animate={{ opacity: 1, y: 0 }}
        transition={{ duration: 0.18 }}
        className={`${dialog} w-[840px]`}
      >
        <header className="mx-5 flex shrink-0 items-center gap-3 border-b border-line py-4">
          <ProfileMark color="#ffd23f" size={36} />
          <h2 id="lobby-review-title" className="min-w-0 flex-1 text-[23px] leading-tight font-bold">Review lobby: <bdi>{preview.name}</bdi></h2>
          <button type="button" onClick={onClose} aria-label="Close lobby review" className={closeButton}><X size={22} aria-hidden="true" /></button>
        </header>
        <div data-autofocus tabIndex={0} role="region" aria-label="Compare lobby files" className="ring-focus scroll-region min-h-24 overflow-y-auto px-5 focus-visible:-outline-offset-2 [@media(max-height:440px)]:shrink-0">
          <div className="space-y-2 border-b border-line py-4">
            {target && <p className="flex flex-wrap justify-between gap-x-4 gap-y-1"><strong>Lobby profile</strong><bdi className="text-ink-dim">{target}</bdi></p>}
            <p id="lobby-impact" className="text-sm text-ink-dim">Creates a separate profile or updates the previous import of this code for this game. Your original game and other profiles stay unchanged.</p>
            {skipPersonalBundle && <p className="text-sm text-warning">Your personal Town of Us bundle is skipped for this lobby so the host’s exact DLL versions are used.</p>}
            {preview.warnings.map((warning) => <p key={warning} className="text-sm text-warning">{warning}</p>)}
          </div>
          <div className="flex flex-wrap items-center justify-between gap-2 pt-4 pb-2">
            <h3 className="text-lg leading-tight font-bold">Shared mods <span className="ml-1 text-base font-normal text-ink-muted">{shared.length}</span></h3>
            <span className="text-sm text-ink-dim">{maps.length} LevelImposter map{maps.length === 1 ? "" : "s"}</span>
          </div>
          {shared.length || additions.length ? (
            <div className="grid items-center gap-3 border-b border-line pb-2 text-sm text-ink-muted sm:grid-cols-[minmax(0,1.2fr)_minmax(0,1fr)_18px_minmax(0,1fr)]">
              <span className="max-sm:hidden">Mod and GitHub source</span>
              <span>Current: <bdi>{profile.name}</bdi></span>
              <ArrowRight size={16} aria-hidden="true" className="max-sm:hidden" />
              <span className="text-ink-dim max-sm:hidden">Lobby version and file</span>
            </div>
          ) : null}
          {shared.length ? (
            <ul className="divide-y divide-line" aria-label="Shared mods">
              {shared.map((mod) => <ModRow key={mod.repo ?? mod.name} mod={mod} current={currentMods.get((mod.repo ?? mod.name).toLowerCase())} />)}
            </ul>
          ) : <p className="pb-4 text-ink-muted">This code does not request any mods.</p>}
          {additions.length > 0 && (
            <section className="border-t border-line pt-4">
              <h3 className="text-lg leading-tight font-bold">Your additions <span className="ml-1 text-base font-normal text-ink-muted">{additions.length}</span></h3>
              <p className="mt-1 text-sm text-ink-dim">From your lobby defaults in Settings. These mods are not shared.</p>
              <ul className="divide-y divide-line" aria-label="Personal additions">
                {additions.map((mod) => <ModRow key={mod.path ?? mod.repo} mod={mod} current={mod.repo ? currentMods.get(mod.repo.toLowerCase()) : undefined} />)}
              </ul>
            </section>
          )}
          {maps.length > 0 && (
            <details className="border-t border-line py-1">
              <summary tabIndex={0} className="ring-focus cursor-pointer rounded-md py-2 font-semibold text-ink-dim hover:text-ink">
                <MapTrifold size={18} className="mx-1.5 inline" aria-hidden="true" />From LevelImposter · {maps.length} map ID{maps.length === 1 ? "" : "s"}
              </summary>
              <p className="pb-3 font-mono text-[13px] leading-5 whitespace-pre-wrap text-ink-muted">{maps.join("\n")}</p>
            </details>
          )}
          <details className="border-t border-line py-1">
            <summary tabIndex={0} className="ring-focus cursor-pointer rounded-md py-2 font-semibold text-ink-dim hover:text-ink">Lobby code</summary>
            <p className="select-all pb-3 font-mono text-[13px] break-all text-ink-muted">{code}</p>
          </details>
        </div>
        <footer className="mx-5 shrink-0 border-t border-line py-4">
          {blocked ? <p role="status" className="mb-3 text-sm text-warning">{blocked}</p> : flagged.length > 0 && (
            <p className="mb-3 flex items-center gap-2 text-sm text-warning"><Warning size={18} className="shrink-0" aria-hidden="true" />{flagged.length} unverified mod{flagged.length === 1 ? " needs" : "s need"} your approval before installation.</p>
          )}
          <div className="flex flex-wrap items-center gap-2">
            <button type="button" onClick={onBack} className="ring-focus mr-auto inline-flex min-h-9 items-center gap-2 rounded-md px-2 py-2 font-medium text-ink-dim hover:bg-control hover:text-ink"><ArrowLeft size={17} aria-hidden="true" />Edit code</button>
            <div className="ml-auto flex flex-wrap justify-end gap-2">
              <button type="button" disabled={!!blocked} onClick={() => apply(false)} className={secondaryButton}>Apply only</button>
              <button type="button" disabled={!!blocked} onClick={() => apply(true)} className={primaryButton}><Play size={16} weight="fill" aria-hidden="true" />Apply &amp; launch</button>
            </div>
          </div>
        </footer>
      </motion.div>
      {confirming && request && <ApprovalDialog mods={flagged} warnings={preview.warnings} launch={request.launch} name={preview.name} target={target} onCancel={() => setRequest(null)} onConfirm={confirm} />}
    </div>
  );
}

function ModRow({ mod, current }: { mod: LobbyMod; current?: ProfileMod }) {
  const version = mod.from ?? current?.version;
  const differentFile = !!(current?.asset && mod.asset && current.asset !== mod.asset);
  const bundle = mod.repo && isTou(mod.repo) && mod.version ? touBundleFiles(mod.version) : null;
  return (
    <li className="grid grid-cols-[minmax(0,1fr)_18px_minmax(0,1fr)] items-start gap-3 py-4 sm:grid-cols-[minmax(0,1.2fr)_minmax(0,1fr)_18px_minmax(0,1fr)]">
      <div className="min-w-0 max-sm:col-span-full">
        <p className="text-base leading-tight font-bold"><bdi>{mod.name}</bdi></p>
        {mod.repo && <p className="mt-1 font-mono text-[13px] text-ink-muted"><span className="sr-only">GitHub: </span><bdi>{mod.repo}</bdi></p>}
        <div className="mt-1 flex flex-wrap items-center gap-2">
          <TrustBadge trust={mod.trust} />
          {mod.tag && <Pill tag={mod.tag} />}
        </div>
      </div>
      <div className="text-sm text-ink-muted">
        <span className="mb-1 block text-[13px] sm:sr-only">Current profile: </span>
        {mod.path ? "Local file" : version ? (
          <>
            <p className="font-mono"><bdi>{version}</bdi>{current?.enabled === false && <span className="ml-1 font-sans">(off)</span>}</p>
            <p className="mt-1 font-mono text-[13px]"><bdi>{current?.asset || current?.file || "File not recorded"}</bdi></p>
            {current?.asset && current.file && current.file !== current.asset && <p className="mt-1 text-[13px]">DLL: <bdi className="font-mono">{current.file}</bdi></p>}
          </>
        ) : "Not installed"}
      </div>
      <ArrowRight size={18} className="mt-0.5 text-ink-muted" aria-hidden="true" />
      <div className="text-sm">
        <span className="mb-1 block text-[13px] text-ink-dim sm:sr-only">Lobby: </span>
        {mod.path ? (
          <p className="font-mono text-[13px]"><bdi>{displayPath(mod.path)}</bdi></p>
        ) : (
          <>
            <p className="font-mono font-bold"><bdi>{mod.version}</bdi></p>
            <p className="mt-1 font-mono text-[13px]"><bdi>{mod.asset || "No file pinned"}</bdi></p>
            {version && version === mod.version && differentFile && <p className="mt-1 text-[13px] font-medium text-warning">Same version, different file</p>}
          </>
        )}
      </div>
      {bundle && <p className="col-span-full text-sm text-ink-dim">Included in this release: {bundle.join(", ")}</p>}
    </li>
  );
}

function ApprovalDialog({ mods, warnings, launch, name, target, onCancel, onConfirm }: {
  mods: LobbyMod[];
  warnings: string[];
  launch: boolean;
  name: string;
  target: string;
  onCancel: () => void;
  onConfirm: () => void;
}) {
  const ref = useRef<HTMLDivElement>(null);
  const [acknowledged, setAcknowledged] = useState(false);
  useModalFocus(true, ref, onCancel);
  return (
    <div className="absolute inset-0 z-10 grid grid-cols-1 place-items-center bg-black/60 p-4" onClick={(event) => event.target === event.currentTarget && onCancel()}>
      <div ref={ref} role="alertdialog" aria-modal="true" aria-labelledby="lobby-warning-title" aria-describedby="lobby-warning-body" tabIndex={-1} className={`${dialog} w-[660px]`}>
        <header className="mx-5 flex shrink-0 items-center gap-3 border-b border-line py-5">
          <Warning size={24} className="shrink-0 text-warning" aria-hidden="true" />
          <h2 id="lobby-warning-title" className="text-[23px] leading-tight font-bold">Review installation risks</h2>
        </header>
        <div data-autofocus tabIndex={0} role="region" aria-label="Installation risks" className="ring-focus scroll-region min-h-0 overflow-y-auto px-5 focus-visible:-outline-offset-2 [@media(max-height:440px)]:shrink-0">
          <div className="space-y-2 py-4">
            <p className="flex flex-wrap justify-between gap-x-4 gap-y-1"><strong><bdi>{name}</bdi></strong><bdi className="text-ink-dim">{target}</bdi></p>
            <p id="lobby-warning-body" className="text-ink-dim">These files can run code on your computer when the game starts. Only install them if you trust each source and file.</p>
            {warnings.map((warning) => <p key={warning} className="text-warning">{warning} Applying keeps the host’s exact versions.</p>)}
          </div>
          {mods.length > 0 && (
            <ul className="divide-y divide-line border-t border-line">
              {mods.map((mod) => (
                <li key={mod.path ?? mod.repo ?? mod.name} className="space-y-1 py-3">
                  <p className="flex flex-wrap items-center justify-between gap-x-4 gap-y-1">
                    <strong className="text-base"><bdi>{mod.repo ?? mod.name}</bdi></strong>
                    {mod.version && <bdi className="font-mono text-sm">{mod.version}</bdi>}
                  </p>
                  <p className="font-mono text-[13px] text-ink-dim"><bdi>{mod.path ? displayPath(mod.path) : mod.asset || "No file pinned. A release file will be selected at install."}</bdi></p>
                  <p className="text-sm text-warning">{mod.source === "local" ? "Personal DLL · This device" : mod.source === "personal" ? "Personal mod · GitHub" : "Shared mod · GitHub"}</p>
                </li>
              ))}
            </ul>
          )}
          <label className="flex cursor-pointer items-center justify-between gap-4 border-t border-line py-4 font-semibold">
            I trust these files and accept the listed risks.
            <input type="checkbox" className="ring-focus size-5 shrink-0 accent-accent" checked={acknowledged} onChange={(event) => setAcknowledged(event.target.checked)} />
          </label>
        </div>
        <footer className="mx-5 flex shrink-0 flex-wrap justify-end gap-2 border-t border-line py-4">
          <button type="button" onClick={onCancel} className={secondaryButton}>Cancel</button>
          <button type="button" onClick={onConfirm} disabled={!acknowledged} className={primaryButton}>{launch ? "Install & launch" : "Install mods"}</button>
        </footer>
      </div>
    </div>
  );
}
