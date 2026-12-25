---
version: alpha
name: Loft
description: >
  A dark, quiet command center. Near-black ink surfaces, warm off-white text, one
  spring-green accent, a serif for big moments and a mono for every number.
colors:
  ink-950: "#08090a"
  ink-900: "#0d0e10"
  ink-850: "#121316"
  ink-800: "#17191c"
  ink-700: "#212328"
  ink-600: "#2c2f35"
  line: "rgba(255, 255, 255, 0.07)"
  line-strong: "rgba(255, 255, 255, 0.12)"
  fg: "#eceae4"
  fg-2: "#a9a8a3"
  fg-3: "#85857f"
  accent: "#c8f26d"
  accent-dim: "#8fb04a"
  seq-0: "#17191c"
  seq-1: "#2e3a1c"
  seq-2: "#4f6a26"
  seq-3: "#86b33a"
  seq-4: "#c8f26d"
  good: "#5fd4b8"
  warn: "#f2c46d"
  bad: "#f27d6d"
  info: "#8cb8ff"
  merged: "#b99bff"
  series-user: "#78a326"
  series-auto: "#8c7cf0"
  chart-1: "#b8e05a"
  chart-2: "#4da3ff"
  chart-3: "#ff8a5c"
  chart-4: "#2ec4a6"
  chart-5: "#a78bfa"
  chart-other: "#4a4d54"
typography:
  display:
    fontFamily: Instrument Serif
    fontSize: 52px
    lineHeight: 1.02
    letterSpacing: -0.02em
  title-serif:
    fontFamily: Instrument Serif
    fontSize: 34px
    lineHeight: 1
    letterSpacing: -0.02em
  stat:
    fontFamily: Instrument Serif
    fontSize: 40px
    lineHeight: 1
  page-title:
    fontFamily: Geist
    fontSize: 20px
    fontWeight: 500
    letterSpacing: -0.01em
  card-title:
    fontFamily: Geist
    fontSize: 16px
    fontWeight: 500
    letterSpacing: -0.01em
  body:
    fontFamily: Geist
    fontSize: 13.5px
    lineHeight: 1.5
  body-sm:
    fontFamily: Geist
    fontSize: 12.5px
    lineHeight: 1.45
  chat:
    fontFamily: Geist
    fontSize: 14px
    lineHeight: 1.625
  label:
    fontFamily: Geist
    fontSize: 13px
  meta:
    fontFamily: Geist Mono
    fontSize: 11px
  mono:
    fontFamily: Geist Mono
    fontSize: 12px
  eyebrow:
    fontFamily: Geist Mono
    fontSize: 10.5px
    letterSpacing: 0.14em
rounded:
  sm: 4px
  lg: 8px
  xl: 12px
  2xl: 16px
  full: 9999px
spacing:
  xs: 4px
  sm: 8px
  md: 12px
  lg: 16px
  xl: 20px
  2xl: 24px
  3xl: 32px
  gutter: 20px
  page-max: 1600px
