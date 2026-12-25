import { useCallback, useEffect, useRef, useState } from "react";
import { Link, NavLink, useLocation } from "react-router";
import { Bookmark, Bot, FolderGit2, House, Inbox, ListTodo, Settings as SettingsIcon, Smartphone } from "lucide-react";
import { api, type UpdateStatus } from "../lib/api";
import { useServerEvents, type ServerEvent } from "../lib/events";
import { cx } from "../lib/format";
import { badgeText, badgeTitle, buttonCount, iconAction } from "../lib/needsYou";
import { readingsOf, type Reading } from "../lib/readings";
import { goKeys } from "../lib/shortcuts";
import { fmtClock } from "../lib/time";
import { unreadBadge, unreadCount, unreadTitle } from "../lib/unread";
import { updateNotice, updateView } from "../lib/updateFrom";
import { useNow } from "../lib/useNow";
import { useAgents } from "../hooks/lists";
import { useNavSetting } from "../hooks/useNavSetting";
import { useOffered } from "../hooks/useOffered";
import { useCloseNeedsYou } from "../pages/NeedsYou";
import { ElasticPill } from "./ElasticPill";
import { HelpMenu } from "./HelpMenu";
import { Tip } from "./HoverTip";
import { BarReadings, ReadingRing, ReadingRows, useSystem, useUsage } from "./Readings";
import { restartNote, UpdateRow, useUpdateStatus } from "./UpdateStatus";

function Logo() {
  // 8x8 pixel house
  const rows = ["...##...", "..####..", ".######.", "########", ".#....#.", ".#.##.#.", ".#.##.#.", ".######."];
  return (
    <svg viewBox="0 0 8 8" className="size-5" shapeRendering="crispEdges" aria-hidden>
      {rows.flatMap((r, y) => [...r].map((c, x) => (c === "#" ? <rect key={`${x}${y}`} x={x} y={y} width={1} height={1} fill="var(--color-accent)" /> : null)))}
    </svg>
  );
}

/** Agents with an Unread reply, kept live from any page; it also sets the browser tab title. */
function useUnreadCount() {
  const count = unreadCount(useAgents().items ?? []);
  useEffect(() => {
    document.title = unreadTitle(count);
  }, [count]);
  return count;
}

/** The Agents tab's Unread reply dot. Its own component so agent events re-render only the dot, not the bar. */
function UnreadDot() {
  const unread = useUnreadCount();
  if (!unread) return null;
  return (
    <span className="absolute -right-1 -top-2 flex h-3.5 min-w-3.5 items-center justify-center rounded-full bg-accent px-0.5 font-mono text-[9px] font-medium leading-none text-ink-950" title={`${unread} Unread repl${unread > 1 ? "ies" : "y"}`}>
      {unreadBadge(unread)}
    </span>
  );
}

/** The Issues tab: from an agent's page, on that agent's group (the Issues page turns `from` into it). */
function issuesLink(path: string): string {
  const id = /^\/agents\/([^/]+)/.exec(path)?.[1];
  return id ? `/issues?from=${encodeURIComponent(id)}` : "/issues";
}

/** Needs you, on every page: one count of what the user hasn't seen (on any client) plus every pending permission, in
 *  the warn tone; a quiet ghost button when nothing waits. Read from the list on (re)connect, as events sent while offline
 *  are lost, then again on each change to it. Below 768 px it's the icon with the count on its corner. It opens Needs
 *  you, and closes it when it's open. */
