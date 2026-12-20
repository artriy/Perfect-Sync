import { useEffect, useRef, useState } from "react";
import { AnimatePresence, motion, useReducedMotion } from "motion/react";
import { CircleNotch, Clock, DownloadSimple } from "@phosphor-icons/react";
import type { OperationProgress } from "../lib/types";
import { useModalFocus } from "../lib/useModalFocus";

export type OperationScope = "lobby" | "mods" | "release" | "maps" | "setup" | "profile" | "storage" | "launch";

export interface OperationActivity extends OperationProgress {
  id: number;
  scope: OperationScope;
  title: string;
  startedAt: number;
}

interface OperationProgressModalProps {
  activity: OperationActivity | null;
}

const PHASE_LABELS: Record<OperationProgress["phase"], string> = {
  preparing: "Preparing",
  resolving: "Finding releases",
  downloading: "Downloading",
  copying: "Copying files",
  finalizing: "Finishing",
};

function formatBytes(bytes: number): string {
  if (bytes < 1024 * 1024) return `${Math.max(0, Math.round(bytes / 1024))} KB`;
  return `${(bytes / (1024 * 1024)).toFixed(1)} MB`;
}

function formatElapsed(milliseconds: number): string {
  const seconds = Math.max(0, Math.floor(milliseconds / 1000));
  const minutes = Math.floor(seconds / 60);
  return minutes > 0 ? `${minutes}:${String(seconds % 60).padStart(2, "0")}` : `${seconds}s`;
}

export function OperationProgressModal({ activity }: OperationProgressModalProps) {
  const reduce = useReducedMotion();
  const modalRef = useRef<HTMLElement>(null);
  const [now, setNow] = useState(Date.now());
  useModalFocus(activity !== null, modalRef);

  useEffect(() => {
    if (!activity) return;
    setNow(Date.now());
    const timer = window.setInterval(() => setNow(Date.now()), 1000);
    return () => window.clearInterval(timer);
  }, [activity?.id]);

  const bytesReceived = activity?.bytesReceived ?? 0;
  const bytesTotal = activity?.bytesTotal ?? 0;
  const hasByteTotal = bytesTotal > 0;
  const percentage = hasByteTotal
    ? bytesReceived >= bytesTotal
      ? 100
      : Math.max(0, Math.floor((bytesReceived / bytesTotal) * 100))
    : null;

  return (
    <AnimatePresence>
      {activity && (
        <motion.div
          className="fixed inset-0 z-[90] grid grid-cols-1 place-items-center p-4 sm:p-6"
          initial={{ opacity: 0 }}
          animate={{ opacity: 1 }}
          exit={{ opacity: 0 }}
          transition={{ duration: reduce ? 0.01 : 0.2 }}
        >
          <div
            aria-hidden="true"
            className="absolute inset-0 bg-black/60"
          />
          <motion.section
            ref={modalRef}
            role="dialog"
            aria-modal="true"
            aria-labelledby="operation-progress-title"
            aria-describedby="operation-progress-message operation-progress-safety"
            tabIndex={-1}
            initial={reduce ? false : { opacity: 0, y: 8 }}
            animate={{ opacity: 1, y: 0 }}
            exit={reduce ? { opacity: 0 } : { opacity: 0, y: 6 }}
            transition={{ duration: reduce ? 0.01 : 0.18, ease: [0.23, 1, 0.32, 1] }}
            className="panel scroll-region relative max-h-[calc(100dvh-3rem)] w-full max-w-[510px] overflow-y-auto p-6"
          >
            <header className="flex min-w-0 items-center gap-4 border-b border-line pb-4">
              <div className="grid size-10 shrink-0 place-items-center">
                {activity.phase === "downloading" ? (
                  <DownloadSimple size={23} weight="bold" aria-hidden="true" />
                ) : (
                  <CircleNotch size={23} weight="bold" className={reduce ? "" : "animate-spin"} aria-hidden="true" />
                )}
              </div>

              <div className="min-w-0 flex-1">
                <div className="flex min-w-0 flex-wrap items-center justify-between gap-x-3 gap-y-1">
                  <span className="text-[15px] text-ink-dim">{PHASE_LABELS[activity.phase]}</span>
                  <span className="flex shrink-0 items-center gap-1.5 text-[14px] text-ink-muted tabular-nums" aria-label={`${formatElapsed(now - activity.startedAt)} elapsed`}>
                    <Clock size={13} aria-hidden="true" /> {formatElapsed(now - activity.startedAt)}
                  </span>
                </div>
                <h2 id="operation-progress-title" className="mt-1.5 text-[22px] leading-tight font-semibold tracking-[-0.015em] text-ink sm:text-[24px]">
                  {activity.title}
                </h2>
              </div>
            </header>

            <div className="mt-6 min-w-0">
              <p id="operation-progress-message" aria-live="polite" aria-atomic="true" className="mt-1 min-h-6 break-words text-[15px] leading-6 text-ink-dim [overflow-wrap:anywhere]">
                {activity.message}
              </p>

              <div
                className="relative mt-4 h-1.5 overflow-hidden rounded-lg bg-control"
                role="progressbar"
                aria-label={activity.message}
                aria-valuemin={0}
                aria-valuemax={hasByteTotal ? 100 : undefined}
                aria-valuenow={percentage ?? undefined}
                aria-valuetext={percentage === null ? PHASE_LABELS[activity.phase] : `${percentage}% of this transfer`}
              >
                {percentage === null ? (
                  <motion.div
                    aria-hidden="true"
                    className="absolute inset-y-0 w-[42%] bg-accent"
                    initial={{ x: "-110%" }}
                    animate={reduce ? { x: "70%" } : { x: ["-110%", "245%"] }}
                    transition={reduce ? { duration: 0.01 } : { duration: 1.35, repeat: Infinity, ease: [0.65, 0, 0.35, 1] }}
                  />
                ) : (
                  <div
                    aria-hidden="true"
                    className="h-full bg-accent"
                    style={{ width: `${percentage}%` }}
                  />
                )}
              </div>

              <div className="mt-2 flex min-h-5 items-center justify-between gap-4 text-[14px] text-ink-muted tabular-nums">
                {activity.bytesReceived !== undefined ? (
                  <span>
                    {formatBytes(activity.bytesReceived)}{activity.bytesTotal ? ` / ${formatBytes(activity.bytesTotal)}` : " received"}
                  </span>
                ) : (
                  <span />
                )}
                <span>{percentage === null ? "Still working" : `${percentage}%`}</span>
              </div>
            </div>

            <p id="operation-progress-safety" className="mt-5 border-t border-line pt-4 text-[15px] text-ink-muted">
              {activity.scope === "launch" ? "Keep this window open. Check your game store for a sign-in prompt. First launch may take several minutes."
                : activity.scope === "storage" ? "Keep both drives connected until the move finishes."
                : "Keep Perfect Sync open until this operation finishes."}
            </p>
          </motion.section>
        </motion.div>
      )}
    </AnimatePresence>
  );
}
