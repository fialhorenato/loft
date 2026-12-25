# Loft

A local command center where a team of Claude Code agents works on the user's projects, followed from the web and the iOS app.

## Agents and work

**Agent**:
A long-lived Claude Code worker with its own name, instructions, memory and workspace.
_Avoid_: Bot, assistant

**Group**:
A label that keeps agents together, such as Dineout or Loft. It owns no projects, folder or main project, and is never a repo or a place to publish: projects belong to each agent.
_Avoid_: Workspace, organisation

**Team**:
The agents of one group. A team has at most one Lead. A Delivery's team is the group's: its Lead hands out the tickets of any project the group's agents work in, any of its Devs can build them, and its reviewers review them. The Lead and the Devs are never taken from another group. A reviewer role (QA, Security, Code reviewer, Designer) the group lacks comes from the project: its agents in that role with no group first, else those of one other group, with a line in the spec's thread naming them and their group; when nobody in the project has the role, it's skipped, with a line in the spec's thread. Any other reviewer of another group can't give a verdict. Agents with no group keep the old rule: the team of a project is the agents that have it. On a group's Delivery they fill in only a role the group lacks. A Delivery's group is its planner's; one nobody planned (a spec from another Loft or GitHub, a ticket the user wrote) gets the only group whose agents work in its project or, when more than one does, the group the user picks at Start delivery.
_Avoid_: Squad, crew

