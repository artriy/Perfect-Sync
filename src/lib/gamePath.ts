import type { Runtime } from "./types";

const RUNTIMES: Record<Runtime, string> = {
  native: "Native",
  proton: "Proton",
  wine: "Wine",
  crossover: "CrossOver",
  whisky: "Whisky",
  bottles: "Bottles",
  metalsharp: "MetalSharp (active runtime)",
  "metalsharp-fex": "MetalSharp Wine (FEX)",
  "metalsharp-rosetta": "MetalSharp Wine (Rosetta)",
};

export function runtimeName(runtime: Runtime = "native"): string {
  return RUNTIMES[runtime];
}

export function gamePathKey(path: string): string {
  if (!/^(?:[a-z]:[\\/]|\\\\)/i.test(path)) return path.replace(/\/+$/u, "");
  return path.replaceAll("\\", "/").replace(/^\/\/\?\/UNC\//iu, "//").replace(/^\/\/\?\//u, "").replace(/\/+$/u, "").toLowerCase();
}
