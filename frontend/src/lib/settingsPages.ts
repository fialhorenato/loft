/** Settings' six pages, in list order, each with the cards it holds (each card's id is its `#hash`). */
export const SETTINGS_PAGES = [
  { id: "general", label: "General", about: "Where Loft finds your work and how its agents behave.", cards: ["general", "agents", "handoffs", "top-bar"] },
  { id: "updates", label: "Updates & backups", about: "How Loft updates itself, and where its backups go.", cards: ["updates", "backups"] },
  { id: "accounts", label: "Accounts", about: "The logins Loft runs on: Claude and GitHub, and what they cost.", cards: ["claude-login", "github", "spend"] },
  { id: "mac", label: "This Mac", about: "Disk, voice and macOS permissions on the Mac that runs Loft.", cards: ["workspaces", "voice", "mac-access"] },
  { id: "devices", label: "Other devices", about: "Reaching Loft from your iPhone, another browser or a terminal.", cards: ["https", "push", "herdr"] },
  { id: "shortcuts", label: "Shortcuts", about: "Keyboard shortcuts in this browser.", cards: ["shortcuts"] },
] as const;
export type SettingsPageId = (typeof SETTINGS_PAGES)[number]["id"];

/** A page of Settings; `/settings` opens the first, General. */
export const settingsHref = (page: SettingsPageId = "general") => `/settings/${page}`;

/** The page that holds card `id` (an old `/settings#<id>` link), if any. The old Preferences card's settings now
 *  start on General. */
export function settingsPageOf(id: string): SettingsPageId | undefined {
  if (id === "preferences") return "general";
  return SETTINGS_PAGES.find((p) => (p.cards as readonly string[]).includes(id))?.id;
}
