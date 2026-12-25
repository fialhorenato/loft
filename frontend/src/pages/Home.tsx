import { lazy, Suspense, type RefObject, useCallback, useEffect, useLayoutEffect, useMemo, useRef, useState } from "react";
import { Link, useLocation, useNavigate } from "react-router";
import { api } from "../lib/api";
import { useServerEvents, type ServerEvent } from "../lib/events";
import { cx } from "../lib/format";
import { useAgents } from "../hooks/lists";
import { useMedia } from "../hooks/useMedia";
import { pickGreeting } from "../lib/greetings";
import { flockAgent, flockCast, PHONE_TITLE } from "../lib/flock";
import type { DeliverySummary } from "../lib/specViews";
import type { FlockAgent } from "../components/AgentFlock";
import { ElasticPill } from "../components/ElasticPill";
import { ForYou } from "./home/ForYou";
import { LiveWork } from "./home/LiveWork";
import { ActiveProjects } from "./home/ActiveProjects";
import { Stats } from "./home/Stats";

// three.js loads only with the Home.
const AgentFlock = lazy(() => import("../components/AgentFlock"));

/** Under 700px the title is centred and the flock sits in two bands, above and below it. */
const PHONE = "(max-width: 699.98px)";

/** The space between the title's text and the flock on a wide screen: `{spacing.3xl}`. */
const TITLE_GAP = 32;

/** Where the title's text (its `data-title` parts) sits in `section`: how far its right edge is from the section's left,
 *  in pixels, and its top and bottom as shares of the section's height. Read again whenever a part or the section
 *  changes size, and once the fonts load; null until first read. */
function useTitleRoom(section: RefObject<HTMLElement | null>, phone: boolean) {
  const [room, setRoom] = useState<{ right: number; band: [number, number] } | null>(null);
  useLayoutEffect(() => {
    const el = section.current;
    if (!el) return;
    const parts = [...el.querySelectorAll<HTMLElement>("[data-title]")];
    const measure = () => {
      const box = el.getBoundingClientRect();
      const rects = parts.map((p) => p.getBoundingClientRect());
      if (!rects.length || !box.height) return;
      const right = Math.round(Math.max(...rects.map((r) => r.right)) - box.left);
      const round = (v: number) => Math.round(v * 1000) / 1000;
      const band: [number, number] = [round((Math.min(...rects.map((r) => r.top)) - box.top) / box.height), round((Math.max(...rects.map((r) => r.bottom)) - box.top) / box.height)];
      setRoom((r) => (r && r.right === right && r.band[0] === band[0] && r.band[1] === band[1] ? r : { right, band }));
    };
    const sized = new ResizeObserver(measure);
    sized.observe(el);
    for (const p of parts) sized.observe(p);
    let live = true;
    document.fonts?.ready.then(() => live && measure());
    measure();
    return () => {
      live = false;
      sized.disconnect();
    };
  }, [section, phone]);
  return room;
}

/** "Thursday, Dec 3 · 6 agents working". */
function eyebrowText(now: Date, working: number) {
  const day = now.toLocaleDateString("en-US", { weekday: "long", month: "short", day: "numeric" });
  return `${day} · ${working} agent${working === 1 ? "" : "s"} working`;
}

/** The Deliveries, for the flock's tooltips and Stalled dots and Active projects: null until first read (none when that
 *  fails), then read again (debounced) on a Delivery event. */
function useDeliveries() {
  const [all, setAll] = useState<DeliverySummary[] | null>(null);
  const timer = useRef<ReturnType<typeof setTimeout> | null>(null);
  const load = useCallback(() => {
    api.deliverySummaries().then(setAll).catch(() => setAll((a) => a ?? []));
  }, []);
  useEffect(() => {
    load();
    return () => {
      if (timer.current) clearTimeout(timer.current);
    };
  }, [load]);
  useServerEvents(
    useCallback(
      (e: ServerEvent) => {
        if (e.type !== "delivery" && e.type !== "resync") return;
        if (timer.current) clearTimeout(timer.current);
        timer.current = setTimeout(load, 800);
      },
      [load],
    ),
  );
  return all;
}

/** Home: the greeting, the Overview / Stats switch and the agent flock over the Home's backdrop, then the tab. Overview
 *  (`/`) starts with For you; Stats lives at `/stats`. */
