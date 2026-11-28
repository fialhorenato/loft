import { useEffect, useSyncExternalStore } from "react";
import { api, type Info } from "../lib/api";
import { onConnection } from "../lib/events";
import { machine, offered, onMac, simulatorPage, type Offered } from "../lib/platform";
import { createSharedValue } from "../lib/sharedValue";

/** Whether this page was built on a Mac (vite.config.ts), which is the server's system until `/api/info` says. */
declare const __LOFT_BUILT_ON_MAC__: boolean;
const BUILT_ON_MAC = __LOFT_BUILT_ON_MAC__;

// `/api/info`, read once per page load and shared by every component. A failed read (the backend restarting at page
// load, a flaky network) is retried each time the live event stream opens.
const info = createSharedValue(() => api.info());
let attached = false;

/** `/api/info` once it has answered, for every component that reads it. */
export function useInfo(): Info | null {
  useEffect(() => {
    if (!attached) {
      attached = true;
      onConnection((live) => live && info.ensure());
    }
    info.ensure();
  }, []);
  return useSyncExternalStore(info.subscribe, info.get);
}

/** Reads `/api/info` again, for a value that changes while Loft runs (whether a GitHub token is set). */
export const reloadInfo = () => info.reload();

/** The Mac-only features the server offers; until it says, all of them on a Mac and none elsewhere. */
export function useOffered(): Offered {
  return offered(useInfo(), BUILT_ON_MAC);
}

/** What `/simulator` shows (see `simulatorPage`). */
export function useSimulatorPage() {
  return simulatorPage(useInfo(), BUILT_ON_MAC);
}

/** "Mac" on a Mac, "computer" elsewhere: the machine Loft runs on, as the interface names it ("this Mac"). */
export function useMachine(): string {
  return machine(onMac(useInfo(), BUILT_ON_MAC));
}
