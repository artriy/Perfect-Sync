import { parseStableVersion, satisfiesRequirement } from "./bundles";
import type { CatalogItem, ProfileMod } from "./types";

export interface ReviewRow {
  item: CatalogItem;
  managed: boolean;
  installed?: ProfileMod;
  requiredBy: string[];
  requirements: string[];
  existingRequirements: { name: string; version: string }[];
}

function directRequirement(owner: CatalogItem, dependencyId: string): string | undefined {
  const versions = owner.dependencyVersions;
  if (!versions) return;
  return versions[dependencyId] ?? Object.entries(versions).find(
    ([id]) => id.toLowerCase() === dependencyId.toLowerCase(),
  )?.[1];
}

export function buildReview(items: CatalogItem[], catalog: CatalogItem[], installedMods: ProfileMod[]) {
  const byId = new Map(catalog.map((item) => [item.id.toLowerCase(), item]));
  const byRepo = new Map(catalog.map((item) => [item.repo.toLowerCase(), item]));
  const installed = new Map<string, ProfileMod>();
  const providers = new Map<string, string>();
  const enabled: CatalogItem[] = [];
  const errors: string[] = [];
  const notes: string[] = [];
  const rows = new Map<string, ReviewRow>();

  for (const mod of installedMods) {
    installed.set(mod.packageId.toLowerCase(), mod);
    if (mod.repo) installed.set(mod.repo.toLowerCase(), mod);
    if (!mod.enabled) continue;
    const entry = byRepo.get((mod.repo ?? mod.packageId).toLowerCase());
    if (!entry) continue;
    enabled.push(entry);
    for (const id of entry.provides ?? []) providers.set(id.toLowerCase(), mod.name);
  }

  const addRow = (item: CatalogItem, managed: boolean): ReviewRow => {
    const id = item.id.toLowerCase();
    const row: ReviewRow = {
      item,
      managed,
      installed: installed.get(id) ?? installed.get(item.repo.toLowerCase()),
      requiredBy: [],
      requirements: [],
      existingRequirements: [],
    };
    rows.set(id, row);
    return row;
  };

  for (const item of items) {
    const current = byId.get(item.id.toLowerCase());
    if (!current || current.repo.toLowerCase() !== item.repo.toLowerCase()) {
      errors.push(`${item.name} changed in the catalog. Go back and select it again.`);
      continue;
    }
    addRow(current, false);
    for (const provided of current.provides ?? []) {
      const id = provided.toLowerCase();
      providers.set(id, current.name);
      const copy = installed.get(id);
      if (copy?.enabled) notes.push(`${current.name} will supply ${copy.name} instead of the installed ${copy.version} copy.`);
    }
  }

  const visited = new Set<string>();
  const active = new Set<string>();
  const visit = (owner: CatalogItem) => {
    const ownerId = owner.id.toLowerCase();
    if (visited.has(ownerId)) return;
    if (active.has(ownerId)) {
      errors.push(`${owner.name} has a circular dependency. Go back and remove it.`);
      return;
    }
    active.add(ownerId);
    for (const dependency of owner.dependencies ?? []) {
      const id = dependency.toLowerCase();
      const item = byId.get(id);
      if (!item) {
        errors.push(`${owner.name} requires ${dependency}, which is missing from the catalog.`);
        continue;
      }
      const row = rows.get(id) ?? addRow(item, true);
      const requirement = directRequirement(owner, item.id);
      if (!row.requiredBy.includes(owner.name)) row.requiredBy.push(owner.name);
      if (requirement && !row.requirements.includes(requirement)) row.requirements.push(requirement);
      visit(item);
    }
    active.delete(ownerId);
    visited.add(ownerId);
  };

  for (const { item, managed } of rows.values()) {
    if (managed) continue;
    visit(item);
    for (const dependency of item.recommendedDependencies ?? []) {
      const id = dependency.toLowerCase();
      if (rows.has(id) || installed.get(id)?.enabled || providers.has(id)) continue;
      const name = byId.get(id)?.name ?? dependency;
      notes.push(`${item.name} recommends ${name}. ${installed.has(id) ? "It's turned off." : "Go back to add it, or continue without it."}`);
    }
  }

  for (const [id, row] of rows) {
    const { item, managed, installed: current, requirements } = row;
    const provider = providers.get(id);
    if (provider) {
      if (!managed) {
        errors.push(`${provider} already supplies ${item.name}. Go back and remove the separate ${item.name} selection.`);
      } else {
        notes.push(`${provider} supplies ${item.name} for ${row.requiredBy.join(", ")}.${requirements.length ? ` Check the bundled version against ${requirements.join(" and ")}.` : ""}`);
      }
      rows.delete(id);
      continue;
    }
    if (requirements.length > 1) {
      const bounds = requirements.flatMap((requirement) => requirement.split(","))
        .map((part) => part.trim().replace(/^(?:<=|>=|=)\s*/u, ""));
      if (bounds.every(parseStableVersion) && !bounds.some((version) =>
        requirements.every((requirement) => satisfiesRequirement(version, requirement)),
      )) {
        errors.push(`${row.requiredBy.join(", ")} need incompatible versions of ${item.name}: ${requirements.join(" and ")}. Go back and choose one of these mods.`);
        continue;
      }
    }
    if (managed && current) {
      const compatible = requirements.every((requirement) => satisfiesRequirement(current.version, requirement));
      if (current.enabled && compatible) {
        notes.push(`${row.requiredBy.join(", ")} will use the installed ${current.name} ${current.version}.`);
        rows.delete(id);
        continue;
      }
      if (!compatible && !current.managed) {
        errors.push(`${row.requiredBy.join(", ")} needs ${item.name} ${requirements.join(" and ")}. Change the pinned ${current.version} version in this profile first.`);
        rows.delete(id);
        continue;
      }
    }
    for (const owner of enabled) {
      const version = directRequirement(owner, item.id);
      if (version) row.existingRequirements.push({ name: owner.name, version });
    }
  }
  if (rows.size > 64) errors.push("Go back and select fewer mods. A batch can contain at most 64 files, including dependencies.");
  return { rows: [...rows.values()], errors, notes };
}