export default function HomePage() {
  const { pathname } = useLocation();
  const stats = pathname === "/stats";
  const navigate = useNavigate();
  const phone = useMedia(PHONE);
  const agents = useAgents().items;
  const deliveries = useDeliveries();
  const [greeting] = useState(pickGreeting);
  const [scroller, setScroller] = useState<HTMLDivElement | null>(null);
  const hero = useRef<HTMLElement>(null);
  const title = useTitleRoom(hero, phone);

  const working = (agents ?? []).filter((a) => a.running).length;
  const flock = useMemo<FlockAgent[]>(() => {
    const all = (agents ?? []).map((a) => flockAgent(a, deliveries ?? []));
    // Working agents first: they take the larger, nearer spots.
    return flockCast([...all.filter((a) => a.working), ...all.filter((a) => !a.working)], phone);
  }, [agents, deliveries, phone]);

  return (
    <div ref={setScroller} className="h-full overflow-y-auto">
      <div className="motion-calm relative">
        {/* The Home's backdrop: a hairline grid fading downward, a lime glow with a touch of info at the top right, both drifting slowly. */}
        <div aria-hidden className="pointer-events-none absolute inset-x-0 top-0 h-[900px] overflow-hidden">
          <div className="hairline-grid absolute inset-0 [mask-image:linear-gradient(to_bottom,black,transparent)]" />
          <div className="glow-drift-lime absolute -top-40 right-[-10%] h-[420px] w-[620px] rounded-full bg-[radial-gradient(closest-side,rgb(200_242_109/0.13),transparent)] blur-2xl" />
          <div className="glow-drift-info absolute -top-20 right-[25%] h-[300px] w-[400px] rounded-full bg-[radial-gradient(closest-side,rgb(140_184_255/0.07),transparent)] blur-2xl" />
        </div>

        <section ref={hero} className="relative mx-auto max-w-[1600px] px-5 max-md:px-4">
          {/* On a wide screen the flock takes the space the title's text leaves free (the right half until it's measured). */}
          <div className={cx("absolute", phone ? "inset-0" : "inset-y-0 right-0")} style={phone ? undefined : { left: title ? title.right + TITLE_GAP : "50%" }}>
            <Suspense fallback={null}>
              <AgentFlock
                agents={flock}
                phone={phone}
                title={title?.band ?? PHONE_TITLE}
                scroller={scroller}
                onOpen={(id) => navigate(`/agents/${encodeURIComponent(id)}`)}
              />
            </Suspense>
          </div>
          <div className={cx("relative z-10 animate-rise", phone ? "flex flex-col items-center pb-36 pt-40 text-center" : "max-w-[50%] pb-14 pt-24")}>
            <div className="eyebrow mb-4">
              <span data-title className="inline-block">
                {eyebrowText(new Date(), working)}
              </span>
            </div>
            <h1 className="text-balance font-serif text-[52px] leading-[1.02] tracking-[-0.02em] text-fg max-[700px]:text-[36px]">
              {/* each half stays whole, so lines only break between them */}
              <span data-title className="inline-block">
                {greeting[0]}
              </span>{" "}
              <em data-title className="inline-block text-accent">
                {greeting[1]}
              </em>
            </h1>
            <Segmented
              className="mt-8"
              active={stats ? 1 : 0}
              tabs={[
                { to: "/", label: "Overview" },
                { to: "/stats", label: "Stats" },
              ]}
            />
          </div>
        </section>

        <div className="relative mx-auto max-w-[1600px] px-5 pb-12 max-md:px-4">
          {stats ? (
            <Stats />
          ) : (
            // For you over Active projects on the left, Live work on the right; phones stack For you, Live work, Active
            // projects. The second row takes Live work's extra height, so Active projects sits right under For you.
            <div className="grid items-start gap-6 lg:grid-cols-2 lg:grid-rows-[auto_1fr]">
              <ForYou className="min-w-0" />
              <LiveWork className="min-w-0 lg:col-start-2 lg:row-span-2 lg:row-start-1" style={{ animationDelay: "70ms" }} />
              <ActiveProjects className="min-w-0 lg:col-start-1" deliveries={deliveries} style={{ animationDelay: "140ms" }} />
            </div>
          )}
        </div>
      </div>
    </div>
  );
}

/** A `segmented` switch of links with the elastic active pill. Part of the title, so the flock keeps clear. */
function Segmented({ tabs, active, className }: { tabs: { to: string; label: string }[]; active: number; className?: string }) {
  return (
    <nav data-title aria-label="Home" className={cx("relative inline-flex items-center rounded-full border border-line bg-ink-900 p-0.5", className)}>
      <ElasticPill className="inset-y-0.5 bg-white/10" />
      {tabs.map((t, i) => (
        <Link
          key={t.to}
          to={t.to}
          data-tab
          aria-current={i === active ? "page" : undefined}
          className={cx("hit-44 rounded-full px-4 py-1.5 text-[13.5px] transition-colors", i === active ? "text-fg" : "text-fg-3 hover:text-fg")}
        >
          {t.label}
        </Link>
      ))}
    </nav>
  );
}
