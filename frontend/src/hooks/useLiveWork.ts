import { useCallback, useEffect, useRef, useState } from "react";
import { api, type Agent } from "../lib/api";
import { useLiveConnection, useServerEvents, type ServerEvent } from "../lib/events";
import { loadError } from "../lib/forYou";
import type { LiveWork } from "../lib/liveWork";

/** `GET /api/deliveries/live`, kept live: read again (debounced) on a Delivery event, when an agent starts or ends a
 *  run, and on each (re)connect. `err` is the last read's failure while there's nothing to show. */
export function useLiveWork(agents: Pick<Agent, "id" | "running">[] | null) {
  const live = useLiveConnection();
  const [work, setWork] = useState<LiveWork | null>(null);
  const [err, setErr] = useState<string | null>(null);
  const timer = useRef<ReturnType<typeof setTimeout> | null>(null);
  const load = useCallback(() => {
    api
      .liveWork()
      .then((w) => {
        setWork(w);
        setErr(null);
      })
      .catch((e) => setErr(loadError(e)));
  }, []);
  const later = useCallback(() => {
    if (timer.current) clearTimeout(timer.current);
    timer.current = setTimeout(load, 400);
  }, [load]);
  useEffect(() => {
    if (live) load();
  }, [live, load]);
  useEffect(() => () => {
    if (timer.current) clearTimeout(timer.current);
  }, []);
  useServerEvents(
    useCallback(
      (e: ServerEvent) => {
        if (e.type === "delivery" || e.type === "resync") later();
      },
      [later],
    ),
  );
  // An agent starting or ending a run moves it in or out of a Delivery's steps: not every status line.
  const runningKey = (agents ?? []).filter((a) => a.running).map((a) => a.id).sort().join(",");
  const seen = useRef<string | null>(null);
  useEffect(() => {
    if (seen.current !== null && seen.current !== runningKey) later();
    seen.current = runningKey;
  }, [runningKey, later]);
  return { work, err, load };
}
