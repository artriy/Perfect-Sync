import { mockIPC, mockWindows } from "@tauri-apps/api/mocks";
import { emit } from "@tauri-apps/api/event";
import { CATALOG, PROFILES } from "../src/data/mock";

const scenario = new URLSearchParams(location.search).get("fixture");
const profiles = structuredClone(PROFILES);
const [first, second] = profiles;
const game = {
  id: first.gameInstanceId,
  name: "Steam",
  path: "C:/Games/Among Us",
  store: "steam",
  arch: "x86",
  runtime: "native",
  build: first.gameBuild,
  sourceFingerprint: "a".repeat(64),
  sourceFileCount: 25,
  sourceByteCount: 32768,
};
const settings = {
  setupComplete: scenario !== "setup",
  freshSourceSetupComplete: scenario !== "setup",
  gameInstances: scenario === "setup" ? [] : [game, { ...game, name: "Other Steam", id: "other", path: "D:/家/Among Us" }],
  activeProfile: first.id,
  personalMods: [],
  personalLocalMods: [],
  supportLogging: false,
  hasGithubToken: false,
  activeStoragePath: "C:/Storage",
  defaultStoragePath: "C:/Storage",
};
if (scenario === "setup") {
  first.name = "First crew";
  first.mods = [];
  first.gameInstanceId = undefined;
  first.gameBuild = undefined;
}
let maximized = false;
if (scenario === "large") {
  first.name = "Profile for Friday · " + "長い名前".repeat(20);
  game.path = "D:/" + "A long path/".repeat(20) + "Among Us";
  game.name = "Steam · " + "Installation".repeat(18);
  first.mods = Array.from({ length: 500 }, (_, i) => ({
    ...first.mods[1],
    name: `Community plugin ${i} ${"ModName".repeat(17)}`,
    repo: `community/mod${i}`,
    packageId: `community/mod${i}`,
  }));
}
const coldCode = "PERFECT-H4sIAAAAAAAAChXLzQpAQBSA0VfRt56I5d1beAZZTObS1PyIISXvLmd_Hi6kNSQbFWFIc44-rdW258UHxRCzO5DxwTuEfJbDO22K2oj5M1eHwSL0d9E92VC7EHin9wPFmWakXAAAAA.24ba";
const warmCode = "PERFECT-H4sIAAAAAAAACjWNPQvCMBRF_4rcOf3EQTLrUOjuIB2ieZZAXlKSWISS_y6R9gwH7nC4G1bITsApJkgM7uXZuPm0BP82liDAXkfIxwajIeE_KRpNTSLFECXG2kNAQeL2TRScsrW2FlnsxdXM5u4Dt81IK9mBFx8ThSNu676r--pJSSFPAqyWcod2p_rrXHQ55k6HKf8AYgcwOsAAAAA.c0a5";
const link = (code) => `perfectsync://lobby/${code}`;
const calls = [];
const gates = new Map();
let session = "stopped";
let blockedUpdate = false;
let busyAfterDownload = false;
let offeredVersion = "0.1.8";
let extras = scenario === "unmanaged" ? [
  { path: "Custom.dll", name: "Custom.dll", size: 89324, sha256: "1".repeat(64), importable: true },
  { path: "Old/Other.dll", name: "Other.dll", size: 1234, sha256: "2".repeat(64), importable: false },
] : [];
let failedLaunch = false;
let lateProgress;
let checkFailed = scenario === "unknown";
const clone = structuredClone;
const count = (name) => calls.filter(([cmd]) => cmd === name).length;
const holds = (name) => {
  const gate = Promise.withResolvers();
  gates.set(name, gate.promise);
  return gate;
};
const updateCheck = !scenario && holds("check_mod_updates");

