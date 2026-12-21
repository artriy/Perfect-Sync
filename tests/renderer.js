import { mockIPC, mockWindows } from "@tauri-apps/api/mocks";
import { emit } from "@tauri-apps/api/event";
import { CATALOG, PROFILES } from "../src/data/mock";

const query = new URLSearchParams(location.search);
const scenario = query.get("fixture");
const metalSharp = scenario === "metalsharp";
const needsSetup = scenario === "setup" || metalSharp;
const runtimes = metalSharp ? ["wine", "metalsharp-fex", "metalsharp-rosetta"] : ["native"];
const storagePath = metalSharp ? "/Users/Player/Library/Application Support/Perfect Sync" : "C:/Storage";
const profiles = structuredClone(PROFILES);
const [first, second] = profiles;
const game = {
  id: first.gameInstanceId,
  name: "Steam",
  path: metalSharp ? "/Users/Player/Games/steam/drive_c/Program Files (x86)/Steam/steamapps/common/Among Us" : "C:/Games/Among Us",
  store: "steam",
  arch: "x86",
  runtime: runtimes[0],
  build: first.gameBuild,
  sourceFingerprint: "a".repeat(64),
  sourceFileCount: 25,
  sourceByteCount: 32768,
};
const settings = {
  setupComplete: !needsSetup,
  freshSourceSetupComplete: !needsSetup,
  gameInstances: needsSetup ? [] : [game, { ...game, name: "Other Steam", id: "other", path: "D:/家/Among Us" }],
  activeProfile: first.id,
  personalMods: [],
  personalLocalMods: [],
  supportLogging: false,
  hasGithubToken: false,
  activeStoragePath: storagePath,
  defaultStoragePath: storagePath,
};
if (needsSetup) {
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
let reviewRecommended = false;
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
const touRelease = {
  tag: "1.7.3",
  assetName: metalSharp ? "TouMira.v1.7.3-x86-macOS-linux.zip" : "TouMira.v1.7.3-x86-steam-itch.zip",
  preferred: true,
  size: 67000000,
};
const supportsTou = (target) => target?.arch === game.arch && target.store === game.store && runtimes.includes(target.runtime);
const detectedGame = (path) => ({
  ...game, path, sourceClean: true, sourceModArtifacts: [], writable: true,
  ...(metalSharp && { runtimeOptions: [...runtimes] }),
});
const settingsResponse = () => {
  const response = clone(settings);
  if (metalSharp) response.runtimeOptions = Object.fromEntries(response.gameInstances.map(({ id }) => [id, [...runtimes]]));
  return response;
};
const prepared = new Set(settings.setupComplete ? profiles.map((profile) => profile.id) : []);

async function setupTransfer(channel, phase, message, bytesTotal) {
  for (let chunk = 0; chunk <= 64; chunk++) {
    channel.onmessage({ phase, message, bytesReceived: Math.floor(bytesTotal * chunk / 64), bytesTotal });
    await frame();
  }
  channel.onmessage({ phase: "finalizing", message: "Verifying files" });
  await frame();
}

mockWindows("main");
mockIPC(async (cmd, args = {}) => {
  calls.push([cmd, args]);
  const profile = profiles.find((p) => p.id === args.profileId);
  const source = profile && settings.gameInstances.find((instance) => instance.id === profile.gameInstanceId);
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
    case "get_settings": return settingsResponse();
    case "inspect_game":
      if (metalSharp && (args.gamePath !== game.path || Object.keys(args).length !== 1)) throw new Error("Inspect only the original game path");
      return detectedGame(args.gamePath);
    case "save_settings":
      if (metalSharp && (args.settings.runtimeOptions !== undefined || args.settings.gameInstances.some((instance) => instance.runtimeOptions !== undefined))) {
        throw new Error("Runtime options are not persistent settings");
      }
      Object.assign(settings, args.settings);
      settings.gameInstances = settings.gameInstances.map((instance) =>
        instance.path === game.path ? { ...instance, sourceFingerprint: game.sourceFingerprint } : instance);
      return settingsResponse();
    case "list_tou_setup_options": return supportsTou(args) ? [touRelease] : [];
    case "list_install_options":
      if (args.repo === "AstralKitsune/AUnlocker") {
        const versions = args.limit > 10 ? ["v1.3.2", "v1.1.0"] : ["v1.3.2"];
        return versions.map((tag) => ({ tag, assetName: `AUnlocker_${tag}.dll`, preferred: false, size: 2000 }));
      }
      if (args.repo === "DigiWorm0/LevelImposter") return [{ tag: "v1.0.2", assetName: "LevelImposter.dll", preferred: true, size: 3456 }];
      if (args.repo === "xChipseq/ModExplorer") return [{ tag: "v2.0.0", assetName: "ModExplorer.dll", preferred: true, size: 9876 }];
      return [touRelease];
    case "install_asset": {
      const mod = CATALOG.find((entry) => entry.repo === args.repo);
      if (!args.confirmed || mod?.id !== "AU-Avengers/TOU-Mira" || args.tag !== touRelease.tag ||
        args.assetName !== touRelease.assetName || !supportsTou(source) || source.arch !== args.arch) {
        throw new Error("Wrong Town of Us release or target");
      }
      await setupTransfer(args.onProgress, "downloading", `Downloading ${args.assetName}`, touRelease.size);
      profile.mods = profile.mods.filter((entry) => entry.packageId !== mod.id);
      profile.mods.unshift({
        packageId: mod.id, name: mod.name, repo: mod.repo, version: args.tag, versions: [args.tag],
        enabled: true, source: "catalog", tags: mod.tags, asset: args.assetName, file: "TownOfUsMira.dll",
      });
      return clone(profile);
    }
    case "install_recommended": {
      if (reviewRecommended) return { kind: "review", reason: "The recommended release is ambiguous. Choose the file manually." };
      const mod = CATALOG.find((entry) => entry.id === args.id && entry.repo === args.repo);
      if (!mod || mod.repo !== "DigiWorm0/LevelImposter" || profile.gameInstanceId !== args.gameInstanceId) throw new Error("Wrong target");
      profile.mods.push({
        packageId: mod.id,
        name: mod.name,
        repo: mod.repo,
        version: "v1.0.2",
        versions: ["v1.0.2"],
        enabled: true,
        source: "catalog",
        tags: mod.tags,
        file: "LevelImposter.dll",
      });
      return { kind: "installed", profile: clone(profile) };
    }
    case "install_assets":
      for (const chosen of args.selections) {
        profile.mods.push({ packageId: chosen.id, repo: chosen.repo, name: chosen.name, enabled: true, source: "catalog", tags: [], version: chosen.tag, versions: [chosen.tag], asset: chosen.assetName });
      }
      return clone(profile);
    case "ensure_loader":
    case "sync_profile":
      if (!source || source.path !== args.gamePath || (cmd === "ensure_loader" && source.arch !== args.arch)) throw new Error("Wrong profile source");
      if (!prepared.has(profile.id)) {
        if (cmd === "ensure_loader") await setupTransfer(args.onProgress, "downloading", "Downloading BepInEx", 32 * 1024 * 1024);
        await setupTransfer(args.onProgress, "copying", "Copying Among Us", source.sourceByteCount);
        prepared.add(profile.id);
      }
      return null;
    case "loader_status": {
      const ready = prepared.has(args.profileId);
      return { gameFound: !!source, winhttp: ready, current: ready, preloader: ready, dotnet: ready, steamAppid: ready, profilePlugins: 0, gamePlugins: 0, runtime: source?.runtime ?? game.runtime, runtimeReady: true, workspaceReady: ready };
    }
    case "list_profiles": return clone(profiles);
    case "get_catalog": return clone(CATALOG);
    case "list_levelimposter_maps":
    case "search_levelimposter_maps": return [];
    case "detect_games": return [detectedGame(game.path)];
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

const progressBar = () => document.querySelector('[role="progressbar"]');

async function exerciseProgress(channel) {
  const reduced = matchMedia("(prefers-reduced-motion: reduce)").matches;
  const download = { phase: "downloading", message: "Downloading LevelImposter.dll" };
  for (const [report, percent] of [
    [{ ...download, bytesReceived: 0, bytesTotal: 3456 }, "0"],
    [{ ...download, bytesReceived: 2304, bytesTotal: 3456 }, "66"],
    [{ ...download, bytesReceived: 2304 }, null],
    [{ ...download, bytesReceived: 3455, bytesTotal: 3456 }, "99"],
    [{ ...download, bytesReceived: 3455, bytesTotal: 0 }, null],
    [{ ...download, bytesReceived: 3456, bytesTotal: 3456 }, "100"],
    [{ phase: "finalizing", message: "Verifying LevelImposter.dll" }, null],
  ]) {
    channel.onmessage(report);
    const displayed = () => {
      const bar = progressBar();
      if (bar?.getAttribute("aria-valuenow") !== percent) return false;
      const text = bar.closest('[role="dialog"]').innerText;
      return text.includes(report.message) && (text.match(/(\d+(?:\.\d+)?)\s*%/)?.[1] ?? null) === percent;
    };
    await until(displayed, `Incorrect visible or accessible progress for ${JSON.stringify(report)}`);
    if (report.phase === "finalizing") {
      assert(!/\d\s*(?:[KMGT]?i?B|bytes?)\b/i.test(progressBar().closest('[role="dialog"]').innerText), "Verification kept stale byte counts");
    }
    if (percent === null) continue;
    channel.onmessage({ ...report });
    await frame();
    const moving = () => progressBar().getAnimations({ subtree: true }).find(({ playState, effect }) =>
      playState === "running" && effect.getComputedTiming().activeDuration === Infinity && effect.target.getBoundingClientRect().width > 0);
    if (reduced) {
      assert(!moving(), "Progress ignored reduced motion");
    } else {
      const animation = await until(moving, `No ongoing activity at ${percent}%`);
      const start = animation.currentTime;
      await until(() => animation.currentTime > start, `Activity stalled at ${percent}%`);
    }
    assert(displayed(), `Quiet transfer drifted from ${percent}%`);
  }
}

async function exerciseCatalog() {
  await click("Add mod");
  const search = await until(() => document.querySelector('input[aria-label="Search catalog"]'), "Missing catalog search");
  const facet = async (label, value) => {
    const input = document.querySelector(`select[aria-label="${label}"]`);
    input.value = value;
    input.dispatchEvent(new Event("change", { bubbles: true }));
    await frame();
  };
  const names = () => Array.from(document.querySelectorAll('.catalog-results h3'), (node) => node.textContent);
  const selected = () => document.querySelector('input[aria-label^="Select Mod Explorer"]');
  const review = "Review LevelImposter versions and files";
  const install = "Install LevelImposter";
  assert(document.activeElement === search, "Catalog search was not focused");
  await facet("Profile status", "disabled");
  assert(names().join() === "Submerged" && !button("Install Submerged"), "Disabled mod offered a second installation");
  await facet("Profile status", "installed");
  assert(names().includes("Reactor") && !button("Install Reactor"), "Bundled provider offered a duplicate plugin");
  await click("Reset catalog filters");
  await click("Host only");
  await facet("Mod category", "role");
  await facet("Trust level", "trusted");
  assert(names().includes("Town of Host") && !names().includes("Among Us Revamped") && !names().includes("The Other Roles"), "Audience and trust did not intersect");
  await click("Install Town of Host - Enhanced");
  await until(() => document.querySelector('[role="alertdialog"]'), "Missing main mod warning");
  assert(!button("Install anyway"), "Main mod conflict skipped acknowledgement");
  await dismiss();
  assert(!count("install_recommended") && !count("install_assets"), "Canceled conflict installed a mod");
  await click("Client only");
  await click("Show all mods");
  await click("Client only");
  await until(() => selected(), "Client tools absent");
  assert(names().includes("AUnlocker") && !names().includes("The Other Roles") && !button("Install AUnlocker") && !button("Install Mod Explorer"), "Unverified files bypassed review");
  selected().click();
  await click("Review AUnlocker versions and files");
  await until(() => document.querySelector('[aria-labelledby="install-review-title"] input[type="checkbox"]'), "No file approval");
  assert(!button("Install 1 mod") && !count("install_assets"), "Unapproved file was installable");
  const versions = () => document.querySelector('select[aria-label="AUnlocker version"]');
  await click("Load older versions for AUnlocker");
  await until(() => versions()?.querySelector('option[value="v1.1.0"]'), "Older AUnlocker release missing");
  assert(versions().value === "v1.3.2" && !button("Install 1 mod"), "Loading older versions changed the file or approved it");
  await click("Back");
  await until(() => selected()?.checked && button("Client only")?.ariaPressed === "true", "Review lost filters or multi-selection");
  await click("Browse LevelImposter maps");
  await click("Close map browser");
  await until(() => selected()?.checked && button("Client only")?.ariaPressed === "true", "Map browser lost catalog state");
  await facet("Profile status", "selected");
  assert(names().join() === "Mod Explorer", "Selected filter exposed unrelated mods");
  await click("Reset catalog filters");
  await facet("Sort catalog", "downloads");
  const counts = Array.from(document.querySelectorAll(".catalog-results .font-mono"), (node) =>
    node.parentElement.textContent.match(/([\d,.\s]+) downloads$/)?.[1]).filter(Boolean).map((value) => Number(value.replace(/\D/g, "")));
  assert(counts.length > 1 && counts.every((n, i) => !i || n <= counts[i - 1]), "Download sort failed");
  await facet("Sort catalog", "recent");
  const dates = Array.from(document.querySelectorAll(".catalog-results .font-mono"), (node) =>
    node.parentElement.textContent.match(/ · (\d{4}-\d{2}-\d{2}) · /)?.[1]).filter(Boolean);
  assert(dates.length > 1 && dates.every((day, i) => !i || day <= dates[i - 1]), "Release date sort failed");
  await facet("Mod category", "map");
  Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, "value").set.call(search, "DIGIWORM0   reactor");
  search.dispatchEvent(new Event("input", { bubbles: true }));
  await until(() => names().join() === "LevelImposter", "Search did not combine repository and dependency");
  await click("Manage catalog order and entries");
  await until(() => names()[0] === CATALOG[0].name && names().length === CATALOG.length, "Manage used a filtered or sorted subset");
  await click("Finish managing catalog");
  await until(() => button(install) && names().join() === "LevelImposter", "Manage discarded filters");
  const unavailable = holds("install_recommended");
  const quick = button(install);
  quick.click();
  quick.click();
  await until(() => !gates.has("install_recommended"), "No install request");
  unavailable.reject(new Error("Release service unavailable"));
  await until(() => button(install) && document.body.innerText.includes("Release service unavailable"), "Failed install was not retryable");
  assert(count("install_recommended") === 1 && !count("install_assets"), "Rapid activation submitted twice");
  reviewRecommended = true;
  await click(install);
  await until(() => document.body.innerText.includes("The recommended release is ambiguous") && button("Install 1 mod"), "Missing review explanation");
  assert(!count("install_assets") && !first.mods.some((mod) => mod.name === "LevelImposter"), "Review fallback changed the profile");
  await click("Back");
  reviewRecommended = false;
  await until(() => button(review), "Could not return to the single filtered result");
  const options = count("list_install_options");
  const pending = holds("install_recommended");
  await click(install);
  await until(() => !gates.has("install_recommended"), "Missing retry");
  const [, issued] = calls.findLast(([cmd]) => cmd === "install_recommended");
  await exerciseProgress(issued.onProgress);
  pending.resolve();
  await until(() => !progressBar() && button("Review selection") && !button(install) && document.querySelector(".catalog-results")?.innerText.includes("Installed"), "One-click install did not finish and close progress");
  assert(issued.profileId === first.id && issued.gameInstanceId === first.gameInstanceId && issued.repo === "DigiWorm0/LevelImposter", "Install targeted the wrong profile or repository");
  assert(count("install_recommended") === 3 && count("list_install_options") === options && !count("install_assets"), "Recommended install needed a manual step");
  await click("Review selection");
  await click("Install 1 mod");
  await until(() => count("install_assets") === 1 && button("Close add mod panel"), "Manual selection was lost");
  const [, batch] = calls.find(([cmd]) => cmd === "install_assets");
  assert(batch.confirmed && batch.selections.length === 1 && batch.selections[0].repo === "xChipseq/ModExplorer" && batch.selections[0].assetName === "ModExplorer.dll", "Single install changed another selection or file");
  await click("Close add mod panel");
  await until(() => button("Add mod") && !document.querySelector('[role="dialog"]'), "Catalog remained open");
}

async function exerciseMetalSharp() {
  const fex = "MetalSharp Wine (FEX)";
  const savedSource = () => settings.gameInstances.find((instance) => instance.id === first.gameInstanceId);
  const targetedGame = (command) => calls.some(([cmd, args]) =>
    cmd === command && args.profileId === first.id && args.gamePath === game.path);
  const runWith = async (expected, next) => {
    const picker = await until(() => Array.from(document.querySelectorAll("select")).find((node) =>
      !node.closest("[inert]") && node.getClientRects().length && node.matches(":enabled") &&
      (node.getAttribute("aria-label") === "Run with" || Array.from(node.labels).some((label) => label.innerText.includes("Run with")))),
      "Missing Run with selector");
    const options = Array.from(picker.options).filter((option) => !option.disabled);
    assert(options.length === 3 && ["Wine", fex, "MetalSharp Wine (Rosetta)"].every((label) =>
      options.some((option) => option.label === label)), "Wrong runtimes offered for the standalone prefix");
    assert(picker.selectedOptions[0]?.label === expected, `Expected Run with to show ${expected}`);
    if (!next) return;
    picker.focus();
    picker.value = options.find((option) => option.label === next).value;
    picker.dispatchEvent(new Event("change", { bubbles: true }));
    await frame();
  };

  const steam = await until(() => Array.from(document.querySelectorAll('[role="dialog"] button')).find((node) =>
    !node.disabled && node.innerText.includes(game.path)), "Missing detected Steam prefix");
  steam.click();
  await runWith("Wine", fex);
  const tou = await until(() => Array.from(document.querySelectorAll('input[type="radio"]:enabled')).find((node) =>
    Array.from(node.labels).some((label) => label.innerText.includes("Town of Us: Mira"))), "Missing Town of Us setup choice");
  tou.click();
  await until(() => calls.some(([cmd, args]) => cmd === "list_tou_setup_options" && args.runtime === "metalsharp-fex" &&
    args.arch === "x86" && args.store === "steam"), "Release lookup did not use the selected FEX runtime");
  await click("Review setup");
  const install = await until(() => button("Install Town of Us"), "Missing Town of Us review");
  const review = install.closest('[role="dialog"]').innerText;
  assert(review.includes(fex) && review.includes("TouMira.v1.7.3-x86-macOS-linux.zip"), "Review lost FEX or the Mac release");
  const staging = holds("sync_profile");
  install.click();
  await until(() => !gates.has("sync_profile"), "Town of Us was not staged");
  assert(targetedGame("sync_profile") && savedSource()?.runtime === "metalsharp-fex", "Staging did not use the saved FEX source");
  assert(calls.some(([cmd, args]) => cmd === "install_asset" && args.profileId === first.id &&
    args.assetName === touRelease.assetName && args.confirmed), "The reviewed Mac release was not installed");
  staging.resolve();
  await click(`Launch ${first.name}`);
  await click(`Stop ${first.name}`);
  await until(() => session === "stopped" && button(`Launch ${first.name}`), "Profile did not stop");
  assert(settings.setupComplete && targetedGame("launch_profile") && savedSource()?.path === game.path &&
    savedSource().runtime === "metalsharp-fex", "Launch lost the FEX profile assignment");

  const setupWrites = count("save_settings");
  await click("Settings");
  await click("Game sources");
  await runWith(fex, "Wine");
  await click("Review changes");
  const save = await until(() => button("Save changes"), "Missing runtime change review");
  const changes = save.closest('[role="dialog"]').innerText;
  assert(changes.includes(game.path) && /\bWine\b(?!\s*\()/.test(changes), "Review omitted the new Wine runtime or original folder");
  assert(count("save_settings") === setupWrites, "Runtime changed before approval");
  const denied = holds("save_settings");
  save.click();
  await until(() => !gates.has("save_settings"), "Missing settings save");
  denied.reject(new Error("Settings are read-only"));
  await until(() => button("Save changes")?.closest('[role="dialog"]').innerText.includes("Settings are read-only"),
    "Failed runtime save did not offer a retry");
  assert(savedSource()?.runtime === "metalsharp-fex", "Failed save changed the persisted runtime");
  await click("Save changes");
  await until(() => button("Settings") && !document.querySelector('[role="dialog"]'), "Saving Wine did not close settings");
  assert(savedSource()?.path === game.path && savedSource().runtime === "wine", "Settings did not persist Wine for this profile");
  await click("Settings");
  await click("Game sources");
  await runWith("Wine");
  await dismiss();
}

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
  const chooseState = (state) => [...toggle().children].find((choice) => choice.textContent === state).click();
  chooseState("On");
  await frame();
  assert(toggle().ariaChecked === "true" && gates.has("set_mod_enabled"), "Selecting On disabled an enabled mod");
  chooseState("Off");
  await until(() => !gates.has("set_mod_enabled") && toggle().ariaChecked === "false", "First toggle not reflected");
  chooseState("On");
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
  await exerciseCatalog();
  const menu = button("More profile actions");
  menu.click();
  const removeProfile = await until(() => button("Delete profile"), "Delete option missing");
  removeProfile.focus();
  removeProfile.click();
  await until(() => document.querySelector('[role="alertdialog"]'), "Missing profile deletion review");
  await dismiss();
  await until(() => document.activeElement === menu && !document.querySelector('[role="alertdialog"]'), "Canceling profile deletion lost menu focus");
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
  if (!scenario || (metalSharp && query.get("run") === "1")) {
    if (metalSharp) await exerciseMetalSharp();
    else await exercise();
    document.title = "PASS: renderer checks";
    console.info(document.title);
  }
} catch (error) {
  document.title = `FAIL: ${error.message}`;
  console.error(error);
}
