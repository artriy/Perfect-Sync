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

export const TAG_STYLE: Record<ModTag, { label: string; fg: string; bg: string }> = {
  "all-client": { label: "Everyone installs", fg: "#d8cfff", bg: "#3b335a" },
  role: { label: "Roles", fg: "#d8cfff", bg: "#3b335a" },
  "host-only": { label: "Host only", fg: "#ffe3aa", bg: "#493d2b" },
  map: { label: "Map", fg: "#86edd1", bg: "#1c4041" },
  cosmetic: { label: "Cosmetics", fg: "#a6dfff", bg: "#1a3958" },
  library: { label: "Library", fg: "#c6cde4", bg: "#2e334c" },
  loader: { label: "Loader", fg: "#c6cde4", bg: "#2e334c" },
};