components:
  panel:
    backgroundColor: "{colors.ink-850}"
    borderColor: "{colors.line}"
    rounded: "{rounded.2xl}"
    padding: "{spacing.xl}"
  button-primary:
    backgroundColor: "{colors.accent}"
    textColor: "{colors.ink-950}"
    typography: "{typography.label}"
    rounded: "{rounded.full}"
    padding: 6px 14px
  button-secondary:
    backgroundColor: "{colors.ink-800}"
    borderColor: "{colors.line-strong}"
    textColor: "{colors.fg}"
    typography: "{typography.label}"
    rounded: "{rounded.full}"
    padding: 6px 12px
  button-ghost:
    backgroundColor: transparent
    textColor: "{colors.fg-2}"
    typography: "{typography.label}"
    rounded: "{rounded.full}"
    padding: 6px 10px
  chip:
    borderColor: "{colors.line}"
    textColor: "{colors.fg-2}"
    typography: "{typography.meta}"
    rounded: "{rounded.full}"
    padding: 2px 8px
  eyebrow:
    textColor: "{colors.fg-3}"
    typography: "{typography.eyebrow}"
  input:
    backgroundColor: "{colors.ink-850}"
    borderColor: "{colors.line-strong}"
    textColor: "{colors.fg}"
    typography: "{typography.body}"
    rounded: "{rounded.xl}"
    padding: 8px 12px
  segmented:
    backgroundColor: "{colors.ink-900}"
    borderColor: "{colors.line}"
    rounded: "{rounded.full}"
    padding: 2px
  segmented-active:
    backgroundColor: "rgba(255, 255, 255, 0.10)"
    textColor: "{colors.fg}"
    rounded: "{rounded.full}"
  nav-tab:
    textColor: "{colors.fg-3}"
    typography: "{typography.body-sm}"
    rounded: "{rounded.full}"
    padding: 6px 12px
  stat-tile:
    backgroundColor: "{colors.ink-850}"
    typography: "{typography.stat}"
    padding: 16px 20px
  meter:
    backgroundColor: "{colors.ink-700}"
    rounded: "{rounded.full}"
    height: 6px
  skeleton:
    backgroundColor: "{colors.ink-800}"
    rounded: "{rounded.lg}"
  tooltip:
    backgroundColor: "{colors.ink-800}"
    borderColor: "{colors.line-strong}"
    typography: "{typography.meta}"
    rounded: "{rounded.lg}"
  run-indicator:
    textColor: "{colors.fg-2}"
    typography: "{typography.mono}"
  msg-act:
    backgroundColor: transparent
    textColor: "{colors.fg-3}"
    rounded: "{rounded.full}"
    height: 28px
    padding: 0 8px
  board-canvas:
    backgroundColor: "{colors.ink-900}"
    borderColor: "{colors.line}"
  board-frame:
    backgroundColor: "{colors.ink-950}"
    borderColor: "{colors.line}"
    rounded: "{rounded.2xl}"
    padding: "{spacing.xl}"
    width: 600px
  far-card:
    backgroundColor: "{colors.ink-850}"
    borderColor: "{colors.line-strong}"
    textColor: "{colors.fg}"
    typography: "{typography.page-title}"
    rounded: "{rounded.xl}"
    height: 60px
  state-mark:
    textColor: "{colors.ink-950}"
    size: 22px
  zoom-control:
    backgroundColor: "{colors.ink-800}"
    borderColor: "{colors.line-strong}"
    textColor: "{colors.fg-2}"
    typography: "{typography.meta}"
    rounded: "{rounded.full}"
    padding: 3px
---

# Loft

## Overview

Loft is the user's local developer command center: agents, projects, issues and Deliveries
on one dark screen. The look is quiet and dense: near-black ink, warm off-white text, one
spring-green accent used sparingly, hairline borders instead of shadows. One file covers the
web, iOS and Mac; the native apps copy these values into their Swift themes, so a value changes
here first.

## Colors

- Surfaces step up from `{colors.ink-950}` (page) to `{colors.ink-850}` (panels, cards, stat
  tiles, inputs, the composer) and `{colors.ink-800}` / `{colors.ink-700}` (buttons, raised rows,
  hover: a card on a panel surface hovers to `{colors.ink-800}`). `{colors.ink-900}` is the
  recessed track of segmented controls inside panels. Inputs on a panel stand out by their
  `{colors.line-strong}` border. `{colors.ink-600}` is the scrollbar.
- Borders are white at low alpha: `{colors.line}` by default, `{colors.line-strong}` for
  controls and inputs.
- Text has three levels: `{colors.fg}` for content, `{colors.fg-2}` for secondary text,
  `{colors.fg-3}` for meta and labels.
- `{colors.accent}` is the only accent: the primary action of an item or section, the active
  thing, links, the live dot, focus rings and selection. Never use it for status.
- Status colours are reserved and always paired with an icon or a word:
  `{colors.good}` done or clean, `{colors.warn}` waiting on someone, `{colors.bad}` stalled,
  failed or blocked, `{colors.info}` informational, `{colors.merged}` merged.
- Status green (`{colors.good}`) is a cool mint so it never reads as the lime accent.
- In light mode (iPhone and Mac), text in `{colors.good}`, `{colors.warn}` or `{colors.bad}` uses
  its darker ink, so it reads on white; standalone dots, icons and fills stay bright.