**Project**:
One folder under the user's projects directory that is, or will become, one git repo: its `origin` is the project's repo, and Loft can create the repo for a project that has none. A folder holding several repos is allowed on an agent, but issues and Deliveries need one repo, so Loft only hints at it.
_Avoid_: Workspace (that is the agent's private folder), group

**Home**:
The page at Loft's root, the first one the user sees. Its Overview shows, in order, what needs the user, the work moving now (by Delivery) and the projects; its Stats tab (`/stats`) shows this week's numbers and the charts.
_Avoid_: Dashboard, Repos page

**Live view**:
A web page that shows every team on one board, a frame per team: the team's Lead as its sticker (none when it has no Lead) and a card for each of its agents, with what the agent is doing and its state (Working, Needs you, Waiting or Idle). A line joins the Lead to each working agent and turns to the attention colour when that agent needs the user. The board moves and zooms like a canvas, opens fitted to every team, and agents with no team sit in a last "No team" frame. Opens from the Live view link on the Agents page. Web only; hosted lofts have it too.
_Avoid_: Dashboard, live map, monitor

**Project page**:
One project's own page in Loft, opened from the Projects list or the Home: an Overview tab (branch, local changes, pull requests, issues, Deliveries, recent commits, sites) and a Settings tab with its Project settings.
_Avoid_: Repo drawer, repo panel

**Project settings**:
The settings one project keeps in Loft, in the Settings tab of the project's page: CI mode, per-ticket reviewers, rounds of changes, base branch, the team's default model and effort, GitHub publishing, merge method, CI grace, sccache and DESIGN.md. Each starts at Loft's default; the user changes it by hand, or the project's Lead does after the user says yes, and the page shows who changed it and when. The project's Designer changes only DESIGN.md, and only to off, when the user says no to the file. Some settings only the user widens (GitHub publishing, sccache, DESIGN.md back on).
_Avoid_: Repo config, project preferences

**Lead**:
The agent with the Lead role: it plans with the user (grill, spec, tickets) and answers questions. A team has at most one.
_Avoid_: Orchestrator, manager, planner

**Role**:
What an agent does in its team: Lead, Dev, Code reviewer, QA, Security, Designer or Custom. Loft wakes an agent when its role's step in the work comes up and sends it that role's brief with the wake; a Custom agent has no step and follows only its own instructions. An agent has exactly one role, and its role is the label Loft shows for it: agents have no separate title.
_Avoid_: Job, type, flag, title

**Agent template**:
The starting point for a new agent: a role with ready-made instructions, schedule and model. The New agent dialog and lofty pick from the same list; Deps, Docs, Triage and CI are templates of the Custom role.
_Avoid_: Preset, start from, blueprint

**Delivery**:
Loft running a spec's tickets, or one standalone ticket, from published to merged: it starts each unblocked ticket on the Dev, hands its commits to the reviewers while it follows their CI on GitHub and the Dev starts the next unblocked ticket (with at most one of its tickets in review; a fix waits for the ticket being built and comes before any new one), closes it when they pass and the CI is green, and tells the user when a ticket needs them or the spec PR is ready and its CI green: Loft keeps following the CI after it marks the PR ready, and a red one sends the Dev a final round, like the final Code Review's. When the spec PR merges, into any base branch, Loft closes the spec and any ticket still open in its repo (one in another repo keeps its Owner) and ends the Delivery, even one never started. No agent coordinates it.
_Avoid_: Build, run, pipeline

**LoftFlow**:
A project's ordered list of steps that its Deliveries run: design before the build for specs with UI tickets, then the build, then the checks, then the final Code Review. Each step names one or more roles that run together, and may apply only to tickets with a given label (such as `ui`). The user edits it in Project settings; an agent can only propose a change, which waits for the user's approval.
_Avoid_: Workflow (that is a GitHub Actions workflow), pipeline, ticket flow

**Step**:
One stage of a LoftFlow: the roles it wakes, and the label a ticket needs for it to apply. A step whose role has no agent on the team is skipped.
_Avoid_: Stage, phase, job

**Priority**:
How soon a ticket or a spec should be built: high, normal (the default) or low, shown on GitHub as a `priority:high` or `priority:low` label. Free Devs take the highest-priority ready ticket of the highest-priority spec first.
_Avoid_: Urgency, rank, order

**Stalled**:
A Delivery waiting on a step no agent is working on: the run woken for it ended, failed or was lost to a restart without the call its step expects. It stays stalled until its PR is merged or closed (Loft then ends it, settled, without waking anyone), until the user resumes it, or until the Lead does where the project's option "The Lead can start and resume Deliveries" is on and the stall is transient (usage limit, API error, a failed or lost run, or a run that ended without a question): it then tells the Lead as well as the user. A stall that waits on the user's decision, or one the limits held back, is never resumed by the Lead.
_Avoid_: Stuck, failed, paused

**Waiting** (ticket):
A ticket its Dev reported, with `wait_ticket`, as unable to go on until an issue closes or another agent answers. Its Delivery keeps running and shows "waiting on …" with the reason, not a stall. Loft wakes the Dev on it when that issue closes or that agent messages it, and the Dev may take another ready ticket meanwhile.
_Avoid_: Blocked (a ticket's blockers are set when it's published), parked

**Waiting for CI** (ticket):
A ticket in review whose reviewers have all passed, so only its CI on GitHub is left. Loft follows the CI itself and closes the ticket when it is green, or sends the Dev a fix round when it fails. No agent works on it meanwhile: the Delivery shows it as waiting for CI, not as running or stalled.
_Avoid_: Waiting (that is a Dev's `wait_ticket`), pending, CI running

**Base branch**:
A project setting: the branch the next spec branches and standalone ticket branches start from and their PRs merge into. Empty, it's the repo's default branch on GitHub. A Delivery already under way keeps the base its PR has.
_Avoid_: Target branch, trunk

**CI mode**:
A project setting for when a Delivery waits for CI: `per ticket` (each ticket closes only with its CI green, the default) or `at the end` (tickets close on their reviewers, and the CI is checked once the spec PR is ready). It changes only what Loft waits for, never which workflows GitHub runs.
_Avoid_: CI policy, CI level, light CI

**Billing block**:
GitHub refused to start a Delivery's CI jobs because the account's payments failed or its Actions spending limit was reached. Loft stalls the Delivery with a Needs you item linking the billing page, never sends the Dev a fix round for it, and reruns the failed jobs when the user resumes.
_Avoid_: CI failure, quota error

**Paused**:
A Delivery the user paused, or that Loft paused because its spec got another **Owner** (their Loft delivers it now) or was left with none (open to the team): Loft stopped the run in flight and sends no more wakes until the user resumes it, or until its PR is merged or closed (Loft then ends it, settled, without waking anyone). A paused one whose spec gets another Owner frees its tickets the same way. One paused for another Owner can't be resumed until the spec is the user's again; Resume then labels its tickets `in-progress` again. One paused because the spec was opened to the team resumes at once: Resume (or Start delivery) makes the user its Owner again, as starting any spec with no Owner does. Unlike a stalled one, it sends no push and adds nothing to Needs you.
_Avoid_: Stopped, cancelled, on hold

**Resume**:
The action that restarts a stalled or paused Delivery, or a ticket that needs the user after too many change rounds: Loft first checks GitHub for what is already done, then wakes only the agent the step still waits on. The user may always resume; the Lead may resume a transient stall, never a paused Delivery or one waiting on the user, and only within the project's limits (ADR 0006).
_Avoid_: Retry, restart

**Role brief**:
The fixed instructions Loft writes for a role and sends with that role's wake in a Delivery. An agent's standing instructions add to it but can't change how the Delivery works.
_Avoid_: Role prompt, template

**Run**:
One stretch of an agent working, from what woke it (a message, an issue, a schedule) until it replies. The chat shows how long it has been running and, at the end, how long it took.
_Avoid_: Session, turn, job

**Send now**:
Delivering one of the user's queued messages into the agent's run in progress, as Claude Code's Ctrl+Enter does in the terminal, instead of waiting for the run to end. Once sent it can't be cancelled. Loft does it by itself when a goal or Stop hook keeps the run going while it waits for the user; agents' messages and Delivery steps always wait in the queue.
_Avoid_: Interrupt, inject, steer

**Session**:
The conversation an agent carries from run to run until the user clears it; Compact summarises it in place. Every model call in a run resends the whole session, mostly from the prompt cache.
_Avoid_: Conversation, thread

**Memory**:
A fact an agent keeps across sessions: a one-line title and a body. Every session starts with the titles of the agent's memories; the agent reads a body with `recall` when it needs it, and updates a memory instead of saving a near-copy.
_Avoid_: Note, knowledge

**Memory type**:
What kind of fact a memory is: user, feedback, project, reference, episode or procedure. The user's facts and feedback are always relevant; project facts and references age. A memory is the agent's own or, with team scope, shared by every agent in its group.
_Avoid_: Category, tag, kind

**Forget**:
Ending a memory, by the agent (`forget`) or the user (in its Memory tab), when it's wrong or no longer true. Nothing is deleted: the memory leaves the index and recall, keeps its history, and the user can bring it back.
_Avoid_: Delete, remove

**Consolidation**:
Loft keeping an agent's memories tidy without the user: before a session is summarised, a quiet turn asks the agent to save what's worth keeping, and in its off hours, about once a day when its memory changed, a dream merges near-duplicates, supersedes contradicted facts and makes relative dates absolute. Its only trace is each memory's history.
_Avoid_: Cleanup, compaction (that is the session's), pruning

**Agent export**:
Saving an agent's definition (name, role, instructions, personality, model, schedule and sticker) to a `.loft-agent.json` file, from its settings, to import into another Loft from the New agent dialog. It never carries memories, chat, files, projects, group or permissions; an imported Lead comes in as Custom.
_Avoid_: Backup, clone, copy agent

**Org** (hosted only):
The people who share one hosted Loft machine. Each **member** has their own system user, Loft and coding agent login on it; owners also manage members and billing in the control plane.
_Avoid_: Team (that is a group's agents), workspace, company

**Shared agent** (hosted only):
An agent a member shared with their org. Every member's Loft has a copy, with its own chat and session, and all copies share its memories and its `team/` files. Whoever shared it, and the org's owners, change its setup. It shows an org badge on its sticker.
_Avoid_: Team agent, public agent, global agent

**Hand-off** (hosted only):
A shared agent's copy asking the same agent's copy in a colleague's Loft to do something only that colleague's system user can (their keys, logins, files). A short Sonnet call on the colleague's login rates it low, medium or high risk; it runs at once when within the risk the colleague allows (low by default), and otherwise waits for them in Needs you. The colleague's copy answers with `hand_off_reply`.
_Avoid_: Delegation, remote run, agent message (that is within one Loft)

**Unread reply**:
The end of a run the user started (by a message or a schedule) that the user hasn't seen yet in that agent's chat. Runs started only by other agents never leave one.
_Avoid_: Notification, new message, unread message

**Agent process**:
A process started by one of an agent's runs, including servers it left running in the background. Each run starts in its own process session, so Loft knows which agent owns which process. An agent may stop its own processes freely; stopping any other process needs the user's approval.
_Avoid_: Agent job, child process

**Checkout guard**:
The part of Loft's Bash hook (`loft kill-guard`) that asks the user before an agent's command changes one of the user's own project checkouts: a git write or a build in a folder outside the agent's workspace. It follows a literal `cd`, `pushd` and `popd` and the folder options git and the build tools take, and asks when it can't tell the folder. It catches honest mistakes, not an agent set on evading it.
_Avoid_: Kill guard (that is the hook's check on kills), repo lock

**Port range**:
The fixed set of local ports Loft gives one agent for its dev servers, the same across runs. An agent serves only on ports in its own range, so agents never collide.
_Avoid_: Port pool, port block

**Agent device**:
The iOS Simulator device Loft creates for one agent the first time it needs one, named after the agent. The agent installs and runs apps only on its own device; the user picks which agent's device to watch.
_Avoid_: Booted device, shared simulator

**Sticker**:
An agent's face: a small vector drawing, stored on the agent, that Loft shows wherever the agent appears. The agent draws it itself, from its role, its instructions and its project. Projects have no sticker.
_Avoid_: Avatar (kept only in API names), icon, picture

**Subagent**:
A short-lived Claude Code worker an agent starts inside a run for a side job (a search, a self-contained task). It ends with the run at the latest and never talks to the user.
_Avoid_: Sub-agent, child agent, worker

**Agent message**:
A message one agent sends another through Loft, as opposed to a message from the user. It says whether the recipient must act on it (needs action) or only needs to know (FYI), and it follows the messaging rules Loft gives every agent.
_Avoid_: Ping, DM, hand-off

**Mention**:
An `@` reference in a message: `@name` points at an agent, `@path` at a file or folder, read relative to the agent's project folder. As the user types after `@`, Loft suggests matching agents and files.
_Avoid_: Tag, reference

**Draft**:
A message typed in an agent's composer or a grill answer but not sent yet, with its pasted images and attached issue. Each agent keeps its own until it is sent or the agent's context is cleared.
_Avoid_: Unsent message, pending message

**Issue**:
A work item in Loft's list. It belongs to exactly one project; lists filter issues by group, but an issue never belongs to a group. An issue is either a GitHub issue or a Loft issue.
_Avoid_: Task (kept only in old API names), job, card

**GitHub issue**:
An issue mirrored two-way with its project's repo on GitHub: title, description, labels, owner and open or closed.
_Avoid_: Remote issue, synced task

**Loft issue**:
An issue that lives only in Loft, because its project has no repo yet or it isn't published; it can be published to GitHub later.
_Avoid_: Local task, draft issue

## Planning

**Planning**:
The flow that takes an idea to agent-ready tickets: grill, spec, tickets.
_Avoid_: Grill mode (grilling is one step of it)

**Interview**:
A grill as Loft shows it: an agent asking the user questions in rounds, inside the chat, until it ends with a summary. The user starts it with `/grill`; while one is open, the agent waits for the round's answers.
_Avoid_: Grill (in the UI), questionnaire, survey

**Round**:
The set of questions an agent asks at once during a grill: every question whose prerequisites are settled. The user answers them all, then sends the round.
_Avoid_: Batch, queue

**Recommendation**:
The agent's proposed answer to a question in a round, which the user can accept as-is.
_Avoid_: Default, suggestion

**Round note**:
Free text the user sends with a round, for ideas or questions the round doesn't cover. The agent turns it into questions in the next round.
_Avoid_: Extra answer, comment (that is a question's discuss answer)

**UI grill**:
A grill on screens: flows, states and copy, decided with the user over mockup previews. The user starts it from the end of the Lead's planning when a ticket is marked UI, or with `/grill-ui` in any chat, about a spec or ticket not yet being built (`/grill-ui #N`) or a free topic. The team's Designer runs it when there is one (a `/grill-ui` typed elsewhere starts in the Designer's chat); with no Designer, the agent it was typed to runs it. It ends with a UI section, in text, on the spec and its UI tickets (on that ticket alone for `/grill-ui #N` on a ticket; for a free topic, on a standalone UI ticket it publishes), and the spec mockups. While it runs, that spec's or ticket's Start delivery waits: the user can stop it from the chat it runs in, even before its first round.
_Avoid_: Design grill, design review, UI round

**UI ticket**:
A ticket the Lead marks as touching the UI when it publishes it (the `ui` label). Only UI tickets get the UI grill's UI section and the Designer's review.
_Avoid_: Frontend ticket, design ticket

**Spec mockups**:
The final mockups of a spec's UI grill, kept by Loft in a temporary folder per spec (per standalone UI ticket, for a UI grill on a free topic), never in the repo. The Dev and reviewers get their paths in the brief, and Loft deletes them when the spec or ticket ends (its PR merged or its Delivery closed).
_Avoid_: Design history, design files, assets

**DESIGN.md**:
A project's design system, in its repo: the design tokens (the named values of its look, like a colour or a corner radius) and the rules for using them, in one file for every surface. The Designer writes it in a UI grill (extracted from the existing UI, or, in a project with no UI yet, from the visual direction the user picks among 2 or 3), only a decision of the user changes it, and UI tickets are built and reviewed against it: the code follows it. A project can turn it off in its Project settings: the Designer then doesn't create, propose or change it, and a file already in the repo is still read.
_Avoid_: Style guide, design doc, tokens file

**Spec**:
An issue labelled `spec` that describes a feature from the user's perspective, written from a grill: on GitHub, or a Loft issue when the project has no GitHub repo.
_Avoid_: PRD, plan, design doc

**Ticket**:
An issue under a spec, labelled `ready-for-agent`: one tracer-bullet slice of the spec, with blocking links to the tickets it waits on. On GitHub (native sub-issue and blocking links), or a Loft issue under the spec when the project has no GitHub repo.
_Avoid_: Task, story, sub-task

**Standalone ticket**:
A ticket with no spec, labelled `ready-for-agent`. Its Delivery builds it on its own branch, `ticket/<N>-<slug>`, and its own PR, and it closes when that PR merges. Once its Delivery starts it moves through the board's stages like a spec.
_Avoid_: Loose issue, orphan ticket, single ticket

**Spec branch**:
The one branch a spec is built on, `spec/<N>-<slug>`, which Loft creates when it publishes the spec on GitHub: from the grill's docs commits when there are any, otherwise from the base branch. Every ticket of the spec is one or more commits on it.
_Avoid_: Feature branch, shared branch

**Spec PR**:
The one pull request from a spec branch to the base branch, opened as a draft with `Closes #<spec>` when the spec is published. The spec ships when it merges.
_Avoid_: Feature PR, epic PR

**Owner**:
The GitHub user an issue is assigned to, shown with their GitHub profile picture. Always a person, never an agent: agents act on GitHub as the user who runs Loft. A spec's Owner is the person whose Loft delivers it: handing a spec to someone else on the team is changing its Owner. A spec with no Owner is open: whoever starts its Delivery becomes its Owner. In another Loft, Take over makes that Loft's user the Owner (ADR 0008).
_Avoid_: Assignee (GitHub's field name; the concept is ownership), claimer

## Autonomy

**Heartbeat**:
An agent's regular check, every interval set in its Autonomy tab, outside its quiet hours. A check runs the agent's probes and wakes the model only when one changed; an agent with no probes wakes every check unless it set its own wake.
_Avoid_: Cron, poll, ping

**Probe**:
A shell command an agent adds (`add_probe`) for its heartbeat to run with no model, like `gh pr list`. Loft keeps a fingerprint of its output and wakes the agent only when it changes. Each new command runs once the user allows it, always in the agent's workspace; the user can turn a probe off, and it stays off.
_Avoid_: Watcher, check, trigger

**Wake**:
A time an agent sets to be woken (`schedule_wake`), optionally watching a command so it wakes early when the command's output changes. Wakes are kept within limits from now and are refused while the heartbeat is off; the user can turn one off and back on.
_Avoid_: Alarm, reminder, timer

**Quiet ack**:
An agent ending a wake with nothing to do (`heartbeat_ok`, or a final reply of exactly `HEARTBEAT_OK`): the run leaves no Unread reply and no push, and its note goes only to the heartbeat log, shown as "Nothing to do".
_Avoid_: Silent reply, no-op, quiet hours (those are when the heartbeat doesn't check)

## Workspaces and disk

**Workspace**:
An agent's private folder, outside the user's projects, where it keeps its own clone of each project, its `notes/`, `scratch/` and chat uploads. Only that agent works in it.
_Avoid_: Sandbox, storage, folder (alone)

**Build output**:
Folders in a workspace that a build or an install can recreate: dependencies (`node_modules`, `.venv`), compiled output (`target`, `.cargo-build`, `build`) and build caches. Loft may delete it; nothing else in a workspace is treated as rebuildable.
_Avoid_: Junk, temp files

**Build cache**:
The part of build output that only speeds up the next build of the same tree, such as Rust's `incremental` or Next.js's `.next/cache`. Deleting it costs only a slower next build, so reviewers don't keep it between tickets.
_Avoid_: Incremental (alone), temp build

**Sweep**:
Loft's automatic cleanup of workspaces: it deletes build output, expired `scratch/` and test output, and idle clones the Check says are safe, under fixed rules, and never touches an agent that is in a run.
_Avoid_: Garbage collection, auto-clean

**Clean**:
The page where the user sees every workspace item with its size and deletes what they tick. A clone is deletable there only after its Check says it is safe.
_Avoid_: Cleanup page, disk manager

**Check**:
Loft's read-only git check of a clone or worktree: it is safe to delete only when nothing in it (uncommitted, unpushed or stashed work, tags) exists outside GitHub or another remote.
_Avoid_: Git scan, lock check

## Platforms

**Mac-only feature**:
A part of Loft that exists only when Loft runs on a Mac: the Simulator, Mac access, opening Terminal to log in, and Herdr setup. Elsewhere (Linux, Windows) the backend doesn't offer it and the web app hides it instead of showing an error.
_Avoid_: Mac feature, native feature

## Usage and spend

**Usage week**:
The 7-day window of the Claude account's plan usage, ending at its weekly reset (the "week" meter in the navbar). When Loft can't read the plan usage, it stands in with the last 7 days and says so.
_Avoid_: Billing week, 7 days, week

**All-time spend**:
The runs and estimated cost of every agent run since Loft started counting, kept as a stored running total: it never goes down, even when an agent is deleted or its history is cleared.
_Avoid_: Total cost, lifetime cost

**Billing account**:
The GitHub org or personal account that pays for a repo's GitHub Actions: every private repo it owns draws from the same Included usage.
_Avoid_: Owner (that's who an issue is assigned to), org, account

**Included usage**:
The GitHub Actions usage a Billing account's plan covers each month, a dollar amount Loft shows as Linux minutes (Free US$12 = 2,000 minutes, Team or Pro US$18 = 3,000), resetting at 00:00 UTC on the 1st. Loft reads the plan when the token may, otherwise uses the plan the user picked, and until then presumes Free.
_Avoid_: Quota, free minutes, limit

## Push

**Push relay**:
A hosted service that holds Loft's Apple push key and forwards a Loft install's pushes to Apple, so installs run by other people never hold the key. It only forwards: which alerts a phone wants, quiet hours and rate limits stay in the install.
_Avoid_: Push server, push proxy, gateway

**Relay key**:
The secret an install uses to push through the push relay. The user gets it by signing in to the push portal with Apple; it belongs to that Apple ID and can be revoked there. There are no anonymous keys: without one, the install does not push through the relay.
_Avoid_: Relay token, account, login

**Push portal**:
A small web page on the relay's Vercel project, at the relay's own address, where a user signs in with Apple to create, name and revoke relay keys. It stores only Apple's user id and hashed keys.
_Avoid_: Dashboard, account page

## Threads

**Thread**:
A Loft issue's entries, oldest first: comments, notes and status entries.
_Avoid_: Timeline, history, log

**Comment**:
A thread entry someone wrote: the user, an agent, or someone on GitHub. On an issue that mirrors a GitHub issue, a Loft comment goes to GitHub only after the user approves it; GitHub's comments arrive in the thread.
_Avoid_: Reply, message

**Note**:
An agent's progress update on a Loft issue, written as it works. It stays in Loft.
_Avoid_: Comment, log entry

**Status entry**:
A thread entry Loft writes when something changes: created, started, done, reassigned, closed on GitHub. It stays in Loft.
_Avoid_: Event, activity
