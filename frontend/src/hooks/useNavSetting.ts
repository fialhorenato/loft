import { useEffect, useState } from "react";
import { api, type Settings } from "../lib/api";
import { SETTINGS_SAVED } from "../pages/Settings";

// The settings request in flight: the navbar's switches and Home's Live work mount together and share one.
let loading: ReturnType<typeof api.settings> | null = null;

/** A setting of the top bar (the Simulator tab, the readings in the bar): null until the settings load (off
 *  if they can't), then kept current when Settings saves. */
export function useNavSetting(key: "show_simulator" | "readings_in_bar") {
  const [on, setOn] = useState<boolean | null>(null);
  useEffect(() => {
    loading ??= api.settings().finally(() => (loading = null));
    loading.then((v) => setOn(!!v.settings[key])).catch(() => setOn(false));
    const onSaved = (e: Event) => setOn(!!(e as CustomEvent<Settings>).detail[key]);
    window.addEventListener(SETTINGS_SAVED, onSaved);
    return () => window.removeEventListener(SETTINGS_SAVED, onSaved);
  }, [key]);
  return on;
}
