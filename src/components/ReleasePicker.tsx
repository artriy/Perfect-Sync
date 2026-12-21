import { useEffect, useRef, useState } from "react";
import { runtimeName } from "../lib/gamePath";
import { motion, useReducedMotion } from "motion/react";
import { ArrowRight, FileArrowDown, Warning, X } from "@phosphor-icons/react";
import { listInstallOptions } from "../lib/bridge";
import { touBundleFiles } from "../lib/bundles";
import type { CatalogItem, GameInstall, ModInstallOption, Trust } from "../lib/types";
import { useModalFocus } from "../lib/useModalFocus";
import { TrustBadge } from "./TrustBadge";

interface ReleasePickerProps {
  open: boolean;
  repo: string;
  modName: string;
  trust: Trust;
  busy: boolean;
  profileId: string;
  profileName?: string;
  instance?: GameInstall | null;
  catalog?: CatalogItem[];
  personal?: boolean;
  currentVersion?: string;
  recommendedVersion?: string;
  requestedTag?: string;
  requestedAsset?: string;
  onClose: () => void;
  onPick: (repo: string, tag: string, assetName: string) => void | Promise<void>;
}

function formatSize(bytes: number): string {
  if (bytes <= 0) return "Size unknown";
  if (bytes < 1048576) return `${Math.max(1, Math.round(bytes / 1024))} KiB`;
  return `${(bytes / 1048576).toFixed(1)} MiB`;
}

const trustDescription: Record<Trust, string> = {
  trusted: "The catalog recognizes this repository. It does not authenticate the publisher’s code.",
  community: "This community listing does not authenticate the publisher’s code.",
  flagged: "This repository is unverified. Check the owner, release tag and file name before continuing.",
};

export function ReleasePicker(props: ReleasePickerProps) {
  if (!props.open) return null;
  const { profileId, repo, instance, requestedTag, requestedAsset, personal, currentVersion, trust } = props;
  const key = JSON.stringify([profileId, repo, instance?.path, instance?.arch, instance?.store, instance?.runtime, requestedTag, requestedAsset, personal, currentVersion, trust]);
  return <ReleaseFiles key={key} {...props} />;
}