mockWindows("main");
mockIPC(async (cmd, args = {}) => {
  calls.push([cmd, args]);
  const profile = profiles.find((p) => p.id === args.profileId);
  const snapshot = cmd === "check_mod_updates" ? clone(profile) : null;
  const status = session;
  const gate = gates.get(cmd);
  if (gate && (cmd !== "check_mod_updates" || profile === first)) {
    gates.delete(cmd);
    await gate;
  }
  switch (cmd) {
    case "plugin:window|is_maximized": return maximized;
    case "plugin:window|toggle_maximize": maximized = !maximized; return;
    case "plugin:window|minimize":
    case "plugin:window|close": return;
    case "plugin:deep-link|get_current": return scenario ? [] : [link(coldCode)];
    case "plugin:updater|check": return { rid: 51, currentVersion: "0.1.7", version: offeredVersion };
    case "plugin:resources|close": return;
    case "check_update_ready":
      if (blockedUpdate) throw new Error("Close managed games before updating.");
      return;
    case "plugin:updater|download":
      if (!busyAfterDownload) throw new Error("Offline during update");
      blockedUpdate = true;
      return 52;
    case "get_settings": return clone(settings);
    case "inspect_game": return { ...game, path: args.gamePath, sourceClean: true, sourceModArtifacts: [], writable: true };
    case "save_settings":
      Object.assign(settings, args.settings);
      return clone(settings);
    case "list_tou_setup_options": return [{ tag: "1.7.3", assetName: "TouMira.v1.7.3-x86-steam-itch.zip", preferred: true, size: 67000000 }];
    case "list_install_options": return [{ tag: "1.7.3", assetName: "TouMira.v1.7.3-x86-steam-itch.zip", preferred: true, size: 67000000 }];
    case "ensure_loader": return null;
    case "loader_status": return { gameFound: true, winhttp: true, current: true, preloader: true, dotnet: true, steamAppid: true, profilePlugins: 0, gamePlugins: 0, runtime: "native", runtimeReady: true, workspaceReady: true };
    case "list_profiles": return clone(profiles);
    case "get_catalog": return clone(CATALOG);
    case "detect_games": return [{ ...game, sourceClean: true, sourceModArtifacts: [], writable: true }];
    case "refresh_catalog":
      if (scenario === "offline") throw new Error("Catalog unavailable (HTTP 403)");
      return CATALOG.length;
    case "list_unmanaged_plugins": return clone(extras);
    case "quarantine_unmanaged_plugins":
    case "delete_unmanaged_plugins": {
      for (const file of args.paths) {
        if (!extras.some((entry) => entry.path === file.path && file.sha256 === entry.sha256)) throw new Error("Approval no longer matches the file");
      }
      extras = extras.filter((entry) => !args.paths.some((file) => file.path === entry.path));
      return clone(extras);
    }
    case "check_mod_updates": return { profile: snapshot, failures: scenario === "offline" ? ["Rate limit (429)"] : [] };
    case "select_active_profile": settings.activeProfile = args.profileId; return;
    case "set_mod_enabled":
      profile.mods.find((m) => m.packageId === args.packageId).enabled = args.enabled;
      return clone(profile);
    case "save_profile": {
      const target = profiles.find((p) => p.id === args.profile.id);
      Object.assign(target, args.profile);
      return clone(target);
    }
    case "game_running":
      if (checkFailed) throw new Error("Session check failed");
      return status;
    case "preview_code": return {
      warnings: [],
      name: "Incoming profile",
      items: [
        { name: "team", repo: "outside/team", asset: "External.dll", to: "v2", action: "install", tags: [], detail: "New mod", trust: "flagged" },
        ...(args.code === warmCode ? [{ name: "LevelImposter", repo: "DigiWorm0/LevelImposter", tags: ["map"], to: "v0.21.2-beta", action: "install", detail: "New mod", trust: "trusted" }] : []),
      ],
      levelimposterMaps: args.code === warmCode ? ["00000000-0000-4000-8000-000000000001"] : [],
    };
    case "apply_lobby_code": throw new Error("Download failed (HTTP 403)");
    case "sync_profile": return null;
    case "launch_profile":
    case "launch_vanilla":
      lateProgress = args.onProgress;
      if (failedLaunch) throw new Error("The wrapper exited before handoff");
      session = "running";
      return null;
    case "stop_game": session = "stopped"; return true;
    default: throw new Error(`Unexpected command: ${cmd}`);
  }
}, { shouldMockEvents: true });

const assert = (condition, message) => {
  if (!condition) throw new Error(message);
};
const frame = () => new Promise(requestAnimationFrame);
async function until(read, message) {
  const expiry = performance.now() + 6000;
  do {
    const value = read();
    if (value) return value;
    await frame();
  } while (performance.now() < expiry);
  throw new Error(`${message}; recent calls: ${calls.slice(-6).map(([cmd]) => cmd).join(", ")}`);
}
const button = (name) => Array.from(document.querySelectorAll("button")).find((node) =>
  !node.closest("[inert]") && node.getClientRects().length && !node.disabled &&
  (node.getAttribute("aria-label") === name || node.textContent.trim() === name));
