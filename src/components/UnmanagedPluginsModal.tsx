import { useRef, useState } from "react";
import { motion, useReducedMotion } from "motion/react";
import { Archive, PlusCircle, Trash, Warning } from "@phosphor-icons/react";
import type { UnmanagedPlugin } from "../lib/types";
import { useModalFocus } from "../lib/useModalFocus";

interface UnmanagedPluginsModalProps {
  open: boolean;
  profileName: string;
  instanceName: string;
  plugins: readonly UnmanagedPlugin[];
  continuation: boolean;
  onCancel: () => void;
  onQuarantine: (paths: readonly string[]) => Promise<boolean>;
  onDelete: (paths: readonly string[]) => Promise<boolean>;
  onImport: (paths: readonly string[]) => Promise<boolean>;
}

type PluginAction = "quarantine" | "delete" | "import";

const number = new Intl.NumberFormat(undefined, { maximumFractionDigits: 1 });

function formatBytes(bytes: number): string {
  if (bytes < 1024) return `${bytes} B`;
  if (bytes < 1024 * 1024) return `${number.format(bytes / 1024)} KB`;
  return `${number.format(bytes / (1024 * 1024))} MB`;
}

export function UnmanagedPluginsModal(props: UnmanagedPluginsModalProps) {
  if (!props.open) return null;
  const scope = JSON.stringify([props.profileName, props.instanceName, props.continuation, props.plugins]);
  return <PluginReview key={scope} {...props} />;
}

