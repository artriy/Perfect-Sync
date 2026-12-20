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

const secondaryButton = "ring-focus glass inline-flex items-center justify-center gap-2 rounded-lg px-4 py-2 font-medium disabled:cursor-not-allowed disabled:opacity-50";
const primaryButton = "ring-focus accent-grad inline-flex items-center justify-center gap-2 rounded-lg px-4 py-2 font-semibold text-[#0d0820] disabled:cursor-not-allowed disabled:opacity-50";
const closeButton = "ring-focus -mr-1 grid size-9 shrink-0 place-items-center rounded-lg text-ink-muted hover:bg-white/10 hover:text-ink";
const dialog = "glass-strong flex max-h-[calc(100dvh-2.5rem)] max-w-full min-w-0 flex-col rounded-2xl text-[14px] text-ink";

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
    <div className="fixed inset-0 z-50 grid place-items-center bg-black/60 p-5" onClick={(event) => event.target === event.currentTarget && onClose()}>
      <motion.div
        ref={modalRef}
        role="dialog"
        aria-modal="true"
        aria-labelledby="lobby-title"
        tabIndex={-1}
        initial={reduce ? false : { opacity: 0, y: 6 }}
        animate={{ opacity: 1, y: 0 }}
        transition={{ duration: 0.14 }}
        className={`${dialog} w-[552px]`}
      >
        <header className="flex shrink-0 items-center gap-3 px-6 pt-5">
          <LinkSimple size={23} weight="bold" className="text-accent" aria-hidden="true" />
          <h2 id="lobby-title" className="flex-1 text-[22px] font-semibold">Join a lobby</h2>
          <button type="button" onClick={onClose} aria-label="Close lobby code dialog" className={closeButton}><X size={18} weight="bold" /></button>
        </header>
        <div className="scroll-region min-h-0 overflow-y-auto px-6 pt-3 pb-5">
          <label htmlFor="lobby-code" className="block text-[13px] font-semibold">Lobby code or link</label>
          <p id="lobby-hint" className="mt-1 text-[13px] text-ink-muted">Paste what your host sent. You can review every mod before installing.</p>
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
            className="ring-focus scroll-region mt-3 block w-full resize-none rounded-lg border border-white/15 bg-black/20 p-3 font-mono text-[13px] leading-5 break-all text-ink placeholder:text-ink-faint aria-invalid:border-[#ffacae]"
          />
          {error && <p id="lobby-error" role="alert" className="mt-2 text-[13px] wrap-anywhere text-[#ffacae]">{error}</p>}
        </div>
        <footer className="flex shrink-0 flex-wrap justify-end gap-2 border-t border-white/10 px-6 py-4">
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
    <div className="fixed inset-0 z-50 grid place-items-center bg-black/60 p-5" onClick={(event) => event.target === event.currentTarget && !confirming && onClose()}>
      <motion.div
        ref={modalRef}
        role="dialog"
        aria-modal="true"
        aria-labelledby="lobby-review-title"
        aria-describedby="lobby-impact"
        tabIndex={-1}
        initial={reduce ? false : { opacity: 0, y: 6 }}
        animate={{ opacity: 1, y: 0 }}
        transition={{ duration: 0.14 }}
        className={`${dialog} w-[800px]`}
      >
        <header className="shrink-0 border-b border-white/10 px-6 py-4">
          <div className="flex items-center gap-3">
            <ProfileMark color="#ffd23f" size={36} />
            <div className="min-w-0 flex-1">
              <p className="truncate text-[13px] font-medium text-ink-muted" title={target}>Lobby profile{target && ` · ${target}`}</p>
              <h2 id="lobby-review-title" className="truncate text-[22px] leading-tight font-semibold" title={preview.name}><span className="sr-only">Review lobby: </span><bdi>{preview.name}</bdi></h2>
            </div>
            <button type="button" onClick={onClose} aria-label="Close lobby review" className={closeButton}><X size={18} weight="bold" /></button>
          </div>
          <p id="lobby-impact" className="mt-3 text-[13px] leading-5 text-ink-muted">Creates a separate profile or updates the previous import of this code for this game. Your original game and other profiles stay unchanged.</p>
        </header>
        <div data-autofocus tabIndex={0} role="region" aria-label="Compare lobby files" className="ring-focus scroll-region min-h-0 overflow-y-auto px-6 pb-4 focus-visible:-outline-offset-2">
          <div className="flex flex-wrap items-center justify-between gap-2 pt-4 pb-2">
            <h3 className="font-semibold">Shared mods <span className="ml-1 font-mono text-[13px] text-ink-muted">{shared.length}</span></h3>
            <span className="text-[13px] text-ink-muted">{maps.length} LevelImposter map{maps.length === 1 ? "" : "s"}</span>
          </div>
          {skipPersonalBundle && <p className="mb-3 text-[13px] text-[#ffd9a8]">Your personal Town of Us bundle is skipped for this lobby so the host’s exact DLL versions are used.</p>}
          {shared.length || additions.length ? (
            <div className="grid grid-cols-[minmax(0,1.1fr)_minmax(0,1fr)_18px_minmax(0,1fr)] items-center gap-3 border-y border-white/10 py-2 text-[12px] font-medium text-ink-muted">
              <span>Mod and GitHub source</span>
              <span className="truncate" title={profile.name}>Current: <bdi>{profile.name}</bdi></span>
              <ArrowRight size={14} aria-hidden="true" />
              <span className="text-accent">Lobby version and file</span>
            </div>
          ) : null}
          {shared.length ? (
            <ul className="divide-y divide-white/10" aria-label="Shared mods">
              {shared.map((mod) => <ModRow key={mod.repo ?? mod.name} mod={mod} current={currentMods.get((mod.repo ?? mod.name).toLowerCase())} />)}
            </ul>
          ) : <p className="py-2 text-[13px] text-ink-muted">This code does not request any mods.</p>}
          {additions.length > 0 && (
            <section className="mt-2 border-t border-white/10 pt-3">
              <h3 className="font-semibold">Your additions <span className="ml-1 font-mono text-[13px] text-ink-muted">{additions.length}</span></h3>
              <p className="mt-0.5 text-[13px] text-ink-muted">From your lobby defaults in Settings. These mods are not shared.</p>
              <ul className="mt-1 divide-y divide-white/10" aria-label="Personal additions">
                {additions.map((mod) => <ModRow key={mod.path ?? mod.repo} mod={mod} current={mod.repo ? currentMods.get(mod.repo.toLowerCase()) : undefined} />)}
              </ul>
            </section>
          )}
          {maps.length > 0 && (
            <details className="mt-2 border-t border-white/10 pt-3">
              <summary className="ring-focus cursor-pointer rounded text-[13px] font-medium hover:text-accent">
                <MapTrifold size={16} className="mx-1.5 inline" aria-hidden="true" />From LevelImposter · {maps.length} map ID{maps.length === 1 ? "" : "s"}
              </summary>
              <p className="mt-2 font-mono text-[12px] leading-5 wrap-anywhere whitespace-pre-wrap text-ink-muted">{maps.join("\n")}</p>
            </details>
          )}
          <p className="mt-3 truncate font-mono text-[12px] text-ink-faint" title={code}>{code}</p>
        </div>
        <footer className="shrink-0 border-t border-white/10 px-6 py-4">
          {preview.warnings.map((warning) => <p key={warning} className="mb-2 text-[13px] text-[#ffd9a8]">{warning}</p>)}
          {blocked ? <p role="status" className="mb-3 text-[13px] text-[#ffd9a8]">{blocked}</p> : flagged.length > 0 && (
            <p className="mb-3 flex items-center gap-2 text-[13px] text-[#ffd9a8]"><Warning size={17} weight="fill" aria-hidden="true" />{flagged.length} unverified mod{flagged.length === 1 ? " needs" : "s need"} your approval before installation.</p>
          )}
          <div className="flex flex-wrap items-center justify-end gap-2">
            <button type="button" onClick={onBack} className="ring-focus mr-auto inline-flex items-center gap-1.5 rounded-lg py-2 pr-3 text-ink-muted hover:text-ink"><ArrowLeft size={16} weight="bold" />Edit code</button>
            <button type="button" disabled={!!blocked} onClick={() => apply(false)} className={secondaryButton}>Apply only</button>
            <button type="button" disabled={!!blocked} onClick={() => apply(true)} className={primaryButton}><Play size={15} weight="fill" />Apply &amp; launch</button>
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
    <li className="grid grid-cols-[minmax(0,1.1fr)_minmax(0,1fr)_18px_minmax(0,1fr)] items-start gap-x-3 gap-y-1.5 py-3 wrap-anywhere">
      <div className="min-w-0">
        <p className="font-semibold"><bdi>{mod.name}</bdi></p>
        {mod.repo && <p className="mt-0.5 font-mono text-[12px] text-ink-muted"><span className="sr-only">GitHub: </span><bdi>{mod.repo}</bdi></p>}
        <div className="mt-1.5 flex flex-wrap items-center gap-1.5">
          <TrustBadge trust={mod.trust} />
          {mod.tag && <Pill tag={mod.tag} />}
        </div>
      </div>
      <div className="text-[13px] text-ink-muted">
        <span className="sr-only">Current profile: </span>
        {mod.path ? "Local file" : version ? (
          <>
            <p className="font-mono"><bdi>{version}</bdi>{current?.enabled === false && <span className="ml-1 font-sans">(off)</span>}</p>
            <p className="mt-1 font-mono text-[12px]"><bdi>{current?.asset || (current?.source === "file" ? current.file : null) || "File not recorded"}</bdi></p>
          </>
        ) : "Not installed"}
      </div>
      <ArrowRight size={16} weight="bold" className="mt-0.5 text-ink-faint" aria-hidden="true" />
      <div className="text-[13px]">
        <span className="sr-only">Lobby: </span>
        {mod.path ? (
          <p className="font-mono text-[12px]"><bdi>{displayPath(mod.path)}</bdi></p>
        ) : (
          <>
            <p className="font-mono font-semibold text-accent"><bdi>{mod.version}</bdi></p>
            <p className="mt-1 font-mono text-[12px]"><bdi>{mod.asset || "No file pinned"}</bdi></p>
            {version && version === mod.version && differentFile && <p className="mt-1 text-[12px] font-medium text-[#ffd9a8]">Same version, different file</p>}
          </>
        )}
      </div>
      {bundle && <p className="col-span-full text-[12px] text-ink-muted">Included in this release: {bundle.join(", ")}</p>}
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
    <div className="absolute inset-0 z-10 grid place-items-center bg-black/70 p-5" onClick={(event) => event.target === event.currentTarget && onCancel()}>
      <div ref={ref} role="alertdialog" aria-modal="true" aria-labelledby="lobby-warning-title" aria-describedby="lobby-warning-body" tabIndex={-1} className={`${dialog} w-[584px]`}>
        <header className="flex shrink-0 items-center gap-2.5 border-b border-white/10 px-6 py-4">
          <Warning size={22} weight="fill" className="shrink-0 text-[#ffd9a8]" aria-hidden="true" />
          <h2 id="lobby-warning-title" className="text-[20px] font-semibold">Review installation risks</h2>
        </header>
        <div className="scroll-region min-h-0 overflow-y-auto px-6 py-4 wrap-anywhere">
          <p className="font-medium text-accent"><bdi>{name}</bdi> · {target}</p>
          <p id="lobby-warning-body" className="mt-2 leading-5 text-ink-muted">These files can run code on your computer when the game starts. Only install them if you trust each source and file.</p>
          {warnings.map((warning) => <p key={warning} className="mt-3 text-[#ffd9a8]">{warning} Applying keeps the host’s exact versions.</p>)}
          <ul className="my-3 divide-y divide-white/10 border-y border-white/10">
            {mods.map((mod) => (
              <li key={mod.path ?? mod.repo ?? mod.name} className="py-2.5">
                <p className="text-[12px] font-medium text-[#ffd9a8]">{mod.source === "local" ? "Personal DLL · This device" : mod.source === "personal" ? "Personal mod · GitHub" : "Shared mod · GitHub"}</p>
                <p className="mt-0.5 font-semibold"><bdi>{mod.repo ?? mod.name}</bdi>{mod.version && <bdi className="ml-2 font-mono text-[13px] text-accent">{mod.version}</bdi>}</p>
                <p className="mt-0.5 font-mono text-[12px] text-ink-muted"><bdi>{mod.path ? displayPath(mod.path) : mod.asset || "No file pinned. A release file will be selected at install."}</bdi></p>
              </li>
            ))}
          </ul>
          <label className="flex cursor-pointer items-start gap-2.5 py-1 font-medium">
            <input type="checkbox" className="ring-focus mt-0.5 size-4 shrink-0 accent-accent" checked={acknowledged} onChange={(event) => setAcknowledged(event.target.checked)} />
            I trust these files and accept the listed risks.
          </label>
        </div>
        <footer className="flex shrink-0 flex-wrap justify-end gap-2 border-t border-white/10 px-6 py-4">
          <button data-autofocus type="button" onClick={onCancel} className={secondaryButton}>Cancel</button>
          <button type="button" onClick={onConfirm} disabled={!acknowledged} className={primaryButton}>{launch ? "Install & launch" : "Install mods"}</button>
        </footer>
      </div>
    </div>
  );
}