const click = async (name) => (await until(() => button(name), `No enabled ${name}`)).click();
const select = (profile) => Array.from(document.querySelectorAll('nav[aria-label="Profiles"] button')).find((node) => node.textContent.includes(profile.name));
const active = (profile) => select(profile)?.getAttribute("aria-current") === "page";
const toggle = () => Array.from(document.querySelectorAll('[role="switch"]')).find((node) => node.getAttribute("aria-label")?.includes("Submerged"));
const dismiss = async () => {
  document.activeElement.dispatchEvent(new KeyboardEvent("keydown", { key: "Escape", bubbles: true, cancelable: true }));
  await frame();
};

async function exercise() {
  await until(() => button("Apply only"), "Cold link missing");
  assert(count("preview_code") === 1, "Cold link replayed");
  await click("Apply only");
  const consent = await until(() => document.querySelector('[role="alertdialog"]'), "Missing approval");
  assert(!button("Install mods") && !count("apply_lobby_code"), "Unapproved install");
  await dismiss();
  await until(() => !consent.isConnected && button("Apply only"), "Escape dismissed both dialogs");
  await click("Close lobby review");
  await until(() => !document.querySelector('[role="dialog"]'), "Preview did not close");
  await emit("deep-link://new-url", [link(warmCode), link(coldCode)]);
  await frame();
  assert(!document.querySelector('[role="dialog"]'), "Ambiguous links silently selected a code");
  await click("Remove Submerged");
  const removing = await until(() => document.querySelector('[role="alertdialog"]'), "Missing removal prompt");
  await emit("deep-link://new-url", [link(warmCode), link(warmCode)]);
  await frame();
  await frame();
  assert(removing.contains(document.activeElement) && !removing.closest("[inert]") && count("preview_code") === 1, "Pending removal lost focus to a link");
  await dismiss();
  await until(() => document.body.innerText.includes("1 LevelImposter map"), "Map missing from warm link");
  await click("Apply only");
  const approve = await until(() => document.querySelector('[role="alertdialog"] input'), "Warm link missing approval");
  approve.click();
  await click("Install mods");
  await until(() => count("apply_lobby_code"), "Approved lobby was not submitted");
  const [, submitted] = calls.find(([cmd]) => cmd === "apply_lobby_code");
  assert(submitted.confirmed && submitted.code === warmCode && submitted.gameInstanceId === game.id, "Approval changed target");
  await until(() => document.body.innerText.includes("403"), "Missing failure feedback");
  assert(!document.body.innerText.includes("quota exhausted"), "Denial mislabeled as quota");
  if (button("Close lobby review")) await click("Close lobby review");
  await until(() => !select(second)?.disabled && !document.querySelector('[role="dialog"]'), "Failed lobby trapped input");
  const selectGate = holds("select_active_profile");
  select(second).click();
  await until(() => active(second) && !gates.has("select_active_profile"), "Selection did not update");
  select(first).click();
  await until(() => active(first), "Latest intent did not win");
  selectGate.reject(new Error("Disk unavailable"));
  await until(() => button("Settings"), "Selection did not settle");
  assert(settings.activeProfile === first.id && active(first), "Delayed failure replaced current selection");
  const picker = document.querySelector('select[aria-label="Original Among Us source for this profile"]');
  const assign = (id) => {
    assert(!picker.disabled, "Pending source assignment blocked a newer selection");
    picker.value = id;
    picker.dispatchEvent(new Event("change", { bubbles: true }));
  };
  const write = holds("save_profile");
  assign("other");
  await until(() => !gates.has("save_profile") && picker.value === "other", "Source assignment was not submitted");
  assign(game.id);
  write.resolve();
  await until(() => count("save_profile") === 2 && !picker.disabled && button("Settings"), "Source selection did not settle");
  assert(picker.value === game.id && first.gameInstanceId === game.id, "Late source assignment replaced the latest choice");
  const denied = holds("save_profile");
  assign("other");
  await until(() => !gates.has("save_profile"), "Missing source save");
  denied.reject(new Error("Source offline"));
  await until(() => picker.value === game.id && button("Settings"), "Source failure did not restore the saved choice");
  const toggleGate = holds("set_mod_enabled");
  await until(() => toggle() && !toggle().disabled, "Missing toggle");
  toggle().click();
  await until(() => !gates.has("set_mod_enabled") && toggle().ariaChecked === "false", "First toggle not reflected");
  toggle().click();
  await until(() => toggle().ariaChecked === "true", "New toggle intent blocked");
  toggleGate.resolve();
  await until(() => count("set_mod_enabled") === 2 && button("Settings"), "Toggle persistence did not finish");
  assert(first.mods[1].enabled && toggle().ariaChecked === "true", "Toggle diverged from disk");
  toggle().click();
  await until(() => !first.mods[1].enabled && button("Settings"), "Disable not persisted");
  updateCheck.resolve();
  await frame();
  await frame();
  assert(toggle().ariaChecked === "false", "Stale update check undid a toggle");
  const failure = holds("set_mod_enabled");
  toggle().click();
  await until(() => !gates.has("set_mod_enabled"), "Pending toggle not submitted");
  failure.reject(new Error("Read-only disk"));
  await until(() => toggle().ariaChecked === "false" && button("Settings"), "Failed change not rolled back");
  await click("Settings");
  await click("Close settings");
  await until(() => button("Settings"), "Settings did not close");
  assert(!count("save_settings"), "Cancel persisted edits");
  await click("Maximize");
  await click("Restore");
  await click("Minimize");
  await click("Close");
  assert(!maximized && count("plugin:window|minimize") === 1 && count("plugin:window|close") === 1, "Incorrect window command");
  extras = [{ path: "Local.dll", name: "Local.dll", size: 128, sha256: "8".repeat(64), importable: true }];
  for (const action of [`Launch ${first.name}`, "Play vanilla"]) {
    await click(action);
    await until(() => document.querySelector('[role="alertdialog"]'), `${action} skipped plugin review`);
    await dismiss();
    await until(() => button(action) && document.activeElement !== document.body && !document.querySelector('[role="alertdialog"]'), `${action} lost keyboard focus on cancel`);
    assert(!count("launch_vanilla") && !count("launch_profile"), "Canceled review launched a game");
  }
  extras = [];
  failedLaunch = true;
  await click("Play vanilla");
  await until(() => count("launch_vanilla") && button("Play vanilla"), "Failed launch prevented retry");
  await until(() => !document.querySelector('[role="dialog"]') && document.activeElement !== document.body, "Launch failure lost keyboard focus");
  failedLaunch = false;
  await click("Play vanilla");
  await click(`Stop ${first.name}`);
  await until(() => button("Play vanilla") && session === "stopped", "Scoped Stop did not settle");
  assert(calls.find(([cmd]) => cmd === "stop_game")[1].profileId === first.id, "Stop targeted another profile");
  lateProgress.onmessage({ phase: "preparing", message: "Late stale progress" });
  await frame();
  assert(!document.body.innerText.includes("Late stale progress"), "Late progress reopened a dialog");
  checkFailed = true;
  await until(() => button("Check again"), "Unknown session displayed as stopped");
  checkFailed = false;
  await click("Check again");
  await until(() => button("Play vanilla"), "Failed session check did not recover");
  const bridge = await import("../src/lib/bridge");
  blockedUpdate = true;
  const busy = await bridge.installUpdate("0.1.8").then(() => "", String);
  assert(busy.includes("Close managed") && !count("plugin:updater|download"), "Busy session allowed update");
  blockedUpdate = false;
  await bridge.checkUpdate();
  const offline = await bridge.installUpdate("0.1.8").then(() => "", String);
  assert(offline.includes("Offline during update") && !count("plugin:updater|install") && !count("plugin:process|restart"), "Failed update could restart");
  busyAfterDownload = true;
  await bridge.checkUpdate();
  const startedDuringDownload = await bridge.installUpdate("0.1.8").then(() => "", String);
  assert(startedDuringDownload.includes("Close managed") && !count("plugin:updater|install") && !count("plugin:process|restart"), "Update installed after a game started");
  blockedUpdate = false;
  busyAfterDownload = false;
  await bridge.checkUpdate();
  await click("Install 0.1.8 & restart");
  await until(() => button("Check again") && document.body.innerText.includes("Offline during update"), "Offline update had no recovery action");
  const attempted = count("plugin:updater|download");
  offeredVersion = "0.1.9";
  await click("Check again");
  await until(() => button("Install 0.1.9 & restart"), "Changed update was not offered for fresh approval");
  assert(!button("Install 0.1.8 & restart") && count("plugin:updater|download") === attempted, "Recheck downloaded an unapproved release");
  await click("Install 0.1.9 & restart");
  await until(() => button("Check again") && count("plugin:updater|download") === attempted + 1, "New update could not be retried");
  assert(!count("plugin:updater|install") && !count("plugin:process|restart"), "Offline retry restarted the app");
  assert(count("get_settings") === 1 && count("refresh_catalog") === 1, "Startup work was duplicated");
}

try {
  await import("../src/main.tsx");
  if (!scenario) {
    await exercise();
    document.title = "PASS: renderer checks";
    console.info(document.title);
  }
} catch (error) {
  document.title = `FAIL: ${error.message}`;
  console.error(error);
}