function PluginReview({
  profileName,
  instanceName,
  plugins,
  continuation,
  onCancel,
  onQuarantine,
  onDelete,
  onImport,
}: UnmanagedPluginsModalProps) {
  const reduce = useReducedMotion();
  const dialogRef = useRef<HTMLDivElement>(null);
  const [selected, setSelected] = useState(() => new Set(plugins.map((plugin) => plugin.path)));
  const [action, setAction] = useState<PluginAction>("quarantine");
  const [approved, setApproved] = useState(false);
  const [pending, setPending] = useState(false);
  const [error, setError] = useState("");
  const close = () => {
    if (!pending) onCancel();
  };
  useModalFocus(true, dialogRef, close);

  const allSelected = selected.size === plugins.length;
  const canImport = selected.size > 0 && plugins.every((plugin) => !selected.has(plugin.path) || plugin.importable);
  const canApply = selected.size > 0 && !pending && (action === "quarantine" || approved) && (action !== "import" || canImport);
  const changeSelection = (paths: Set<string>) => {
    setSelected(paths);
    setApproved(false);
    setError("");
    if (action === "import" && plugins.some((plugin) => paths.has(plugin.path) && !plugin.importable)) {
      setAction("quarantine");
    }
  };

  const apply = async () => {
    if (!canApply) return;
    setPending(true);
    setError("");
    setApproved(false);
    try {
      const perform = action === "quarantine" ? onQuarantine : action === "import" ? onImport : onDelete;
      await perform([...selected]);
    } catch (reason: unknown) {
      setError(reason instanceof Error ? reason.message : String(reason));
    } finally {
      setPending(false);
    }
  };

  const choices = [
    { id: "quarantine", Icon: Archive, name: "Quarantine", detail: "Keep files in this profile without loading them. They survive profile rebuilds." },
    { id: "import", Icon: PlusCircle, name: "Import", detail: "Enable as local mods. Lobby codes never include these DLLs." },
    { id: "delete", Icon: Trash, name: "Delete", detail: "Permanently remove the selected files from this profile." },
  ] as const;
  const submitLabel = action === "delete" ? "Delete permanently" : action === "import" ? "Import" : "Quarantine";
  const pendingLabel = action === "delete" ? "Deleting…" : action === "import" ? "Importing…" : "Moving files…";

  return (
    <motion.div
      data-modal-exempt
      className="fixed inset-0 z-[100] grid place-items-center bg-[rgba(6,4,18,0.76)] p-4"
      initial={reduce ? false : { opacity: 0 }}
      animate={{ opacity: 1 }}
      transition={{ duration: 0.14 }}
      onMouseDown={(event) => {
        if (event.target === event.currentTarget) close();
      }}
    >
      <div
        ref={dialogRef}
        role="alertdialog"
        aria-modal="true"
        aria-labelledby="unmanaged-plugins-title"
        aria-describedby="unmanaged-plugins-description"
        aria-busy={pending}
        tabIndex={-1}
        className="glass-strong flex max-h-[calc(100dvh-2rem)] w-[680px] max-w-full flex-col overflow-hidden rounded-2xl text-sm text-ink"
      >
        <header className="flex shrink-0 items-start gap-3 border-b border-white/10 px-5 py-4">
          <Warning size={22} weight="fill" className="mt-1 shrink-0 text-[#ffd9a8]" aria-hidden="true" />
          <div className="min-w-0">
            <h2 id="unmanaged-plugins-title" className="text-xl font-semibold">Review extra plugins</h2>
            <p className="mt-0.5 line-clamp-2 text-[13px] text-ink-muted [overflow-wrap:anywhere]" title={`${profileName} · ${instanceName}`}>
              <strong className="font-semibold text-accent">{profileName}</strong> · {instanceName}
            </p>
          </div>
        </header>
        <div className="scroll-region min-h-0 overflow-y-auto px-5 py-3 [overflow-wrap:anywhere]">
          <p id="unmanaged-plugins-description" className="text-ink-muted">
            BepInEx can run these unlisted DLLs in this profile's game copy. Your original game is untouched.
            {continuation && " Review every file to continue."}
          </p>
          {plugins.length > 0 ? (
            <>
              <div className="mt-2 flex items-center justify-between gap-2 text-[13px]">
                <span aria-live="polite">{selected.size} of {plugins.length} selected</span>
                <button
                  type="button"
                  disabled={pending}
                  onClick={() => changeSelection(allSelected ? new Set() : new Set(plugins.map((plugin) => plugin.path)))}
                  className="ring-focus rounded-lg px-2 py-1.5 font-semibold text-accent hover:bg-white/5 disabled:opacity-45"
                >
                  {allSelected ? "Clear all" : "Select all"}
                </button>
              </div>
              <ul className="divide-y divide-white/10 border-y border-white/10" aria-label="Unlisted plugins in this profile">
                {plugins.map((plugin) => (
                  <li key={plugin.path}>
                    <label className="flex cursor-pointer items-center gap-3 px-2 py-2 hover:bg-white/5">
                      <input
                        type="checkbox"
                        checked={selected.has(plugin.path)}
                        disabled={pending}
                        onChange={(event) => {
                          const next = new Set(selected);
                          if (event.target.checked) next.add(plugin.path);
                          else next.delete(plugin.path);
                          changeSelection(next);
                        }}
                        className="ring-focus h-4 w-4 shrink-0 accent-accent"
                      />
                      <span className="min-w-0 flex-1">
                        <bdi className="block font-medium">{plugin.name}</bdi>
                        {plugin.path !== plugin.name && <bdi className="block font-mono text-xs text-ink-muted">{plugin.path}</bdi>}
                      </span>
                      {!plugin.importable && <span className="text-xs text-ink-muted">Can't import</span>}
                      <span className="shrink-0 font-mono text-xs text-ink-muted">{formatBytes(plugin.size)}</span>
                    </label>
                  </li>
                ))}
              </ul>
              <fieldset className="mt-3" disabled={pending || !selected.size}>
                <legend className="mb-1 font-semibold">What should happen to the selected files?</legend>
                {choices.map(({ id, name, detail, Icon }) => (
                  <label key={id} className="flex cursor-pointer items-start gap-2.5 rounded-lg px-2 py-2 hover:bg-white/5">
                    <input
                      type="radio"
                      name="plugin-action"
                      checked={action === id}
                      disabled={id === "import" && !canImport}
                      onChange={() => {
                        setAction(id);
                        setApproved(false);
                        setError("");
                      }}
                      className="ring-focus mt-0.5 h-4 w-4 shrink-0 accent-accent"
                    />
                    <Icon size={17} className={`mt-0.5 shrink-0 ${id === "delete" ? "text-[#ffabab]" : "text-ink-muted"}`} aria-hidden="true" />
                    <span className="w-21 shrink-0 font-semibold">{name}</span>
                    <span className="text-[13px] leading-5 text-ink-muted">
                      {id === "import" && !canImport ? "Select only importable DLLs at the top level of the plugins folder." : detail}
                    </span>
                  </label>
                ))}
              </fieldset>
            </>
          ) : <p role="status" className="py-4">No extra plugins remain.</p>}
        </div>
        <footer className="shrink-0 space-y-3 border-t border-white/10 px-5 py-3.5">
          {action !== "quarantine" && selected.size > 0 && (
            <label className="flex cursor-pointer items-start gap-2.5 text-[13px]">
              <input
                type="checkbox"
                checked={approved}
                disabled={pending}
                onChange={(event) => setApproved(event.target.checked)}
                className="ring-focus mt-0.5 h-4 w-4 shrink-0 accent-accent"
              />
              {action === "delete" ? (
                <span className="text-[#ffabab]">Permanently delete {selected.size} selected {selected.size === 1 ? "file" : "files"}. This cannot be undone.</span>
              ) : "I trust the selected DLLs to run code on this computer."}
            </label>
          )}
          {error && <p role="alert" className="scroll-region max-h-20 overflow-y-auto text-[13px] text-[#ffabab] [overflow-wrap:anywhere]">{error}</p>}
          <div className="flex flex-wrap items-center justify-end gap-2">
            <span className="mr-auto text-[13px] text-ink-muted">{selected.size ? `${selected.size} selected` : "Select a file"}</span>
            <button type="button" data-autofocus disabled={pending} onClick={close} className="ring-focus glass rounded-lg px-4 py-2 disabled:opacity-45">
              Cancel
            </button>
            <button
              type="button"
              disabled={!canApply}
              onClick={() => void apply()}
              className={`ring-focus rounded-lg px-4 py-2 font-semibold text-[#0d0820] disabled:cursor-not-allowed disabled:opacity-45 ${action === "delete" ? "bg-[#ffabab]" : "accent-grad"}`}
            >
              {pending ? pendingLabel : `${submitLabel}${continuation && allSelected ? " & continue" : ""}`}
            </button>
          </div>
        </footer>
      </div>
    </motion.div>
  );
}