function ReleaseFiles({
  repo,
  modName,
  trust = "flagged",
  busy,
  profileId,
  profileName,
  instance,
  catalog,
  personal,
  currentVersion,
  recommendedVersion,
  requestedTag,
  requestedAsset,
  onClose,
  onPick,
}: ReleasePickerProps) {
  const reduce = useReducedMotion();
  const modalRef = useRef<HTMLDivElement>(null);
  const confirmationRef = useRef<HTMLDivElement>(null);
  const filesRef = useRef<HTMLDivElement>(null);
  const pickingRef = useRef(false);
  const pinned = !!requestedTag || !!requestedAsset;
  const [recentCount, setRecentCount] = useState<number | null>(null);
  const firstOlder = useRef<HTMLDivElement>(null);
  const limit = pinned || recentCount !== null ? 50 : 10;
  const [attempt, setAttempt] = useState(0);
  const [options, setOptions] = useState<ModInstallOption[]>([]);
  const [loading, setLoading] = useState(true);
  const [loadError, setLoadError] = useState<string | null>(null);
  const [choice, setChoice] = useState<ModInstallOption | null>(null);
  const [picking, setPicking] = useState(false);
  const [pickError, setPickError] = useState<string | null>(null);
  const controlsBusy = busy || picking;
  const close = () => {
    if (!busy && !pickingRef.current) onClose();
  };
  const cancelChoice = () => {
    if (!busy && !pickingRef.current) setChoice(null);
  };
  useModalFocus(true, modalRef, close);
  useModalFocus(!!choice, confirmationRef, cancelChoice);

  useEffect(() => {
    let active = true;
    setLoading(true);
    setLoadError(null);
    void listInstallOptions(repo, profileId, limit)
      .then((files) => {
        if (!active) return;
        setOptions(files.filter((file) =>
          (!requestedTag || file.tag === requestedTag) && (!requestedAsset || file.assetName === requestedAsset),
        ));
      })
      .catch((reason: unknown) => {
        if (active) setLoadError(reason instanceof Error ? reason.message : String(reason));
      })
      .finally(() => {
        if (active) setLoading(false);
      });
    return () => { active = false; };
  }, [repo, profileId, requestedTag, requestedAsset, limit, attempt]);

  useEffect(() => {
    if (!loading && !loadError) firstOlder.current?.scrollIntoView({ block: "start" });
  }, [loading, loadError, options]);

  const confirm = async () => {
    if (!choice || controlsBusy || pickingRef.current) return;
    pickingRef.current = true;
    setPicking(true);
    setPickError(null);
    try {
      await onPick(repo, choice.tag, choice.assetName);
      setChoice(null);
    } catch (reason) {
      setPickError(reason instanceof Error ? reason.message : String(reason));
    } finally {
      pickingRef.current = false;
      setPicking(false);
    }
  };

  const target = personal ? "Personal mods on this device" : profileName || profileId;
  const update = !pinned && recommendedVersion && recommendedVersion !== currentVersion ? recommendedVersion : undefined;
  const recommended = update && options.find((option) => option.tag === update && option.preferred !== false);
  const entry = catalog?.find((item) => item.repo.toLowerCase() === repo.toLowerCase());
  const bundle = choice && repo.toLowerCase() === "au-avengers/tou-mira" && /\.zip$/i.test(choice.assetName)
    ? touBundleFiles(choice.tag) : null;
  const secondary = "ring-focus control min-h-9 px-4 py-2 font-medium disabled:opacity-45";

  return (
    <div className="fixed inset-0 z-50 flex items-center justify-center bg-black/60 p-4" onClick={(event) => {
      if (!choice && event.target === event.currentTarget) close();
    }}>
      <motion.div
        ref={modalRef}
        role="dialog"
        aria-modal="true"
        aria-label={`Choose a release file for ${modName}`}
        tabIndex={-1}
        initial={reduce ? false : { opacity: 0, y: 6 }}
        animate={{ opacity: 1, y: 0 }}
        transition={{ duration: 0.18 }}
        className="panel flex max-h-full w-[740px] min-w-0 max-w-full flex-col overflow-y-auto text-[15px] wrap-anywhere"
      >
        <header className="mx-5 flex shrink-0 items-center gap-3 border-b border-line py-4">
          <FileArrowDown size={24} className="shrink-0" aria-hidden="true" />
          <h2 className="min-w-0 flex-1 text-[23px] leading-tight font-bold">{update ? "Update" : "Choose release for"} <bdi>{modName}</bdi></h2>
          <button type="button" onClick={close} disabled={controlsBusy} aria-label="Close release picker" className="ring-focus grid size-9 shrink-0 place-items-center rounded-md text-ink-dim hover:bg-control hover:text-ink disabled:opacity-45"><X size={22} aria-hidden="true" /></button>
        </header>
        <div ref={filesRef} tabIndex={0} role="region" aria-label="Available release files" className="scroll-region min-h-24 overflow-y-auto px-5 focus-visible:-outline-offset-2 [@media(max-height:440px)]:shrink-0" aria-busy={loading}>
          <div className="space-y-2 py-4">
            <div className="flex flex-wrap items-center justify-between gap-2">
              <strong><bdi>{target}</bdi></strong>
              {instance && <span className="text-sm text-ink-dim">{instance.store} · {instance.arch} · {runtimeName(instance.runtime)}</span>}
            </div>
            <div className="flex flex-wrap items-center gap-x-3 gap-y-1">
              <bdi className="font-mono text-[13px] text-ink-dim">{repo}</bdi>
              <TrustBadge trust={trust} />
            </div>
            <p className={`text-sm ${trust === "flagged" ? "text-warning" : "text-ink-muted"}`}>{trustDescription[trust]}</p>
            {pinned && (
              <p className="text-sm text-ink-dim">
                Requested in link: {requestedTag && <bdi className="font-mono text-ink">{requestedTag}</bdi>}{requestedTag && requestedAsset && " / "}{requestedAsset && <bdi className="font-mono text-ink">{requestedAsset}</bdi>}
              </p>
            )}
            {update && (
              <div className="flex flex-wrap items-center gap-2 text-sm text-ink-dim">
                {currentVersion && <><bdi className="font-mono">{currentVersion}</bdi><ArrowRight size={16} aria-hidden="true" /></>}
                <span>Suggested <bdi className="font-mono text-ink">{update}</bdi></span>
                {!loading && !loadError && !recommended && <span className="text-warning">No automatic file choice for this tag in these releases.</span>}
              </div>
            )}
          </div>
          {loading && <p role="status" className="py-5 text-center text-ink-muted">{limit > 10 ? "Checking up to 50 releases…" : "Finding release files…"}</p>}
          {loadError && (
            <div className="flex flex-wrap items-center justify-end gap-3 border-t border-line py-4">
              <div className="mr-auto min-w-0 flex-1 basis-60">
                <p role="alert" className="text-danger">{options.length ? "Could not load older files" : "Could not load release files"}: {loadError}</p>
                <p className="mt-1 text-sm text-ink-muted">{options.length > 0 && "Previously loaded files are still listed. "}Check your connection and repository access, then retry.</p>
              </div>
              <button type="button" className={secondary} disabled={controlsBusy} onClick={() => { filesRef.current?.focus(); setAttempt((value) => value + 1); }}>Retry</button>
            </div>
          )}
          {!loading && !loadError && !options.length && <p role="status" className="pb-5 text-ink-muted">{pinned ? "The requested release or file was not found for this profile in the last 50 releases. Check the link. No other file was substituted." : "No installable DLL or ZIP files were found for this profile in these releases."}</p>}
          {options.map((file, index) => (
            <div key={`${file.tag}\n${file.assetName}`} ref={index === recentCount ? firstOlder : undefined}>
              {options[index - 1]?.tag !== file.tag && (
                <div className="flex flex-wrap items-center gap-3 border-t border-line pt-3 text-sm">
                  <bdi className="font-mono text-base font-bold">{file.tag}</bdi>
                  {file.tag === currentVersion && <span className="text-ink-muted">{personal ? "Selected tag" : "Installed tag"}</span>}
                  {recommended && file.tag === update && <span className="font-bold">Suggested update</span>}
                </div>
              )}
              <button
                type="button"
                aria-label={`Review ${file.preferred === false ? "unverified file " : ""}${file.assetName}, ${formatSize(file.size)}, from ${repo} release ${file.tag}`}
                disabled={controlsBusy || loading}
                onClick={() => { setPickError(null); setChoice(file); }}
                className="ring-focus group flex w-full min-w-0 items-center gap-4 rounded-md py-3 text-left focus-visible:-outline-offset-2 disabled:opacity-50"
              >
                <span className="min-w-0 flex-1">
                  <bdi className="block font-mono text-sm">{file.assetName}</bdi>
                  <span className="mt-0.5 block text-[13px] text-ink-muted">{formatSize(file.size)}</span>
                  {file.preferred === false && <span className="mt-1 block text-sm text-warning">Unverified file · Not the automatic choice</span>}
                </span>
                <span className="control inline-flex min-h-9 shrink-0 items-center gap-2 px-3 font-semibold group-hover:bg-hover">Review <ArrowRight size={16} aria-hidden="true" /></span>
              </button>
            </div>
          ))}
        </div>
        <footer className="mx-5 flex shrink-0 flex-wrap items-center justify-end gap-2 border-t border-line py-4">
          {limit < 50 && !loadError && !loading && <button type="button" disabled={controlsBusy} onClick={() => { filesRef.current?.focus(); setRecentCount(options.length); }} className="ring-focus mr-auto min-h-9 rounded-md px-2 py-2 font-semibold text-ink-dim hover:bg-control hover:text-ink disabled:opacity-45">Check older releases</button>}
          {recentCount !== null && !loading && !loadError && options.length > 0 && (
            <p role="status" className="mr-auto text-sm text-ink-dim">
              {options.length > recentCount
                ? `Showing ${options.length - recentCount} more compatible ${options.length - recentCount === 1 ? "file" : "files"}.`
                : "No older compatible files for this game."}
            </p>
          )}
          <button type="button" onClick={close} className={secondary} disabled={controlsBusy}>Cancel</button>
        </footer>
      </motion.div>
      {choice && (
        <div className="absolute inset-0 flex items-center justify-center bg-black/60 p-4" onClick={(event) => {
          if (event.target === event.currentTarget) cancelChoice();
        }}>
          <div ref={confirmationRef} role="alertdialog" aria-modal="true" aria-labelledby="asset-confirm-title" aria-describedby="asset-confirm-risk" tabIndex={-1} className="panel flex max-h-full w-[660px] min-w-0 max-w-full flex-col overflow-y-auto text-[15px] wrap-anywhere">
            <h3 id="asset-confirm-title" className="mx-5 shrink-0 border-b border-line py-5 text-[23px] leading-tight font-bold">{personal ? "Choose this personal mod?" : currentVersion ? "Change the installed file?" : "Install this file?"}</h3>
            <div data-autofocus tabIndex={0} role="region" aria-label="File details" className="ring-focus scroll-region min-h-0 overflow-y-auto px-5 pb-4 focus-visible:-outline-offset-2 [@media(max-height:440px)]:shrink-0">
              <dl className="divide-y divide-line [&>div]:flex [&>div]:items-baseline [&>div]:justify-between [&>div]:gap-4 [&>div]:py-2.5 [&_dd]:text-right [&_dt]:shrink-0 [&_dt]:font-semibold">
                <div>
                  <dt>{personal ? "Destination" : "Profile"}</dt>
                  <dd><bdi>{target}</bdi></dd>
                </div>
                <div>
                  <dt>Repository</dt>
                  <dd className="font-mono text-sm text-ink-dim"><bdi>{repo}</bdi></dd>
                </div>
                {currentVersion && (
                  <div>
                    <dt>Current tag</dt>
                    <dd className="font-mono text-sm text-ink-muted"><bdi>{currentVersion}</bdi></dd>
                  </div>
                )}
                <div>
                  <dt>Release tag</dt>
                  <dd className="font-mono text-sm"><bdi>{choice.tag}</bdi></dd>
                </div>
                <div>
                  <dt>File</dt>
                  <dd><bdi className="font-mono text-sm font-bold">{choice.assetName}</bdi> <span className="text-sm text-ink-muted">({formatSize(choice.size)})</span></dd>
                </div>
              </dl>
              {bundle && (
                <section className="border-t border-line pt-3">
                  <h4 className="text-base font-bold">Town of Us files installed together</h4>
                  <ul className="mt-2 grid gap-x-3 gap-y-1 font-mono text-[13px] text-ink-dim sm:grid-cols-2">{bundle.map((file) => <li key={file}>{file}</li>)}</ul>
                  <p className="mt-2 text-sm text-ink-muted">The bundle supplies MiraAPI, Reactor and Mini.RegionInstall instead of loading separate copies.</p>
                </section>
              )}
              {!!entry?.dependencies?.length && <p className="mt-2 text-sm text-ink-dim">Catalog dependencies: {entry.dependencies.map((id) => `${id}${entry.dependencyVersions?.[id] ? ` ${entry.dependencyVersions[id]}` : ""}`).join(", ")}. Dependency files are resolved at install time.</p>}
              {personal && <p className="mt-2 text-ink-dim">This updates the Settings draft only. Save Settings to keep this choice on this device. It is not shared in lobby codes.</p>}
              <div className="mt-3 flex items-start gap-3 border-t border-line pt-3 text-warning">
                <Warning size={20} className="mt-0.5 shrink-0" aria-hidden="true" />
                <p id="asset-confirm-risk">{choice.preferred === false && <strong>This file is unverified and not the automatic choice for this profile. </strong>}{trustDescription[trust]} Mods run code on your computer. Continue only if you trust the source.</p>
              </div>
              {pickError && <p className="mt-3 text-danger" role="alert">{personal ? "Could not choose file" : "Install failed"}: {pickError}</p>}
            </div>
            <footer className="mx-5 flex shrink-0 flex-wrap justify-end gap-2 border-t border-line py-4">
              <button type="button" disabled={controlsBusy} onClick={cancelChoice} className={secondary}>Cancel</button>
              <button type="button" disabled={controlsBusy} onClick={() => void confirm()} className="ring-focus primary min-h-9 px-4 py-2 font-bold disabled:opacity-45">
                {picking ? (personal ? "Choosing…" : "Installing…") : `${personal ? "Choose" : "Install"} this ${choice.preferred === false || trust === "flagged" ? "unverified" : "exact"} file`}
              </button>
            </footer>
          </div>
        </div>
      )}
    </div>
  );
}
