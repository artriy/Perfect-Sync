export function parseGithubUrl(input: string): {
  repo: string;
  requestedTag?: string;
  requestedAsset?: string;
} | null {
  const path = input.trim().split(/[?#]/, 1)[0].replace(/^(?:https:\/\/)?github\.com\//i, "").replace(/\/$/, "");
  const [owner, rawName, route, action, ...segments] = path.split("/");
  const name = rawName?.replace(/\.git$/i, "");
  if (!/^[a-z\d](?:[a-z\d-]{0,37}[a-z\d])?$/i.test(owner) || owner.includes("--")) return null;
  if (!name || !/^[a-z\d_.-]{1,100}$/i.test(name) || name === "." || name === ".." || /\.git$/i.test(name)) return null;

  const repo = `${owner}/${name}`;
  if (route === undefined) return { repo };
  if (route !== "releases") return null;
  if (action === undefined || (action === "latest" && !segments.length)) return { repo };
  if (action !== "tag" && action !== "download") return null;
  if (segments.length !== (action === "download" ? 2 : 1)) return null;

  try {
    const [requestedTag, requestedAsset] = segments.map(decodeURIComponent);
    for (const value of [requestedTag, requestedAsset]) {
      if (value === undefined) continue;
      if (!value.trim() || value === "." || value === ".." || /[\p{Cc}\\]/u.test(value)) return null;
      if (new TextEncoder().encode(value).length > 255) return null;
    }
    if (requestedAsset?.includes("/")) return null;
    return requestedAsset ? { repo, requestedTag, requestedAsset } : { repo, requestedTag };
  } catch (error) {
    if (error instanceof URIError) return null;
    throw error;
  }
}
