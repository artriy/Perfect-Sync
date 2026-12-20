import { invoke } from "@tauri-apps/api/core";

export type SupportLogLevel = "debug" | "info" | "warn" | "error";

let enabled = false;

export function formatSupportError(reason: unknown): string {
  if (reason instanceof TypeError) return "invalid value";
  if (reason instanceof RangeError) return "out of range";
  const status = typeof reason === "string" && reason.match(/\bHTTP (?:status )?(\d{3})\b/i);
  return status ? `HTTP ${status[1]}` : "operation failed";
}

export function recordSupportEvent(level: SupportLogLevel, message: string): void {
  if (!enabled || !("__TAURI_INTERNALS__" in window)) return;
  void invoke<void>("record_support_event", { level, message }).catch((reason: unknown) => {
    console.warn("Could not persist a diagnostic log event:", reason);
  });
}

export function configureSupportLogging(nextEnabled: boolean): void {
  const changed = enabled !== nextEnabled;
  enabled = nextEnabled;
  if (changed && enabled) {
    recordSupportEvent("info", `Webview diagnostic logging attached; userAgent=${navigator.userAgent}`);
  }
}
