import bundled from "../../catalog/catalog.json";
import snapshot from "../../catalog/discovery.json";
import type { CatalogItem, ProfileMod, Trust } from "./types";

interface CatalogRow {
  item: CatalogItem;
  name: string;
  keywords: string;
  trust: Trust;
  audience: string;
  categories: string[];
  requirements: string[];
  mod?: ProfileMod;
  provider?: string;
  release?: { tag: string; publishedAt: string; downloads: number };
  recommended: boolean;
}

export const releaseSnapshotDate = snapshot.asOf;
export const initialFilters = { query: "", audience: "", category: "", status: "", trust: "", sort: "" };
const releases = new Map(Object.entries(snapshot.releases).map(([repo, release]) => [repo.toLowerCase(), release]));
const bundledById = new Map(bundled.mods.map((entry) => [entry.id.toLowerCase(), entry]));

export function bundledEntry(item: CatalogItem) {
  const match = bundledById.get(item.id.toLowerCase());
  return match?.repo.toLowerCase() === item.repo.toLowerCase() ? match : undefined;
}

export function catalogRelease(repo: string) {
  return releases.get(repo.toLowerCase());
}

function normalize(text: string) {
  return text.normalize("NFKD").replace(/\p{M}/gu, "").toLowerCase().replace(/[^\p{L}\p{N}]+/gu, " ").trim();
}

export function profileCatalogIndex(mods: ProfileMod[]) {
  const installed = new Map<string, ProfileMod>();
  const provided = new Map<string, string>();
  for (const mod of mods) {
    installed.set(mod.packageId.toLowerCase(), mod);
    if (mod.repo) installed.set(mod.repo.toLowerCase(), mod);
    if (!mod.enabled) continue;
    const owner = bundledById.get((mod.repo ?? mod.packageId).toLowerCase());
    for (const id of owner?.provides ?? []) provided.set(id.toLowerCase(), mod.name);
  }
  return { installed, provided };
}

export function indexCatalog(catalog: CatalogItem[], mods: ProfileMod[]) {
  const { installed, provided } = profileCatalogIndex(mods);
  const rows = catalog.map((item): CatalogRow => {
    const id = item.id.toLowerCase();
    const entry = bundledEntry(item);
    const mod = installed.get(id) ?? installed.get(item.repo.toLowerCase());
    const provider = provided.get(id);
    const release = catalogRelease(item.repo);
    const trust = item.trust ?? "flagged";
    const audience = entry?.clientOnly ? "client-only" : item.tags.find((tag) => tag === "host-only" || tag === "all-client") ?? "";
    const categories = item.tags.filter((tag) => tag !== "host-only" && tag !== "all-client" && tag !== "loader");
    const requirements = (item.dependencies ?? []).map((dependency) => {
      const name = bundledById.get(dependency.toLowerCase())?.name ?? dependency;
      const version = item.dependencyVersions?.[dependency];
      return version ? `${name} ${version}` : name;
    });
    const name = normalize(item.name);
    const initials = name.split(" ").map((word) => word[0]).join("");
    const keywords = normalize([
      name, name.replaceAll(" ", ""), initials, item.repo, item.id, item.summary, audience,
      audience === "all-client" ? "all players everyone installs" : "", categories.length ? categories.join(" ") : "utilities tools",
      trust === "flagged" ? "unverified" : trust, item.included?.join(" "), requirements.join(" "),
      item.dependencies?.join(" "), item.latest, release?.tag, mod?.version,
    ].join(" "));
    const recommended = trust === "trusted" && entry?.trust === "trusted" && !!entry.assetRules.dllName;
    return { item, name, keywords, trust, audience, categories, requirements, mod, provider, release, recommended };
  });
  return { rows, installed };
}

export function filterCatalog(rows: CatalogRow[], filters: typeof initialFilters, selected: Set<string>) {
  const { audience, category, status, trust, sort } = filters;
  const query = normalize(filters.query);
  const terms = query.split(" ");
  const matches = rows.filter((row) => {
    if (audience && row.audience !== audience) return false;
    if (category && (category === "utility" ? row.categories.length > 0 : !row.categories.some((tag) => tag === category))) return false;
    if (trust && row.trust !== trust) return false;
    switch (status) {
      case "available": if (row.mod || row.provider) return false; break;
      case "installed": if (!row.mod && !row.provider) return false; break;
      case "enabled": if (!row.mod?.enabled && !row.provider) return false; break;
      case "disabled": if (!row.mod || row.mod.enabled) return false; break;
      case "updates": if (!row.mod?.update) return false; break;
      case "selected": if (!selected.has(row.item.id)) return false; break;
    }
    return !query || terms.every((term) => row.keywords.includes(term));
  });
  const relevance = (row: CatalogRow) => row.name === query ? 0 : row.name.startsWith(query) ? 1 : row.name.includes(query) ? 2 : 3;
  switch (sort) {
    case "name": return matches.sort((a, b) => a.name.localeCompare(b.name));
    case "recent": return matches.sort((a, b) => (b.release?.publishedAt ?? "").localeCompare(a.release?.publishedAt ?? ""));
    case "downloads": return matches.sort((a, b) => (b.release?.downloads ?? -1) - (a.release?.downloads ?? -1));
    default: return query ? matches.sort((a, b) => relevance(a) - relevance(b)) : matches;
  }
}
