# Teaching the sweep a new stack

The daily sweep and Clean's preview remove build output from the agents' workspaces. What counts as build
output is one table, `RULES` in `backend/src/sweep.rs`, and outside clones a second one, `SIGNED`
([below](#outside-clones)). Nothing else in the sweep names a build folder.

## A rule

```rust
generic("bin", DOTNET),         // folder, markers; only when git ignores it
rule("Carthage/Build", &["Cartfile"]),
rule("node_modules", &[]),
generic("dist", &["package.json"]),
rule("*.tsbuildinfo", &[]),
```

- **folder**: a folder name, or a path from its parent, like `ios/build` or `Carthage/Build`. It matches folders
  only: a file called `dist` or `target` is somebody's file. A name with a `*` (`*.tsbuildinfo`) matches files
  instead: TypeScript writes its incremental build state as one file beside each `tsconfig.json`.
- **markers**: files that must sit in the folder's parent. The folder is build output only when at least one is
  there. A `*` matches any run of characters: `*.csproj` is any file ending in `.csproj`, `requirements*.txt`
  matches `requirements.txt` and `requirements-dev.txt`.
- **no markers** (`&[]`) is only for names that never hold anything but rebuildable files (`node_modules`,
  `DerivedData`). `.venv` needs a Python project beside it (`pyproject.toml`, `requirements*.txt`, `setup.py`,
  `setup.cfg` or `Pipfile`).

## Build cache

Some build output only speeds up the next build of the same tree: deleting it costs a slower build, never a
download. Those rows are `cache(…)` instead of `rule(…)`:

```rust
cache("target/*/incremental", &["Cargo.toml"]),  // a `*` in a path stands for any one folder
cache(".next/cache", &["package.json"]),
```

| Stack | Build cache |
| --- | --- |
| Rust | `target/<profile>/incremental` (beside `Cargo.toml`), `.cargo-build/<profile>/incremental` |
| Next.js | `.next/cache` (beside `package.json`) |
| Turborepo | `.turbo` (beside `package.json`) |
| Nx | `.nx/cache` (beside `nx.json`) |
| Node tools (Babel, Vite, ESLint, Webpack…) | `node_modules/.cache` |

A Build cache row is build output like any other: the daily sweep takes it by age, and Clean's Check doesn't let it lock
a clone. Its folder may sit inside another row's (`.next/cache` in `.next`): the sweep looks for it there too.

The Sweep at the end of a ticket runs once the Delivery ends a ticket (its reviewers passed it, or it closed), in the
workspace of each agent that worked on it: its Dev and the reviewers whose verdict it has. It waits for each agent's
run to end, and tickets that end before it runs share one sweep per agent ("Sweep at ticket end #5, #6" in the log).
What the type changes is that Sweep for reviewers (Code reviewer, QA and Security,
`drops_build_cache` in `sweep.rs`): their Build cache goes whatever its age, since they build each PR only a few
times. The rest of their build output (`deps`, `node_modules`, `.next/server`) keeps the age rule, and a Dev keeps
its Build cache under the usual caps. Where the tool has a switch Loft can write in the workspace, a reviewer's cache
isn't even made: the `.cargo/config.toml` Loft writes in every workspace before each run has `incremental = false`
for a reviewer, and a role change takes effect from the agent's next run.

A new stack's cache is one more `cache(…)` row and its case in `CASES`;
`at_the_end_of_a_ticket_a_reviewer_s_build_cache_goes_whatever_its_age_and_a_dev_s_stays` checks every cache row.

## Outside clones

Agents also build outside their clones: a quick Rust experiment in `notes/`, a Python `.venv` at the workspace's top,
a throwaway project in `scratch/<ticket>/`. There no project file sits beside the folder to prove what it is, so
`RULES` doesn't apply. Instead the folder must hold the file its own tool writes in it: `SIGNED` in
`backend/src/sweep.rs`.

```rust
tagged("target"),                                            // CACHEDIR.TAG with its signature in it
Signed { folder: ".venv", file: "pyvenv.cfg", tag: false },  // just the file
```

| Stack | Folder | Signature in it |
| --- | --- | --- |
| Rust (Cargo) | `target` | `CACHEDIR.TAG` |
| Python | `.venv`, `venv` | `pyvenv.cfg` |
| pytest, mypy, Ruff | `.pytest_cache`, `.mypy_cache`, `.ruff_cache` | `CACHEDIR.TAG` |
| Node (npm 7+) | `node_modules` | `.package-lock.json` |

A `tagged(…)` row needs a `CACHEDIR.TAG` that starts with the [Cache Directory Tagging](https://bford.info/cachedir/)
signature (`Signature: 8a477f597d28d172789f06886806bc55`): a `notes/target/` of reports, or one with any other
`CACHEDIR.TAG`, stays. The sweep looks four folders down from the workspace's top, never inside a clone (`RULES` apply
there), `.git`, `.cargo-build/`, `uploads/` or an unsigned `node_modules`, and never opens a match. The same locks
hold: the build output days, agents in a run, symlinks (logged, never followed) and nothing outside the agent's
workspace. Clean lists such a folder as build output, ticked: on its own line below `notes/` or a top-level folder,
and as the entry itself at the top or in `scratch/`.

A new tool's signature is one more row in `SIGNED`; add its case to
`outside_clones_build_output_goes_by_its_signature_and_its_age_and_the_same_name_without_one_stays`.

## A closed ticket's scratch folder

An agent's `scratch/<n>/` is throwaway output for ticket `n`, and it sometimes holds clones: benchmarks, a throwaway
Loft. Once `n` is closed or merged:

- build output in it goes after "Delete build output untouched for", by `SIGNED` above, as anywhere else;
- the whole folder goes after a day untouched when the git check finds nothing to lose in its clones, as any closed
  ticket's folder;
- otherwise it goes once untouched for "Delete clones untouched for", with no git check: a clone on a detached HEAD,
  with commits not pushed, or whose origin is another clone in the workspace doesn't keep it past that. It keeps the
  git check when a repo in it has a worktree outside the folder (removing it would cut that worktree off from its
  commits), or when `#n` is open, or can't be read, in any other project of the agent (the folder may be that ticket's).

A bare repo (`seed.git`) counts as a repo: the git check can't clear its branches, so it locks the folder, and its
worktrees count as above. So does any folder with `HEAD`, `objects` and `refs`, symlinked or not, with or without a
`config`: a wrong guess only locks it. A git folder whose config doesn't say `bare = true` serves a work tree
somewhere (`git init --separate-git-dir`): unless its `core.worktree` is inside the folder, that counts as a worktree
outside. Clean's row for a locked folder says which of these the sweep will do.

While `n` is open, or GitHub can't say, nothing changes: a `scratch/<n>` with repos in it goes only when the git
check finds nothing to lose. A working agent's folder is never touched. Just before removing it, the sweep reads
`#n` again (reopened: kept; GitHub can't say: kept as "couldn't confirm #n is closed"), its age, and whether the
agent started working. Clean still checks git before deleting it by hand; its row says when the sweep will take it.

## Xcode DerivedData

Agents build iOS apps into Xcode's global DerivedData folder (`~/Library/Developer/Xcode/DerivedData`, or the absolute
folder Xcode's settings name), not into their workspace: one `<Name>-<hash>` entry per project path, so one per clone.
`backend/src/derived_data.rs` reads each entry's `info.plist`: an entry whose project (`WorkspacePath`) is inside the
agents' storage belongs to the agent whose workspace holds it. The Sweep removes such an entry once its newest file
is as old as the build output days, or whatever its age once its clone is gone (the Sweep checks after removing
idle clones, so a clone's entries go in the same run). Clean lists each under its agent ("Xcode DerivedData", ticked,
locked while the agent works), and deleting a clone in Clean deletes its entries too.

Never touched: entries of projects anywhere else (the user's own included), symlinks, folders not named like Xcode's
entries (`<Name>-` and 28 lowercase letters), entries with no readable `info.plist` (Xcode's shared
`ModuleCache.noindex` and the like), and anything off the Mac.

The folder itself is used only when it is a real folder at its real path (no symlink in its place or above it) that is
neither the home folder nor above it, nor inside or around the projects folder, Loft's checkout or the agents' storage:
an agent can change Xcode's setting or swap a symlink in, so otherwise the Sweep and Clean leave DerivedData alone and
the log warns.

## Why the marker is required

The sweep deletes. A bare `build/`, `dist/`, `bin/` or `out/` may be someone's real files (a script folder, a
checked-in release), so such a name is build output only beside a file that proves a build tool owns it: `bin/`
beside a `.csproj`, `build/` beside `build.gradle` or `pubspec.yaml`, `dist/` beside `package.json` (what Vite,
`tsc` and most JavaScript bundlers write). Never delete real files: when in doubt, ask for a marker.

## Generic names need git to ignore them too

`dist`, `build`, `bin` and `obj` are names people give their own folders even beside a marker. Their rows are
`generic(…)` instead of `rule(…)`: the sweep takes such a folder only when git ignores the folder itself (a stack's
own `.gitignore` always does). An untracked one nobody ignored is work Clean's Check calls "Uncommitted changes", so
it stays, logged as "git doesn't ignore it"; outside any repo nothing ignores it. Use `generic` for any new name
that isn't unmistakably a build tool's (`node_modules`, `.gradle`, `DerivedData` are).

## Clean's Check uses the same table

Clean's Check (`backend/src/git_check.rs`) keeps a clone that holds ignored files, except build output by this table
(and `.DS_Store`): a `dist/` or `*.tsbuildinfo` it matches doesn't lock a clone. A clone kept only by other ignored
files (`.env`, local media, a test instance's `.loft/`) offers Delete anyway, which lists them first.

## Never a folder git tracks

Some teams commit `Pods/`, `Carthage/Build/`, `bin/` or even `node_modules/`. Before the sweep deletes a folder
inside a clone or worktree, it asks git whether it tracks any file in it (`git ls-files`). If git does, the
folder stays and the log lists it as skipped, "tracked by git". Git runs the way Clean's Check runs it
(`backend/src/git_check.rs`): only when the repo's config holds nothing outside a short allowlist, on exactly its
git folders, read-only, with a timeout. When git can't answer (an unusual config, an error, a timeout), the
folder stays too: "git can't say whether it tracks it".

The age rule, running agents, symlink handling and the tracked-folder check apply to every rule the same way; a
rule only says what is build output. The age rule goes by Settings → Disk, "Delete build output untouched for
(days)": a folder goes once no file in it has changed for that many days (3 by default, `build_output_days` in
`settings.json`), and one that hasn't stays in the log as "younger than 3 days", with the days set there.

## Worked example: adding Elixir

Elixir builds into `_build/` and `deps/` beside `mix.exs`.

1. Add the rows to `RULES`:

   ```rust
   // Elixir
   rule("_build", &["mix.exs"]),
   rule("deps", &["mix.exs"]),
   ```

2. Add the cases to `CASES` in the tests of `sweep.rs`:

   ```rust
   ("_build", Some("mix.exs")),
   ("deps", Some("mix.exs")),
   ```

That is all. `every_rule_is_swept_beside_its_marker_and_kept_without_it` builds a clone for each case, checks the
folder is swept when its marker is beside it and kept when it isn't, and that source files are untouched. It also
fails when a rule in `RULES` has no case, so a row can't be added without one.

Out of scope: caches shared across workspaces (`~/.nuget`, `~/.gradle`, pnpm's store) and Android emulator images.
