import { useEffect, useRef, useState } from "react";
import { motion, useReducedMotion } from "motion/react";
import { Check, Copy, DiscordLogo, LinkSimple, TextT, WarningCircle, X } from "@phosphor-icons/react";
import { discordShare, encodeLobbyCode, previewCode, webLobbyLink, type Preview } from "../lib/bridge";
import type { Profile } from "../lib/types";
import { useModalFocus } from "../lib/useModalFocus";
import { ProfileMark } from "./ProfileMark";
import { TrustBadge } from "./TrustBadge";

interface ShareModalProps {
  open: boolean;
  profile: Profile;
  onClose: () => void;
}

type ShareState =
  | { profile: Profile; code: string; preview: Preview }
  | { profile: Profile; error: string };

const formats = {
  code: { label: "Code", icon: TextT, hint: "Paste this code into Join lobby in Perfect Sync." },
  link: { label: "Web link", icon: LinkSimple, hint: "Send this link in chat. It opens a page with the lobby code." },
  discord: { label: "Discord", icon: DiscordLogo, hint: "For bots and webhooks. Use Web link for regular Discord messages." },
};

type Format = keyof typeof formats;
const formatKeys = Object.keys(formats) as Format[];

export function ShareModal({ open, profile, onClose }: ShareModalProps) {
  return open ? <ShareDialog key={profile.id} profile={profile} onClose={onClose} /> : null;
}

function ShareDialog({ profile, onClose }: Pick<ShareModalProps, "profile" | "onClose">) {
  const reduce = useReducedMotion();
  const modalRef = useRef<HTMLDivElement>(null);
  const [attempt, setAttempt] = useState(0);
  const [share, setShare] = useState<ShareState | null>(null);
  useModalFocus(true, modalRef, onClose);

  useEffect(() => {
    let current = true;
    async function prepare() {
      try {
        const code = await encodeLobbyCode(profile);
        if (!current) return;
        const preview = await previewCode(code, []);
        if (current) setShare({ profile, code, preview });
      } catch (reason) {
        if (current) setShare({ profile, error: String(reason) });
      }
    }
    void prepare();
    return () => { current = false; };
  }, [profile, attempt]);

  return (
    <div className="fixed inset-0 z-50 grid grid-cols-1 place-items-center bg-black/60 p-4" onClick={(event) => event.target === event.currentTarget && onClose()}>
      <motion.div
        ref={modalRef}
        role="dialog"
        aria-modal="true"
        aria-labelledby="share-title"
        tabIndex={-1}
        initial={reduce ? false : { opacity: 0, y: 6 }}
        animate={{ opacity: 1, y: 0 }}
        transition={{ duration: 0.18 }}
        className="panel flex max-h-[calc(100dvh-2rem)] w-[700px] min-w-0 max-w-full flex-col overflow-y-auto text-[15px] wrap-anywhere"
      >
        <header className="mx-5 flex shrink-0 items-center gap-3 border-b border-line py-4">
          <ProfileMark color={profile.crewColor} size={36} />
          <h2 id="share-title" className="min-w-0 flex-1 text-[23px] leading-tight font-bold">Share lobby: <bdi>{profile.name}</bdi></h2>
          <button type="button" onClick={onClose} aria-label="Close share dialog" className="ring-focus grid size-9 shrink-0 place-items-center rounded-md text-ink-dim hover:bg-control hover:text-ink">
            <X size={22} aria-hidden="true" />
          </button>
        </header>
        {share?.profile !== profile ? (
          <p role="status" className="shrink-0 p-5 text-ink-dim">Creating and checking your lobby code…</p>
        ) : "error" in share ? (
          <>
            <div role="alert" tabIndex={0} className="ring-focus scroll-region flex min-h-24 gap-3 overflow-y-auto p-5 text-danger focus-visible:-outline-offset-2 [@media(max-height:440px)]:shrink-0">
              <WarningCircle size={21} className="mt-0.5 shrink-0" aria-hidden="true" />
              <div className="min-w-0">
                <p className="text-lg leading-tight font-bold">Could not create a lobby code</p>
                <p className="mt-1 text-ink-dim">{share.error}</p>
              </div>
            </div>
            <footer className="mx-5 flex shrink-0 flex-wrap justify-end gap-2 border-t border-line py-4">
              <button type="button" onClick={onClose} className="ring-focus control min-h-9 px-4 py-2 font-medium">Cancel</button>
              <button type="button" onClick={() => { setShare(null); setAttempt(attempt + 1); }} className="ring-focus primary min-h-9 px-4 py-2 font-bold">Try again</button>
            </footer>
          </>
        ) : (
          <ShareFormats code={share.code} preview={share.preview} onClose={onClose} />
        )}
      </motion.div>
    </div>
  );
}