- Project cards' 26-week sparklines use `{colors.seq-2}`, with the current week in
  `{colors.seq-3}`.
- Charts: one series uses the `seq` ramp (`{colors.seq-1}` to `{colors.seq-4}`); two series
  use `{colors.series-user}` and `{colors.series-auto}`. Three or more (projects, agents) use
  `{colors.chart-1}` to `{colors.chart-5}` in that fixed order, and the sixth and later fold into
  `{colors.chart-other}`. An entity keeps its colour when a filter changes the series. These
  are for chart marks only, never text or status.
- The web is dark only. The iPhone and Mac add a light appearance with the same warm greys
  inverted; it follows the system.

## Typography

- Geist for UI text, Geist Mono for every number, time, id, path and chip. Instrument Serif
  only for display moments: the Home greeting (`{typography.display}`), page titles set in
  serif (`{typography.title-serif}`) and the numbers in stat tiles (`{typography.stat}`, the
  KPIs). Nowhere else.
- Buttons are `{typography.label}` (13px); chat messages are `{typography.chat}`.
- Section labels are `{typography.eyebrow}`: mono, uppercase, wide tracking, `{colors.fg-3}`.
- Numbers use tabular figures.

## Layout

- Pages sit in a centered column up to `{spacing.page-max}` wide with a `{spacing.gutter}`
  side gutter (16px on phones). Focused pages (Needs you, settings) use 900px.
- A 4px grid: gaps of `{spacing.sm}` inside rows, `{spacing.2xl}` between panels.
- Grids collapse to one column on phones, keeping the reading order, with no horizontal page
  scroll. The Agents page has three columns on wide screens (agent list, chat, side panel).
- Stat strips are tiles separated by 1px `{colors.line}` gaps inside one rounded frame.
- The Live view is the one page outside the centered column: under its page header, a
  `board-canvas` runs edge to edge and down to the bottom of the window, and the page itself
  doesn't scroll. Its phone layout starts under 640px.

## Elevation & Depth

Flat. Depth comes from surface steps and hairline borders, not shadows. Only floating
things (tooltips, menus, dialogs) get a shadow and a backdrop blur; modals sit over a dimmed
page. The header is `{colors.ink-950}` at 80% with a blur. A very faint film grain sits over
everything.
The Home's top band (greeting and the panels under it) sits on a hairline grid that fades
downward and a soft lime glow, with a hint of `{colors.info}`, in the top-right corner; panels
there are slightly translucent with a light backdrop blur. Only the Home uses this backdrop.
On its right half, the team's agent stickers float in a three.js scene (the agent flock): each
sticker is a high-resolution texture on a plane at its own depth. The flock fills the space the title leaves
free, inset about 10% toward its centre (same layout, same sticker sizes). Working agents are
larger, with a `{colors.accent}` dot (`{colors.bad}` when Stalled). Idle agents are smaller, in
their own colours, at 35% opacity. The cursor pushes them gently and they tilt slightly toward it; scrolling the page
kicks them along, the nearer ones more, swaying and tilting, and they spring back to their
places.

## Shapes

Pills (`{rounded.full}`) for buttons, chips, tabs and segmented controls; `{rounded.2xl}`
for panels and cards; `{rounded.xl}` for inputs, rows and inner frames; `{rounded.lg}` for
skeletons and small boxes.

## Motion & Micro-interaction

- Panels rise in (6px, 0.5s, ease-out) on first load.
- Live things pulse softly (a 2s pulse on a dot). The one thing that turns is the
  `run-indicator`'s ✻ while an agent works.
- Avatars are stickers: they tilt and grow a little under the cursor.
- Loading uses `skeleton` blocks shaped like the content, shimmering from `{colors.ink-800}`
  to `{colors.ink-700}`, not spinners (see "Never a frozen screen" below).
- Page load: skeletons, then panels rise one by one (70ms apart). Numbers in stat tiles count
  up from 0 (0.7s, ease-out); meters and segmented progress bars fill from the left, segment
  by segment; heatmap cells light column by column.
