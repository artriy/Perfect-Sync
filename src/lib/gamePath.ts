export function gamePathKey(path: string): string {
  if (!/^(?:[a-z]:[\\/]|\\\\)/i.test(path)) return path.replace(/\/+$/u, "");
  return path.replaceAll("\\", "/").replace(/^\/\/\?\/UNC\//iu, "//").replace(/^\/\/\?\//u, "").replace(/\/+$/u, "").toLowerCase();
}