export function NeedsYouButton({ live }: { live: boolean }) {
  const { pathname } = useLocation();
  const close = useCloseNeedsYou();
  const [n, setN] = useState(0);
  // Only the latest answer counts: two events close together may answer out of order.
  const asked = useRef(0);
  const load = useCallback(() => {
    const mine = ++asked.current;
    return api.needsYouList().then((l) => mine === asked.current && setN(buttonCount(l.items))).catch(() => {});
  }, []);
  useEffect(() => {
    if (live) load();
  }, [live, load]);
  // A permission asked or answered counts at once; the list's own event follows within its 5 s tick.
  useServerEvents(useCallback((e: ServerEvent) => (e.type === "needs_you" || e.type === "permission") && void load(), [load]));
  const count = badgeText(n);
  const title = `Needs you: ${badgeTitle(n)}`;
  return (
    <Tip name={title}>
      <NavLink
        to="/needs-you"
        aria-label={title}
        data-needs-you-count={n}
        onClick={(e) => {
          if (iconAction(pathname) !== "close") return;
          e.preventDefault();
          close();
        }}
        className={({ isActive }) =>
          cx(
            "relative h-[30px] whitespace-nowrap max-md:w-[30px] max-md:justify-center max-md:border-transparent max-md:bg-transparent max-md:p-0",
            n ? "btn" : "btn-ghost text-fg-3",
            isActive && "bg-white/10 text-fg",
          )
        }
      >
        <Inbox className="size-3.5" />
        <span className="max-md:hidden">Needs you</span>
        {count && (
          <span className="flex h-[17px] min-w-[17px] items-center justify-center rounded-full bg-warn px-1 font-mono text-[10px] font-medium leading-none text-ink-950 max-md:absolute max-md:-right-1 max-md:-top-1 max-md:h-[15px] max-md:min-w-[15px] max-md:text-[9px]">
            {count}
          </span>
        )}
      </NavLink>
    </Tip>
  );
}

function Clock() {
  const now = useNow(1000);
  return <span className="font-mono text-[11px] tabular-nums tracking-normal">{fmtClock(new Date(now))}</span>;
}

/** The status pill: live (or offline), the session's ring wherever the meters aren't, and the update's notice
 *  with its dot. It opens the "This Mac" menu: the time, Loft, Update, the readings unless they're in the bar, and a
 *  link to Settings. `inBar`: the readings are meters in the bar, which they are from 1280 px only. Below 1440 with them in
 *  the bar, and below 1280 always, the notice keeps its dot and a word. */
