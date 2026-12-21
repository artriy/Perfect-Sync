import catalog from "../../catalog/catalog.json";
import type { Trust } from "./types";

export function fileTrust(repo: string, asset?: string): Trust {
  const key = repo.toLowerCase();
  const entry = catalog.mods.find((mod) => (mod.repo ?? mod.id).toLowerCase() === key || mod.id.toLowerCase() === key);
  const dll = entry?.assetRules.dllName;
  if (!entry || !dll || (asset && !asset.toLowerCase().endsWith(".zip") && asset.toLowerCase() !== dll.toLowerCase())) return "flagged";
  return entry.trust as Trust;
}

export function parseStableVersion(value: string): [number, number, number] | null {
  const match = /^v?(\d+)\.(\d+)\.(\d+)(?:\+[0-9A-Za-z.-]+)?$/u.exec(value.trim());
  return match ? [Number(match[1]), Number(match[2]), Number(match[3])] : null;
}

function compareVersions(left: [number, number, number], right: [number, number, number]): number {
  for (let index = 0; index < left.length; index += 1) {
    const difference = left[index] - right[index];
    if (difference) return difference;
  }
  return 0;
}

export function satisfiesRequirement(version: string, requirement: string): boolean {
  const current = parseStableVersion(version);
  if (!current) return false;
  return requirement.split(",").every((part) => {
    const match = /^(<=|>=|<|>|=)?\s*v?(\d+)\.(\d+)\.(\d+)$/u.exec(part.trim());
    if (!match) return false;
    const comparison = compareVersions(current, [Number(match[2]), Number(match[3]), Number(match[4])]);
    switch (match[1] ?? "=") {
      case "<": return comparison < 0;
      case "<=": return comparison <= 0;
      case ">": return comparison > 0;
      case ">=": return comparison >= 0;
      default: return comparison === 0;
    }
  });
}

const touProviders: Record<string, true> = {
  "all-of-us-mods/miraapi": true,
  "nuclearpowered/reactor": true,
  "miniduikboot/mini.regioninstall": true,
};

export function isTou(repo: string): boolean {
  return repo.toLowerCase() === "au-avengers/tou-mira";
}

export function isTouProvider(repo: string): boolean {
  return touProviders[repo.toLowerCase()] === true;
}

export function touBundleFiles(tag: string): string[] {
  const plugins = ["TownOfUsMira.dll", "MiraAPI.dll", "Reactor.dll", "Mini.RegionInstall.dll"];
  if (/^v?1\.(?:7\.9-beta[12]|8\.0)$/iu.test(tag)) {
    plugins.push("CorsacCosmetics.dll", "AchievementsAPI.dll", "Il2CppInteropGcFix.dll", "Corsac cosmetics bundles");
    if (/^v?1\.8\.0$/iu.test(tag)) plugins.push("ThetaHalo splash screen (except CrossOver and MetalSharp)");
  } else if (/^v?1\.(?:[0-6]\.|7\.[0-3](?:\D|$))/iu.test(tag)) {
    plugins.push("touhats.bundle", "touhats.catalog");
  }
  return plugins;
}

export function touAssetMatches(name: string, arch: string, store: string, runtime: string): boolean {
  const file = name.toLowerCase();
  if (arch === "x64") {
    return file === "toumira-x64-release.zip" || file.endsWith("-x64-steam-epic-msstore.zip") ||
      (store !== "steam" && store !== "itch" && file.endsWith("-x64-epic-msstore.zip"));
  }
  if (arch !== "x86") return false;
  if (runtime !== "native") return file.endsWith("-x86-macos-linux.zip");
  if (store === "itch" || store === "manual") {
    return file.endsWith("-x86-steam-itch.zip") || file.endsWith("-x86-itchio.zip");
  }
  return store === "steam" && file.endsWith("-x86-steam-itch.zip");
}