- Charts: bars grow from the baseline (0.5s, ease-out, 30ms between bars); lines and
  sparklines draw left to right (0.6s); a 100% share bar opens from the left. Switching a
  segmented view (Days / Weeks, Runs / Cost) morphs the marks in 0.25s. Hovering a mark or a
  legend entry dims the other series to about 40% and shows a mono `tooltip`.
- Actions: a pending button breathes (opacity pulse) until the server answers; a resolved row
  slides out and collapses, counts update, and a short toast confirms. A running segment of a
  Delivery's progress bar carries a slow light sweep; a Stalled dot pulses.
- Hover: rows get a 2.5% white fill and an accent title; avatars tilt like stickers.
- Every `segmented` control (the header's `nav-tab`s, a page's tabs, sort orders, Days / Weeks)
  moves its active pill the same elastic way: switching tabs, the edge in front runs first and
  the one behind follows 110ms later, each edge 420ms with a slight rebound
  (`cubic-bezier(.34, 1.45, .5, 1)`), so for a moment the pill stretches between the two tabs
  and then gathers on the new one. Going left, the delay flips; a jump over several tabs trails
  by the same 110ms. On first render the pill is already in place; a resize moves it without
  animating; on a route with no tab (the Home) the header's pill fades out, and fades back in
  on the next tab without stretching. Under `prefers-reduced-motion` it just changes place.
- The Home's two glows (lime and the hint of `{colors.info}`) drift slowly on a ~60s loop,
  moving and scaling a little with CSS transforms, at the same intensity.
- The agent flock drifts slowly. Its tilt follows the cursor smoothly and stays small, so the
  stickers never distort. The sticker under the cursor holds still and grows to 108%.
- Scrolling kicks the flock along with a spring: the scroll's tilt and sway stay small, a fast
  or long scroll never throws a sticker away, and the stickers settle back on their spots
  once the scroll stops.
- On the `board-canvas`, Fit and zoom to a team glide for 240ms (ease-out); panning and
  zooming by hand follow the pointer with no easing.
- Under `prefers-reduced-motion`, nothing animates: every element renders in its final state,
  the flock included, and the board jumps to its new view.

## Voice & Content Strategy

- English, short, plain, present tense. Sentence case for titles and buttons ("New project",
  "See all").
- Use the glossary's terms (GLOSSARY.md): Delivery, Needs you, Project, Project page, Stalled,
  Waiting for CI.
- Empty states say what is missing and what will show up there, in one or two lines.
- Errors say what failed in plain words, then what to do.
- One short hint per field at most; longer explanations go behind the (?) help.
- Times are relative ("12m", "3h ago") in mono.

## Components

- `panel`: the container for every section and card.
- `button-primary`: one per item or section, the main action. `button-secondary` for the
  rest, `button-ghost` for low-weight actions and "See all" links. Disabled is 40% opacity.
- `input`: a field on `{colors.ink-850}`, with an accent-tinted border and ring on focus.
- `chip`: small mono facts (branch, ids, counts, states).
- `eyebrow`: the uppercase mono label above a section.
- `segmented` with `segmented-active`: switches between views (sort order, Days / Weeks).
- `nav-tab`: the header's navigation and a page's tabs; the active one gets a white 8% fill.
- `stat-tile`: a label (`{typography.eyebrow}`), a serif value and a mono sub-line.
- `meter`: a thin progress bar, filled with `{colors.accent}` or a status colour.
- `tooltip`: chart values on hover, mono.
- `skeleton`: a shimmering block drawn where the real value will appear.
- `run-indicator`: the chat's live line while work runs: a turning `{colors.accent}` ✻, a
  ticking timer and what is happening ("✻ 1m 55s · Writing…"); "✻ Done in 2m 23s" after.
- `msg-act`: a message's actions, 28px ghost pills with a 44px hit area on a phone.
- `hit-44`: a small control's 44px hit area on a phone, an invisible 44px box centered on it. Phone means
  width < 48rem (`max-md:`) everywhere, never `pointer-coarse:`, so every touch size changes at the same
  width. The box reaches past the control and must not reach another one: a control narrower or
  shorter than 44px gets a 44px slot, or its neighbours sit 44px apart centre to centre (the chat
  header's actions, a memory's actions, the (?) help's 32px slot plus a 6px gap).
- `board-canvas`: the Live view's ground: `{colors.ink-900}` with a grid of 1px dots (white at
  8%, 22px apart at 100%, hidden under 40%) and a `{colors.line}` top border. Scroll or drag
  moves what is on it; ⌘/Ctrl-scroll or pinch zooms around the pointer. Everything on it
  scales except a `board-frame`'s caption and the `zoom-control`.