function ShareFormats({ code, preview, onClose }: { code: string; preview: Preview; onClose: () => void }) {
  const [format, setFormat] = useState<Format>("code");
  const [copyState, setCopyState] = useState<"idle" | "copying" | "copied" | "manual">("idle");
  const fieldRef = useRef<HTMLTextAreaElement>(null);
  const copyRef = useRef<HTMLButtonElement>(null);
  const { items, levelImposterMaps: maps } = preview;
  const selected = formats[format];
  const value = format === "code" ? code : format === "link" ? webLobbyLink(preview.name, code) : discordShare(preview.name, code);
  const copying = copyState === "copying";

  useEffect(() => {
    if (copyState === "manual") {
      fieldRef.current?.focus();
      fieldRef.current?.select();
    } else if (copyState === "copied" && document.activeElement === document.body) {
      copyRef.current?.focus();
    }
  }, [copyState]);

  const copy = async () => {
    setCopyState("copying");
    try {
      await navigator.clipboard.writeText(value);
      setCopyState("copied");
    } catch {
      setCopyState("manual");
    }
  };

  return (
    <>
      <div className="scroll-region min-h-24 overflow-y-auto px-5 [@media(max-height:440px)]:shrink-0">
        <p className="border-b border-line py-4 text-ink-dim">Friends can review the profile name, shared mods, versions, release files and maps before applying. Personal mods and local DLLs stay on this device.</p>
        <div className="grid items-center gap-3 py-4 sm:grid-cols-[minmax(0,1fr)_auto]">
          <div>
            <h3 id="share-format-title" className="text-lg leading-tight font-bold">Share as</h3>
            <p id="share-hint" className="mt-1 text-sm text-ink-dim">{selected.hint}</p>
          </div>
          <fieldset disabled={copying} aria-labelledby="share-format-title" className="min-w-0 disabled:opacity-50">
            <div className="segment w-full">
              {formatKeys.map((key) => {
                const { label, icon: Icon } = formats[key];
                return (
                  <label key={key} className="relative flex-1 cursor-pointer">
                    <input type="radio" className="peer sr-only" name="share-format" checked={format === key} onChange={() => { setFormat(key); setCopyState("idle"); }} />
                    <span className="flex min-h-8 items-center justify-center gap-1.5 rounded-sm px-2 text-center whitespace-nowrap text-ink-dim hover:bg-hover peer-checked:bg-ink peer-checked:font-bold peer-checked:text-on-accent peer-focus-visible:outline-2 peer-focus-visible:outline-offset-2 peer-focus-visible:outline-accent sm:min-w-27">
                      <Icon size={17} className="shrink-0 max-sm:hidden" aria-hidden="true" />{label}
                    </span>
                  </label>
                );
              })}
            </div>
          </fieldset>
        </div>
        <textarea
          ref={fieldRef}
          readOnly
          spellCheck={false}
          rows={5}
          value={value}
          onFocus={(event) => event.currentTarget.select()}
          aria-label={`${selected.label} to share`}
          aria-describedby="share-hint"
          className="ring-focus control scroll-region block w-full resize-none p-3 font-mono text-sm leading-5 break-all"
        />
        <details className="mt-4 border-t border-line">
          <summary tabIndex={0} className="ring-focus cursor-pointer rounded-md py-4 text-base font-semibold text-ink-dim hover:text-ink">In this code: {items.length} mod{items.length === 1 ? "" : "s"}, {maps.length} map{maps.length === 1 ? "" : "s"}</summary>
          <ul className="divide-y divide-line">
            {items.map((item) => (
              <li key={item.repo ?? item.name} className="grid gap-x-4 gap-y-1 py-3 sm:grid-cols-[minmax(0,1fr)_minmax(0,1fr)]">
                <div>
                  <div className="flex flex-wrap items-center gap-2">
                    <strong className="text-base"><bdi>{item.name}</bdi></strong>
                    <TrustBadge trust={item.trust ?? "flagged"} />
                  </div>
                  {item.repo && <bdi className="mt-1 block font-mono text-[13px] text-ink-muted">{item.repo}</bdi>}
                </div>
                <div className="font-mono text-sm sm:text-right">
                  <bdi>{item.to}</bdi>
                  <bdi className="mt-1 block text-[13px] text-ink-dim">{item.asset || "No file pinned"}</bdi>
                </div>
              </li>
            ))}
          </ul>
          {maps.length > 0 && <p className="border-t border-line py-3 font-semibold">LevelImposter map IDs<span className="mt-1 block font-mono text-[13px] font-normal whitespace-pre-wrap text-ink-muted">{maps.join("\n")}</span></p>}
        </details>
      </div>
      <footer className="mx-5 shrink-0 border-t border-line py-4">
        {copyState === "manual" && <p role="alert" className="mb-3 text-sm text-warning">Clipboard unavailable. Copy the selected text with Ctrl+C or Command+C.</p>}
        <div className="flex flex-wrap items-center justify-end gap-2">
          <span role="status" className="mr-auto text-sm text-ink-dim empty:hidden">{copyState === "copied" && `${selected.label} copied`}</span>
          <button type="button" onClick={onClose} className="ring-focus control min-h-9 px-4 py-2 font-medium">Close</button>
          <button ref={copyRef} type="button" disabled={copying} onClick={() => void copy()} className="ring-focus primary inline-flex min-h-9 items-center gap-2 px-4 py-2 font-bold disabled:opacity-45">
            {copyState === "copied" ? <Check size={17} weight="bold" aria-hidden="true" /> : <Copy size={17} aria-hidden="true" />}
            {copying ? "Copying…" : `Copy ${format === "discord" ? "Discord link" : selected.label.toLowerCase()}`}
          </button>
        </div>
      </footer>
    </>
  );
}
