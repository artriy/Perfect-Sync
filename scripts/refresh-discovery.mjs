import { readFile, rename, rm, writeFile } from "node:fs/promises";

const catalog = new URL("../catalog/catalog.json", import.meta.url);
const output = new URL("discovery.json", catalog);
const { mods } = JSON.parse(await readFile(catalog, "utf8"));
if (!Array.isArray(mods) || !mods.length) throw new Error("Expected mods in catalog/catalog.json");

const repos = new Set();
for (const mod of mods) {
  const repo = mod.repo ?? mod.id;
  if (typeof repo !== "string" || !/^[a-z0-9](?:-?[a-z0-9]){0,38}\/(?!\.{1,2}$)[\w.-]{1,100}$/i.test(repo)) {
    throw new Error(`Invalid catalog repository: ${JSON.stringify(repo)}`);
  }
  repos.add(repo);
}

const unstableTag = /(?:^|[^a-z])(?:alpha|beta|rc|pre(?:view|release)?|dev|nightly|canary|snapshot|unstable|draft)(?![a-z])|\d[ab]\d*(?:$|[.+_-])/i;

function releaseFacts({ tag_name: tag, published_at, draft, prerelease, assets }) {
  if (typeof draft !== "boolean" || typeof prerelease !== "boolean") {
    throw new Error("Missing release status");
  }
  if (typeof tag !== "string" || !tag || /\s/.test(tag)) throw new Error("Invalid release tag_name");
  if (draft || prerelease || unstableTag.test(tag)) return null;
  if (typeof published_at !== "string" || new Date(published_at).toJSON()?.replace(".000Z", "Z") !== published_at) {
    throw new Error("Invalid release published_at");
  }
  if (!Array.isArray(assets)) throw new Error("Missing release assets");
  let downloads = 0;
  for (const { download_count } of assets) {
    if (!Number.isSafeInteger(download_count) || download_count < 0) {
      throw new Error("Invalid release asset download_count");
    }
    downloads += download_count;
  }
  if (!Number.isSafeInteger(downloads)) throw new Error("Release download total exceeds safe integer range");
  return { tag, publishedAt: published_at.slice(0, 10), downloads };
}

const releases = {};
for (const repo of repos) {
  try {
    const response = await fetch(`https://api.github.com/repos/${repo}/releases/latest`, {
      headers: { Accept: "application/vnd.github+json", "User-Agent": "Perfect-Sync-catalog" },
      signal: AbortSignal.timeout(20_000),
    });
    if (response.status === 404) {
      console.warn(`${repo}: no public stable release (404), omitted`);
      continue;
    }
    if (response.status === 403 || response.status === 429) {
      throw new Error(`GitHub access denied or rate limit exceeded (HTTP ${response.status})`);
    }
    if (response.status !== 200) throw new Error(`GitHub returned HTTP ${response.status}`);
    const metadata = await response.json();
    if (typeof metadata.html_url !== "string") throw new Error("Missing release URL");
    if (!metadata.html_url.toLowerCase().startsWith(`https://github.com/${repo.toLowerCase()}/releases/tag/`)) {
      console.warn(`${repo}: release belongs to a different repository, omitted`);
      continue;
    }
    const release = releaseFacts(metadata);
    if (!release) {
      console.warn(`${repo}: unstable release, omitted`);
      continue;
    }
    releases[repo] = release;
  } catch (cause) {
    throw new Error(`Cannot refresh ${repo}: ${cause.message}`, { cause });
  }
}

if (!Object.keys(releases).length) throw new Error("No stable releases found; keeping the previous snapshot");
const asOf = new Date().toISOString().slice(0, 10);
const temporary = new URL(`discovery.${process.pid}.tmp`, output);
try {
  await writeFile(temporary, JSON.stringify({ asOf, releases }, null, 2) + "\n");
  await rename(temporary, output);
} catch (error) {
  await rm(temporary, { force: true });
  throw error;
}
console.log(`Updated catalog/discovery.json for ${Object.keys(releases).length}/${repos.size} repositories as of ${asOf}.`);