export function StatusPill({ live, update, readings, inBar }: { live: boolean; update: UpdateStatus | null; readings: Reading[]; inBar: boolean }) {
  const [open, setOpen] = useState(false);
  const box = useRef<HTMLDivElement>(null);
  const btn = useRef<HTMLButtonElement>(null);
  useEffect(() => {
    if (!open) return;
    const close = (e: MouseEvent) => !box.current?.contains(e.target as Node) && setOpen(false);
    // Escape hands focus back to the pill, as MenuButton does.
    const esc = (e: KeyboardEvent) => {
      if (e.key !== "Escape") return;
      if (box.current?.contains(document.activeElement)) btn.current?.focus();
      setOpen(false);
    };
    document.addEventListener("mousedown", close);
    document.addEventListener("keydown", esc);
    return () => {
      document.removeEventListener("mousedown", close);
      document.removeEventListener("keydown", esc);
    };
  }, [open]);
  const view = update && updateView(update);
  // While it updates, the step it is on in place of "updating…" (its time is in the menu).
  const notice = update && updateNotice(update);
  const liveDot = cx("size-1.5 shrink-0 rounded-full", live ? "bg-good animate-pulse-soft" : "bg-bad");
  // The session's ring says at a glance when it's nearly used up, wherever the meters don't (all widths with the
  // readings in the menu, below 1280 with them in the bar).
  const session = readings.find((r): r is Reading & { pct: number } => r.key === "five_hour" && r.pct != null);
  const short = inBar ? "max-[90rem]:hidden" : "max-xl:hidden";
  const narrow = inBar ? "min-[90rem]:hidden" : "xl:hidden";
  return (
    // A long step ("failed building voice transcriber") truncates rather than push the bar off screen: its
    // first words, which say the most, stay; the tooltip has it all.
    <div ref={box} className="relative min-w-0 max-md:hidden">
      <button
        ref={btn}
        type="button"
        aria-haspopup="dialog"
        aria-expanded={open}
        aria-label={`This Mac: ${live ? "live" : "offline"}${session ? `, session ${session.value} used` : ""}${notice ? `, ${notice.label}` : ""}`}
        title={notice?.title}
        onClick={() => setOpen(!open)}
        className={cx(
          "flex h-[30px] min-w-0 max-w-full items-center gap-[7px] whitespace-nowrap rounded-full border px-[11px] font-mono text-[11px] transition-colors hover:border-line-strong hover:bg-ink-900 hover:text-fg-2",
          open ? "border-line-strong bg-ink-900 text-fg-2" : "border-line text-fg-3",
        )}
      >
        <span className={liveDot} />
        {live ? "live" : "offline"}
        {session && <ReadingRing r={session} className={inBar ? "xl:hidden" : undefined} />}
        {notice && (
          <>
            <span aria-hidden="true">·</span>
            <span className={cx("size-1.5 shrink-0 rounded-full", notice.dot)} />
            <span className={cx("min-w-0 truncate", short)} data-pill-label>{notice.label}</span>
            {/* Where the label doesn't fit, a word for it: the aria-label and the title have it all. */}
            <span className={narrow} aria-hidden="true" data-pill-word>{notice.word}</span>
          </>
        )}
      </button>
      {open && (
        <div role="dialog" aria-label="This Mac" className="absolute right-0 top-full z-50 mt-2 w-80 rounded-2xl border border-line-strong bg-ink-800/95 p-1.5 shadow-xl backdrop-blur">
          <div className="eyebrow flex items-baseline justify-between px-3 pb-1.5 pt-2.5">
            This Mac <Clock />
          </div>
          <div className="grid grid-cols-[74px_1fr_auto] items-center gap-x-2.5 px-3 py-2 text-[12.5px]">
            <span className="text-fg-3">Loft</span>
            <span className="flex items-center gap-1.5 text-fg-2">
              <span className={liveDot} />
              {live ? "Live" : "Reconnecting…"}
            </span>
            <span className="font-mono text-[11px] text-fg-2">{update && `runs ${update.current}`}</span>
          </div>
          {update && <UpdateRow s={update} live={live} />}
          {/* In the bar they show from 1280 px: below it, here. */}
          <ReadingRows readings={readings} className={inBar ? "xl:hidden" : undefined} />
          <div className="flex items-baseline justify-between gap-3 px-3 pb-1.5 pt-2 text-[12px] text-fg-3">
            {/* A failed or blocked update says why here, in place of the usual line (which isn't true then). */}
            {update && view && (update.phase === "error" || update.phase === "blocked") ? (
              <span data-update-reason className="line-clamp-2 min-w-0 whitespace-normal text-fg-2">{view.title}</span>
            ) : (
              // An available update installs only on the click, not when the agents are idle; a restart's note under the
              // Update row says why it hasn't happened.
              <span>{view && update && !restartNote(update) && (update.phase === "available" ? "This update waits for your click." : "Updates install when the agents are idle.")}</span>
            )}
            <Link to="/settings/updates" onClick={() => setOpen(false)} className="text-accent hover:underline">
              Settings
            </Link>
          </div>
        </div>
      )}
    </div>
  );
}

/** The top bar: the tabs (Home, Projects, Agents, Issues, Saved, and Simulator when its setting is on),
 *  then Needs you, the readings when they're in the bar, the status pill, Help and Settings. Below 1024 px the tabs are
 *  icons; below 768 the Home tab and the pill hide (the logo is Home, Help says whether Loft is connected). */