- `board-frame`: a team on the board: `{colors.ink-950}` at 72%, a `{colors.line}` border,
  `{rounded.2xl}`, `{spacing.xl}` padding, 600px wide (on a phone: `{spacing.lg}` padding, 372px
  wide). The Lead is its `Sticker` alone at 72px, top left, with no box, its `state-mark` on
  its top-right corner and its name and activity in the browser's tooltip; on a phone, where
  nothing hovers, it is 56px with its name and state `chip` beside it. Hub lines run from the
  sticker to the cards that are working (`{colors.line-strong}`), need you (`{colors.warn}`) or
  failed (`{colors.bad}`). The frame's caption sits above its top-left corner and never scales:
  the team's name in `{typography.label}` (weight 500, `{colors.fg}`), then its counts in
  `{typography.meta}`, each after a 6px dot ("4 working" in `{colors.accent}`, "1 needs you" in
  `{colors.warn}`, "1 error" in `{colors.bad}`). Narrower than 250px on screen, the counts drop
  their words, and the name truncates first.
- `far-card`: an agent's card while the board is under 60%: its `Sticker` at 46px and its name
  in `{typography.page-title}`, in the near card's size and place (60px high, `{rounded.xl}`).
  The state is the card itself, with its `state-mark` at the right end: Needs you is filled
  `{colors.warn}` and Error filled `{colors.bad}`, both with `{colors.ink-950}` text; Working has
  a 2px `{colors.accent}` border at 60%; Waiting keeps the near card's surface with its name in
  `{colors.fg-2}`; Idle is at 50% opacity with no mark. Its tooltip and accessible name carry
  the whole line ("Kiln Dev, Needs you: Asks to run gh pr merge").
- `state-mark`: the icon that pairs a state's colour where its word has no room: an exclamation
  mark in a circle for Needs you, a warning triangle for Error, a pulsing `{colors.accent}` dot
  for Working, a hollow `{colors.fg-3}` ring for Waiting, nothing for Idle. On a `far-card` it is
  22px in `{colors.ink-950}` on the fill, or a 14px dot. On the Lead's sticker it is a badge: a
  22px disc of the state's colour with the glyph in `{colors.ink-950}` (a 12px dot for Working
  and Waiting), ringed 3px in `{colors.ink-950}`, and 1.5 times that while the board is far.
- `zoom-control`: the board's floating pill, 16px from the bottom right: − , the percentage
  (`{typography.meta}`; a click goes to 100%), + , a hairline, then the fit icon with the word
  "Fit" (`{typography.body-sm}`, `{colors.fg}`). Its buttons are 30px in a 36px pill, on
  `{colors.ink-800}` with a `{colors.line-strong}` border and the shadow floating things get. On
  a phone it is "Fit" alone, 44px high.
- `Sticker`: an agent's face (its avatar SVG with a white die-cut border, and the hat on the
  Lead). Wherever an agent is named in a row, its sticker replaces a plain dot; clicking it
  opens the agent.

## Do's and Don'ts

- **Never a frozen screen.** Wherever the user waits (an agent thinking, a round being
  prepared, a scan, a request), the screen shows that work is going on: a `run-indicator` when
  an agent works, `skeleton` blocks where content will appear, each part filling in as its
  answer arrives, and one line saying what is happening for long work instead of a spinner per
  row. A static icon or text alone isn't enough, and a wait that stopped says so instead of
  spinning forever.
- Do keep one primary (accent) action per item or section.
- Do pair every status colour with an icon or a word.
- Do show numbers, times and ids in mono.
- Don't use the serif outside the Home greeting, serif page titles and stat tile numbers.
- Don't add shadows to panels or cards, or use gradients for depth (the Home backdrop is the
  one exception).
- Don't add new colours outside these tokens. Ask in a UI grill first.
- Don't copy a value by hand into Swift without matching it here.
