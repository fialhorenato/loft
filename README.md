<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="site/readme/loft-dark.svg">
    <img src="site/readme/loft-light.svg" alt="loft" width="280">
  </picture>
</p>

<h3 align="center">Where your coding agents hang out.</h3>

<p align="center">
  <img src="site/avatars/reviewer.svg" alt="" width="44">
  <img src="site/avatars/builder.svg" alt="" width="44">
  <img src="site/avatars/triage.svg" alt="" width="44">
  <img src="site/avatars/docs.svg" alt="" width="44">
</p>

<p align="center">
  <a href="https://get-loft.com">Website</a> ·
  <a href="#install">Install</a> ·
  <a href="#why-loft">Why loft</a>
</p>

**One-line installer**

```sh
curl -fsSL https://get-loft.com/install.sh | bash
```

---

loft is a small layer that sits on top of the coding agent you already use. It starts agents for you, keeps them working on a schedule, lets them talk to each other, and gives them memory that lasts. You watch and steer from the outside.

It stays out of the way. loft doesn't replace your agent, your prompts or your tools. It runs the agent you have and gives you one place to see what every agent is doing.

loft is built for engineers who already code with AI and want to try autonomous agents without losing control. Setting agents up is easy, and you decide how much they can do on their own.

## Why loft

- **Agents that run without you.** Create an agent, give it a repo and standing instructions, and it checks in on its own schedule. Quiet hours keep background runs out of your working day.
- **Agents that work together.** Agents can see each other, read each other's chats and send each other messages, so one can hand work to another or ask it for help. A group is one team: its Lead hands out the tickets of a Delivery in any project the group's agents work in, and any of its Devs can build them, cloning the repo when it doesn't have it; a Dev of another group is refused. Its QA, Security, Designer and Code reviewer review its tickets and its spec PR. A reviewer role the group lacks comes from the project: its agents in that role with no group or, failing that, those of one other group (the reviews are shared among them as among the group's own), and the spec's thread says which reviewers came from outside the group and from which group; when nobody in the project has the role, it's skipped, with a line in the spec's thread naming it. Any other reviewer of another group can't give a verdict. The Lead and the Devs are only ever the group's own. Agents with no group make up the team of each project they have, and on a group's Delivery fill in only a role the group lacks. In Project settings and the LoftFlow editor, each role names the agents a Delivery of the project would wake; with the project in more than one group, a role whose agents differ between them names each group's (the LoftFlow editor puts the group after each name). A Delivery nobody planned (a spec from another Loft or from GitHub, a ticket you wrote) goes to the only group whose agents work in its project. When agents of more than one group do, Start delivery asks which group delivers it (on the spec's page, on its card in a chat, and on Start … first when another spec's tickets wait on it) and the Delivery keeps that group; the Lead can't start it, and is told to ask you. The iPhone app doesn't ask yet: it says to start it from its page on the web. When each person on a team runs their own Loft, a spec's Owner on GitHub decides whose Loft delivers it: Start delivery (and the Lead's start) is refused on a spec someone else owns, and starting a spec with no Owner makes you the Owner of it and of its open tickets before the first ticket goes out. The page of a spec someone else owns shows "Delivered by @them" with their GitHub picture and its progress as GitHub has it (closed tickets are done, and those labelled `in-progress` are in progress with the Owner), and Take over in place of Start delivery. Take over asks first, saying who delivers it today and what moves: it makes you the Owner of the spec and of its open tickets on GitHub (closed ones stay as they are), and then the page offers Start delivery. If the spec had a UI grill in another Loft, the confirmation warns that its spec mockups stayed there, so the Designer and the Dev get its `## UI` section in text only. Only you can take a spec over: no agent tool does it. A spec with no Owner says it's open to the team. If someone else becomes the Owner of a spec your Loft is delivering, Loft pauses that Delivery (its runs stop, its commits stay on the spec branch), takes `in-progress` off the tickets it handed out so their Loft can hand them out, and says who took it over in the spec's thread (naming any ticket GitHub wouldn't free, which Loft tries again on its next polls). A Delivery you had paused stays paused, and its tickets are freed the same way. The card offers no Resume while the spec is theirs; once it's yours again, Resume carries on and labels its tickets `in-progress` again. Resume reads the Owner on GitHub first, so it's refused even before Loft's mirror sees the change. If the spec is left with no Owner (opened to the team), that counts as losing it: Loft pauses the Delivery and frees its tickets the same way, so another Loft of the team can start it, and the spec's thread says it was opened to the team. Resume (or Start delivery) then makes you the Owner of the spec and its open tickets again, as starting any spec with no Owner does, and carries it on. When Loft starts again after being off, it reads each spec's Owner on GitHub before resuming a Delivery whose run the restart lost: one taken over, or opened to the team, while Loft was off is paused the same way and nobody is woken, and while GitHub doesn't answer the Delivery stays stalled, nobody woken, until it does. A Delivery that hasn't started only shows the new Owner.
- **Memory that lasts.** Each agent keeps long-term memory across conversations and session resets. It remembers your preferences, past decisions and what it did and why.
- **You stay in control.** Approve permission requests, review plans and pull requests, and follow every agent's activity from one dashboard, on your desktop or your phone. **Needs you** (the inbox icon in the top bar, with a live count of what you haven't seen yet on every page) lists everything waiting on you: questions, permissions, stalled Deliveries with the question the agent stopped on, tickets published into a spec whose Delivery is done (with Reopen delivery: the spec PR goes back to draft, the new tickets are built and reviewed, and the final review covers only the new commits), pull requests to merge, a Billing account at 70%, 90% or 100% of its GitHub Actions Included usage (its plan as GitHub says when the token may read it, else the one picked in Settings, with the command to let Loft read the real numbers when they're an estimate, and at 100% whether the CI stops or GitHub charges up to the org's Actions budget when Loft may read it; once a month each, with its billing page on GitHub), a nearly full disk, and push being off. Each item opens the agent's chat or the Delivery card with Resume. Close it with the icon, its X or Esc to get back to the page you were on. Opening it marks what it shows as seen, on the web and the iPhone alike: the counter only comes back for something new, and seen items stay listed, dimmed, until you tick Done. Items also leave by themselves once nothing waits on you: a finished issue's result when you open it (or after a day), an agent's question once you or its Lead answer it, a blocked issue once its GitHub issue closes, a Delivery stalled on its Lead once the Lead hands the ticket out, and a Delivery whose PR you merged or closed, whatever state it was in (stalled, paused, running or in its final review): Loft ends it once its PR card shows that (a few minutes at most), and it leaves Live work too. A merged spec PR, into any base branch (develop too, where GitHub's `Closes #` closes nothing), also has Loft close the spec and its tickets still open as completed, each with a comment naming the PR, even for a Delivery that never started; a ticket in another repo keeps its Owner and stays open. A blocked or failed issue shows why it stopped, with Send to… to hand it to another agent, or the same one once the block is cleared: the agent gets the reason with the issue.
- **A Home that starts with what needs you.** Loft opens on the Home: the date, how many agents are working, and your team's stickers floating in a 3D flock in the space beside the greeting, every working agent and a few idle ones, the working ones larger and spread apart and the Lead larger still (hover one to see what it works on, click it to open its chat); scrolling the page kicks them along, the nearer ones more, swaying and tilting, and they spring back to their places. Its Overview starts with **For you**, the five most urgent Needs you items grouped as Ready to merge, Needs a read, Blocked and Questions, each with its main button (Merge, Approve, Resume, Answer) right there, kept live; an approval shows what it approves (the command, the comment to post) above its buttons, and Approve waits until you've opened all of it. Beside it, **Live work** shows every Delivery under way in every project: its spec, a segment per ticket, which agent is on which ticket and for how long, Stalled, Waiting for CI and Paused ones first and flagged, with Pause and Resume right there; agents working outside a Delivery are listed below it and the idle ones folded. It updates as the Deliveries move. Under For you, **Active projects** lists up to six projects that moved: a Delivery under way, an open PR, local changes or a commit in the last 7 days, the most recent first, each with its Deliveries, open PRs, local changes and last activity; a row opens its Project page and "See all" opens Projects. Its **Stats** tab (`/stats`) opens on **This week so far**: commits, PRs merged, tickets closed, agent runs and estimated cost for the calendar week (from Monday, local time), each next to last week's value up to the same moment and a 12-week sparkline (hover it for any week). When GitHub can't be read, PRs merged and tickets closed say so (or say they're incomplete when only some repos failed) instead of showing zeros. Under them, **What the team worked on** splits this week's commits by project in one bar with percentages, **Commits per week** stacks the last 9 weeks by project (this week marked "so far"), **Velocity** draws a line per project over the last 7 days or, switched to Weeks, the last 7 weeks, and **Runs and cost by agent** stacks each week's runs, or estimated cost, by agent. A project or agent keeps its colour in every chart; hover a column or a line for its values, or a legend entry to pick out its series.
- **Every project on its own page.** **Projects** lists the git repos in your projects folder, with search, sorting and New project. Each opens its Project page: an Overview (26 weeks of commits, Deliveries under way, open pull requests and issues, recent commits and the last 30 days' contributors with their GitHub pictures, branch and local changes, sites, the Billing account's Actions minutes and languages) and a Settings tab with the project's Project settings.
- **Plan and design by interview.** Type `/grill <idea>` in an agent's chat and it grills you in rounds of questions, each with a recommendation, until it can publish a spec and tickets. `/grill-ui <topic>`, on the web or in the iPhone app, does the same for a UI change, with mockup previews, and ends in a UI ticket with its design attached and a Start delivery button. Typed in another agent's chat, it starts in the team's Designer's chat and leaves a link; with no Designer in the team, it runs where you typed it and offers to ask lofty for one. `/grill-ui #N` grills you on the screens of a spec or ticket already published, as long as nobody is building it yet: the `## UI` section goes on that spec and its UI tickets, or on that ticket alone, and its Start delivery waits until the grill ends. Images attached to `/grill` or `/grill-ui` on the web go with its start, to whichever agent runs the grill.
- **Lean by design.** Every agent works in its own clone of your repos, never your checkout. Your setup is left alone, and all of loft's data lives in one folder, `.loft/`.

loft aims to support any and every coding agent: Claude Code, Codex, and whatever comes next.

## Requirements

- [Rust](https://rustup.rs) (`cargo`)
- Node 22 or newer. The web app builds with [pnpm](https://pnpm.io), which the scripts get through corepack (shipped with Node) when it isn't installed, or through `npm exec`.
- git
- [Claude Code](https://claude.com/claude-code) (`claude`), installed and logged in. Agents use your login.
- Optional: [`gh`](https://cli.github.com), logged in, for GitHub pull requests and issues.

loft runs on macOS, Linux and Windows (x64, Windows 10 22H2 or 11). On Windows it runs natively, with these on top:

- [Git for Windows](https://gitforwindows.org): run the installer, `setup.sh` and `start.sh` in its Git Bash. Agents use Git Bash too.
- The Visual Studio Build Tools with the C++ workload (Rust's MSVC toolchain links with them).
- Long paths on, in Windows (`LongPathsEnabled`) and in git (`git config --global core.longpaths true`), so agents' clones don't hit the 260-character limit.

`setup.sh` checks each of these and gives the `winget` command for whatever is missing. loft also runs inside WSL2, as on Linux.

## Install

**One-line installer**

```sh
curl -fsSL https://get-loft.com/install.sh | bash
```

The installer downloads loft to `~/loft` (set `LOFT_DIR` to put it elsewhere), then runs `setup.sh`. Setup checks the requirements and tells you how to fix anything missing, asks where your git repos live, and builds loft. On Windows, run it in Git Bash: it saves the projects folder as `C:/…`, the form loft reads. It can also run loft in the background from login: on macOS as a launchd service (logs in `~/Library/Logs/loft.log`), on Windows as a logon task that runs it without a window (logs in `%LOCALAPPDATA%\Loft\loft.log`). Either one starts loft again after an update or a crash; run setup again to update it. The installer and setup are safe to run again at any time, for example after you move Node or Claude Code.

Already have a clone? Run `./setup.sh` from it instead.

To run loft in the foreground instead, use `./start.sh`. It builds loft, starts it again after an update or a restart, and stops when loft exits for any other reason. A restart runs the build already on disk without building again (an update builds before it restarts), so a checkout pulled or edited since doesn't keep loft down. Ctrl-C or SIGTERM (`kill`, a process supervisor) on `start.sh` or `dev.sh` stops loft too. On Windows, Loft restarts by exiting, so a loft started some other way (running its binary directly) stays stopped after one; elsewhere it replaces itself with the new build, and if that fails it keeps running, shows "restart failed" and tries again later.

Then open http://localhost:7420 and check **Settings** (gear icon, top right). Settings are saved to `.loft/settings.json`:

- **Projects folder**: where your git repos live. Takes effect after a restart, which loft offers once no agent is running.
- **Claude command**: the command agents run.
- **GitHub token**: needed for private repos and merging pull requests. Without one, loft uses `gh auth token`.
- **SSH host**: when loft runs on another machine, `/code` opens an agent's workspace in your local VS Code over Remote-SSH to this host.
- **Auto-update**: checks the upstream branch every minute and, once no agent is running, pulls, rebuilds and restarts. Needs `cargo` and `node` (and `npm` when pnpm and corepack are missing) on `PATH`. On Windows the running build is renamed to `loft.old.exe` while the new one builds; the new Loft deletes it (the daily sweep retries if it was still in use), so only one is ever kept, and a failed build leaves the running one in place. Agent runs that start during the build keep Loft's Bash hook and kill commands, which run `loft.old.exe` until the new `loft.exe` is there. pnpm, corepack and npm installed as `.cmd` files (as npm and Node's installer put them) are found too.

Some features exist only when loft runs on a Mac: the iOS Simulator tab, Talk (voice), Mac access, Open Terminal in Settings › Claude login, and Herdr setup. Elsewhere the web app doesn't show them.

### Use it from other devices

loft is a web app on port `7420`, so it works with whatever network setup you already have: a reverse proxy, a VPN, or your local network. Set **SSH host** to this machine's name so `/code` opens VS Code over Remote-SSH.

An easy option is [Tailscale](https://tailscale.com). Turn on HTTPS certificates in the Tailscale admin console, then run:

```sh
tailscale serve --bg 7420
```

With Tailscale, dev servers that agents start are linked by this machine's tailnet name instead of `localhost`.

The `ios/` folder has a native iPhone app for agent status, approvals, tasks and chat, over the same address. See [ios/README.md](ios/README.md). Its push alerts need a relay key (Settings → Push notifications → Sign in) or your own APNs key: with neither, the web app's Needs you and Settings say push is off, and the backend logs once that it's dropping alerts.

## How agents run

Each agent runs headless Claude Code in its own folder under `~/.local/share/loft/<checkout>-<hash>/agent-local-storage/` (`$XDG_DATA_HOME` when set), outside any repo. Agents clone your repos instead of editing them in place, and your personal Claude Code settings, hooks and MCP servers aren't passed to them. loft gives each agent a small set of tools of its own (memory, status, permission requests, messaging other agents, sharing pull requests) through a local MCP server.

## Development

Run `./dev.sh` for hot reload and open http://localhost:7421. `LOFT_PORT` changes the backend port (default `7420`).

## License

MIT — see [LICENSE](LICENSE). Free to use, modify, and sell; just keep the copyright notice.
