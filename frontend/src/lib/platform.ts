/** The Mac-only features (see the glossary): the web app shows each one only when `/api/info` lists it, which the
 * backend does when it runs on a Mac. No imports, so `node --test` can load it.
 *
 * Until `/api/info` answers, the page goes by the system it was built on: Loft builds its web app on the machine that
 * serves it (setup.sh, the auto-update), so a Mac's page shows its Mac-only features from the first paint and a Linux
 * or Windows page never shows them, not even for an instant. A server too old to name its platform (the old backend
 * serving the new page until the restart after an update) counts the same way: on a Mac it offers everything.
 *
 * Voice is gated the same way but isn't Mac-only any more: servers list it on every system (Whisper on Windows and Linux). */

export const MAC_ONLY = ["simulator", "voice", "mac_access", "terminal_login", "herdr"] as const;
export type MacOnly = (typeof MAC_ONLY)[number];
export type Offered = Record<MacOnly, boolean>;
export type PlatformInfo = { platform?: string; features?: string[] } | null;

/** Whether the server runs on a Mac: what `/api/info` says, or else whether this page was built on one. */
export function onMac(info: PlatformInfo, builtOnMac: boolean): boolean {
  return info?.platform ? info.platform === "macos" : builtOnMac;
}

/** Which Mac-only features the server offers: the ones `/api/info` lists, or all of them on a Mac until it says. */
export function offered(info: PlatformInfo, builtOnMac: boolean): Offered {
  const listed = info?.platform ? new Set(info.features ?? []) : null;
  return Object.fromEntries(MAC_ONLY.map((f) => [f, listed ? listed.has(f) : builtOnMac])) as Offered;
}

/** What `/simulator` shows: the Simulator where it's offered, a "Mac-only" note once the server has said it isn't,
 * and nothing while that's still unknown. */
export function simulatorPage(info: PlatformInfo, builtOnMac: boolean): "show" | "mac_only" | "wait" {
  if (offered(info, builtOnMac).simulator) return "show";
  return info ? "mac_only" : "wait";
}

/** What the interface calls the machine Loft runs on: "Mac" there, "computer" elsewhere ("this computer"). */
export const machine = (mac: boolean) => (mac ? "Mac" : "computer");
