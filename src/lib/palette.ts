import type { ModTag } from "./types";

export const CREW = {
  violet: "#9b7bff",
  cyan: "#5bc0ff",
  mint: "#5be3b0",
  red: "#ff5b5b",
  gold: "#ffd23f",
  blue: "#7aa2ff",
  purple: "#b66bff",
} as const;

export const TAG_LABEL: Record<ModTag, string> = {
  "all-client": "Everyone installs",
  role: "Roles",
  "host-only": "Host only",
  map: "Map",
  cosmetic: "Cosmetics",
  library: "Library",
  loader: "Loader",
};
