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
    <div className="fixed inset-0 z-50 grid place-items-center bg-black/60 p-5" onClick={(event) => event.target === event.currentTarget && onClose()}>
      <motion.div
        ref={modalRef}
        role="dialog"
        aria-modal="true"
        aria-labelledby="share-title"
        tabIndex={-1}
        initial={reduce ? false : { opacity: 0, y: 6 }}
        animate={{ opacity: 1, y: 0 }}
        transition={{ duration: 0.14 }}
        className="glass-strong flex max-h-[calc(100dvh-2.5rem)] w-[584px] max-w-full min-w-0 flex-col rounded-2xl text-[14px] text-ink"
      >
        <header className="flex shrink-0 items-start gap-3 border-b border-white/10 px-6 py-4">
          <ProfileMark color={profile.crewColor} size={36} />
          <div className="min-w-0 flex-1">
            <p className="text-[13px] font-medium text-ink-muted">Share lobby</p>
            <h2 id="share-title" className="mt-0.5 truncate text-[22px] leading-tight font-semibold" title={profile.name}><span className="sr-only">Share lobby: </span><bdi>{profile.name}</bdi></h2>
          </div>
          <button type="button" onClick={onClose} aria-label="Close share dialog" className="ring-focus -mr-1 grid size-9 shrink-0 place-items-center rounded-lg text-ink-muted hover:bg-white/10 hover:text-ink">
            <X size={18} weight="bold" />
          </button>
        </header>
        {share?.profile !== profile ? (
          <p role="status" className="p-6 text-ink-muted">Creating and checking your lobby code…</p>
        ) : "error" in share ? (
          <>
            <div role="alert" className="scroll-region flex min-h-0 gap-2 overflow-y-auto p-6 text-[#ffacae]">
              <WarningCircle size={19} className="mt-0.5 shrink-0" />
              <div className="min-w-0 wrap-anywhere">
                <p className="font-semibold">Could not create a lobby code</p>
                <p className="mt-1 text-ink-muted">{share.error}</p>
              </div>
            </div>
            <footer className="flex shrink-0 justify-end gap-2 border-t border-white/10 px-6 py-4">
              <button type="button" onClick={onClose} className="ring-focus glass rounded-lg px-4 py-2 font-medium">Cancel</button>
              <button type="button" onClick={() => { setShare(null); setAttempt(attempt + 1); }} className="ring-focus accent-grad rounded-lg px-4 py-2 font-semibold text-[#0d0820]">Try again</button>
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
      <div className="scroll-region min-h-0 overflow-y-auto px-6 py-4">
        <p className="leading-5 text-ink-muted">Friends can review the profile name, shared mods, versions, release files and maps before applying. Personal mods and local DLLs stay on this device.</p>
        <fieldset disabled={copying} className="mt-4">
          <legend className="mb-2 text-[13px] font-semibold">Share as</legend>
          <div className="grid grid-cols-3 gap-1 rounded-xl border border-white/10 bg-black/15 p-1">
            {formatKeys.map((key) => {
              const { label, icon: Icon } = formats[key];
              return (
                <label key={key} className="relative cursor-pointer">
                  <input type="radio" className="peer sr-only" name="share-format" checked={format === key} onChange={() => { setFormat(key); setCopyState("idle"); }} />
                  <span className="flex min-h-9 items-center justify-center gap-2 rounded-lg text-[13px] font-medium text-ink-muted hover:bg-white/5 peer-checked:bg-white/10 peer-checked:text-accent peer-focus-visible:outline-2 peer-focus-visible:outline-accent">
                    <Icon size={16} weight="bold" aria-hidden="true" />{label}
                  </span>
                </label>
              );
            })}
          </div>
        </fieldset>
        <p id="share-hint" className="mt-3 mb-2 text-[13px] text-ink-muted">{selected.hint}</p>
        <textarea
          ref={fieldRef}
          readOnly
          spellCheck={false}
          rows={3}
          value={value}
          onFocus={(event) => event.currentTarget.select()}
          aria-label={`${selected.label} to share`}
          aria-describedby="share-hint"
          className="ring-focus scroll-region block w-full resize-none rounded-lg border border-white/10 bg-black/20 px-3 py-2.5 font-mono text-[13px] leading-5 break-all text-ink"
        />
        <details className="mt-4 border-t border-white/10 pt-3">
          <summary className="ring-focus cursor-pointer rounded text-[13px] font-medium text-ink-muted hover:text-ink">In this code: {items.length} mod{items.length === 1 ? "" : "s"}, {maps.length} map{maps.length === 1 ? "" : "s"}</summary>
          <ul className="mt-2 divide-y divide-white/10 text-[13px] wrap-anywhere">
            {items.map((item) => (
              <li key={item.repo ?? item.name} className="py-2">
                <div className="flex items-baseline gap-3">
                  <bdi className="min-w-0 flex-1">{item.repo ?? item.name}</bdi>
                  <TrustBadge trust={item.trust ?? "flagged"} />
                  <bdi className="max-w-1/3 font-mono text-accent">{item.to}</bdi>
                </div>
                <p className="mt-0.5 font-mono text-[12px] text-ink-muted"><bdi>{item.asset || "No file pinned"}</bdi></p>
              </li>
            ))}
          </ul>
          {maps.length > 0 && <p className="mt-2 text-[13px]">LevelImposter map IDs<span className="mt-1 block font-mono text-[12px] wrap-anywhere whitespace-pre-wrap text-ink-muted">{maps.join("\n")}</span></p>}
        </details>
      </div>
      <footer className="shrink-0 border-t border-white/10 px-6 py-4">
        {copyState === "manual" && <p role="alert" className="mb-3 text-[13px] text-[#ffd9a8]">Clipboard unavailable. Copy the selected text with Ctrl+C or Command+C.</p>}
        <div className="flex flex-wrap items-center justify-end gap-2">
          <span role="status" className="mr-auto text-[13px] text-[#aef3d8]">{copyState === "copied" && `${selected.label} copied`}</span>
          <button type="button" onClick={onClose} className="ring-focus glass rounded-lg px-4 py-2 font-medium">Close</button>
          <button ref={copyRef} type="button" disabled={copying} onClick={() => void copy()} className="ring-focus accent-grad inline-flex items-center gap-2 rounded-lg px-4 py-2 font-semibold text-[#0d0820] disabled:opacity-60">
            {copyState === "copied" ? <Check size={16} weight="bold" /> : <Copy size={16} weight="bold" />}
            {copying ? "Copying…" : `Copy ${format === "discord" ? "Discord link" : selected.label.toLowerCase()}`}
          </button>
        </div>
      </footer>
    </>
  );
}