export function TopBar({ live }: { live: boolean }) {
  const location = useLocation();
  const offers = useOffered();
  const showSimulator = useNavSetting("show_simulator") && offers.simulator;
  const inBar = !!useNavSetting("readings_in_bar");
  const update = useUpdateStatus(live);
  const readings = readingsOf(useUsage(live), useSystem(live), Date.now());
  const tab = ({ isActive }: { isActive: boolean }) =>
    cx(
      "relative flex items-center gap-1.5 whitespace-nowrap rounded-full px-3 py-1.5 text-[13px] transition-colors max-lg:px-2 max-[24rem]:px-1.5",
      isActive ? "text-fg" : "text-fg-3 hover:text-fg",
    );
  const label = "max-lg:hidden";
  // Home's Overview and Stats are both the Home tab.
  const home = location.pathname === "/" || location.pathname === "/stats";
  // Live view has no tab: it opens from the Agents page, so the Agents tab stays lit.
  const agentsTab = location.pathname.startsWith("/agents") || location.pathname === "/live";
  return (
    <header className="sticky top-0 z-40 border-b border-line bg-ink-950/80 backdrop-blur-xl">
      <div className="mx-auto flex h-14 max-w-[1600px] items-center gap-6 px-5 max-md:gap-3 max-md:px-4 max-[21rem]:gap-2 max-[21rem]:px-3">
        <Link to="/" className="flex items-center gap-2.5" aria-label="Loft home">
          <Logo />
          <span className="text-[15px] font-medium tracking-tight max-md:hidden">loft</span>
        </Link>
        <nav aria-label="Main" className="relative flex items-center gap-1 rounded-full border border-line bg-ink-900 p-1 max-[24rem]:gap-0 max-[24rem]:p-0.5">
          {/* Off any tab's route (Needs you, Settings), the pill fades out. */}
          <ElasticPill className="inset-y-1 bg-white/[0.08] max-[24rem]:inset-y-0.5" />
          <Tip left name="Home" className="max-md:hidden">
            <Link to="/" className={tab({ isActive: home })} data-tab aria-label="Home" aria-current={home ? "page" : undefined}>
              <House className="size-3.5" /> <span className={label}>Home</span>
            </Link>
          </Tip>
          <Tip left name="Projects" keys={goKeys("/projects")}>
            <NavLink to="/projects" className={tab} data-tab aria-label="Projects">
              <FolderGit2 className="size-3.5" /> <span className={label}>Projects</span>
            </NavLink>
          </Tip>
          <Tip left name="Agents" keys={goKeys("/agents")}>
            <Link to="/agents" className={tab({ isActive: agentsTab })} data-tab aria-label="Agents" aria-current={agentsTab ? "page" : undefined}>
              {/* The dot sits on the icon so it still shows where the label hides; it reaches 4 px past the icon, inside the 6 px gap, so it never covers the label. */}
              <span className="relative">
                <Bot className="size-3.5" />
                <UnreadDot />
              </span>{" "}
              <span className={label}>Agents</span>
            </Link>
          </Tip>
          <Tip left name="Issues" keys={goKeys("/issues")}>
            <NavLink to={issuesLink(location.pathname)} className={tab} data-tab aria-label="Issues">
              <ListTodo className="size-3.5" /> <span className={label}>Issues</span>
            </NavLink>
          </Tip>
          <Tip left name="Saved">
            <NavLink to="/saved" className={tab} data-tab aria-label="Saved">
              <Bookmark className="size-3.5" /> <span className={label}>Saved</span>
            </NavLink>
          </Tip>
          {showSimulator && (
            <Tip left name="Simulator" keys={goKeys("/simulator")}>
              <NavLink to="/simulator" className={tab} data-tab aria-label="Simulator">
                <Smartphone className="size-3.5" /> <span className={label}>Simulator</span>
              </NavLink>
            </Tip>
          )}
        </nav>
        <div className="ml-auto flex min-w-0 items-center gap-2.5 whitespace-nowrap max-md:gap-4">
          <NeedsYouButton live={live} />
          {inBar && <BarReadings readings={readings} className="max-xl:hidden" bars={showSimulator ? "max-2xl:hidden" : "max-[90rem]:hidden"} />}
          <StatusPill live={live} update={update} readings={readings} inBar={inBar} />
          <HelpMenu live={live} update={update} />
          <Tip name="Settings" keys={goKeys("/settings")}>
            <NavLink to="/settings" aria-label="Settings" className={({ isActive }) => cx("rounded-full p-1.5 transition-colors", isActive ? "bg-white/[0.08] text-fg" : "text-fg-3 hover:text-fg")}>
              <SettingsIcon className="size-4" />
            </NavLink>
          </Tip>
        </div>
      </div>
    </header>
  );
}
