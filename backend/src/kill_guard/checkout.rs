//! The checkout scan: the folders a command changes, as its `cd`s leave the shell.

use std::path::{Component, Path, PathBuf};

use super::*;

/// A command that changes the checkout in `folder`.
#[derive(Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Change {
    pub folder: PathBuf,
    /// The simple command that does it, as its words.
    pub command: String,
}

impl Change {
    /// Whether Loft couldn't check the command (`TOO_COMPLEX`).
    pub(super) fn unchecked(&self) -> bool {
        self.command.starts_with(TOO_COMPLEX)
    }
}

/// Package manager commands that build or install into the folder they run in.
pub(super) const PM_CHANGES: &[&str] = &["install", "i", "ci", "add", "remove", "rm", "uninstall", "update", "up", "build"];
/// cargo commands that write into the folder (`target/`, `Cargo.lock`).
pub(super) const CARGO_CHANGES: &[&str] = &["build", "b", "run", "r", "test", "t", "check", "c", "clean", "update", "install", "add", "remove"];

/// Where a command runs, as the commands before it leave it: its folder (None when the guard can't tell, as after
/// `cd "$dir"`), the folder before the last `cd` (for `cd -`) and the `pushd` stack. A `cd -` or `popd` past what the
/// command set goes to where it started: the agent's own folder, which may be inside the user's checkout.
#[derive(Clone, Default)]
pub(super) struct Dirs {
    pub(super) start: Option<PathBuf>,
    pub(super) cwd: Option<PathBuf>,
    pub(super) old: Option<PathBuf>,
    pub(super) stack: Vec<Option<PathBuf>>,
    /// The folders git doesn't look in or above for a repository, from a folder below one (GIT_CEILING_DIRECTORIES).
    pub(super) ceiling: Vec<PathBuf>,
    /// The shell has `cd`'d (or `pushd`/`popd`'d) since the command began.
    pub(super) moved: bool,
    /// The folders an earlier command of the line set `GIT_DIR` or `GIT_WORK_TREE` to (`export GIT_DIR=x/.git`): git uses them.
    pub(super) git_env: Vec<PathBuf>,
    /// The work the whole command has taken so far, shared by every copy: see `MAX_WORK`.
    pub(super) work: std::rc::Rc<std::cell::Cell<usize>>,
    /// Other folders the shell may be in: where it was before a `cd` that may not have run (`false && cd x`), and the
    /// literal start of a folder the guard can't name (`cd ~/dev/lo*/` may be anywhere in `~/dev`).
    pub(super) maybe: Vec<PathBuf>,
    /// A `cd` went to a folder with no literal start (`cd $X`, `cd "$(…)"`) from this one: a change after it may be in
    /// any checkout, and asks from there, naming that `cd`.
    pub(super) blind: Option<Blind>,
    /// The `blind` and `maybe` a `cd` to an absolute path cleared, which a `cd -` right back brings back. A later move
    /// that surely runs drops it; one that may not keeps it.
    pub(super) cleared: Option<(Option<Blind>, Vec<PathBuf>)>,
    /// The text being followed may not run (`false && eval 'cd x'`): a move in it may leave the shell where it was.
    pub(super) unsure: bool,
    /// Other folders a `cd -` may go back to: the `old` a move that may not have run replaced (`cd x; [ -d b ] &&
    /// cd b; cd -` goes back to where it was before `cd x` when `b` is missing). A move that surely runs drops them.
    pub(super) olds: Vec<PathBuf>,
}

/// The folder a `cd` the guard can't place left, and that `cd`.
pub(super) type Blind = (PathBuf, String);

impl Dirs {
    /// `path` from the current folder; an absolute one (`/x`, `~/x`, `$HOME/x`) even when that is unknown. With `..`
    /// after a link going up from where the link points, as git and the kernel do.
    pub(super) fn at(&self, path: &str) -> Option<PathBuf> {
        self.resolve(path, true)
    }

    /// The same with `..` folded as text, as the shell does for `cd` and Node does for a path it is given.
    pub(super) fn at_text(&self, path: &str) -> Option<PathBuf> {
        self.resolve(path, false)
    }

    pub(super) fn resolve(&self, path: &str, physical: bool) -> Option<PathBuf> {
        // `~+` is the current folder.
        if let Some(rest) = path.strip_prefix("~+").filter(|r| r.is_empty() || r.starts_with('/')) {
            return resolve(self.cwd.as_deref()?, &format!(".{rest}"), physical);
        }
        let absolute = path.starts_with(['/', '~']) || path.starts_with("$HOME") || path.starts_with("${HOME}");
        resolve(if absolute { Path::new("/") } else { self.cwd.as_deref()? }, path, physical)
    }

    /// Moves to `to`. Leaving a folder the guard couldn't tell keeps the last one it could as `old`.
    pub(super) fn cd(&mut self, to: Option<PathBuf>) {
        if let Some(from) = std::mem::replace(&mut self.cwd, to) {
            self.old = Some(from);
        }
    }

    /// The shell is in a folder the guard can't tell (`cd "$dir"`, `cd +1`). The one it left stays among the places a
    /// command then asks about.
    pub(super) fn lose(&mut self) {
        self.cd(None);
    }

    /// `env -C <folder>` for each of `chdir`: a relative one goes from the one before.
    pub(super) fn enter(&mut self, chdir: &[&str]) {
        for d in chdir {
            // A variable or a substitution: where env goes is known only to the shell.
            self.cwd = if folder_expands(d) { None } else { self.at(d) };
        }
    }

    /// `GIT_DIR` or `GIT_WORK_TREE` is set to `value`: git uses that folder.
    pub(super) fn set_git_env(&mut self, value: &str) {
        if let Some(p) = self.at(value).filter(|_| !folder_expands(value)) {
            self.git_env.push(if p.ends_with(".git") { p.parent().map(Path::to_path_buf).unwrap_or(p) } else { p });
        }
    }

    /// `cd` to a folder with a variable, a substitution, a glob or braces: the shell is somewhere under the path's
    /// literal start (`~/dev/lo*/` is in `~/dev`), or anywhere when it has none (`$X`, `lo*`): then `cd` is the command
    /// that went there.
    pub(super) fn lose_to(&mut self, path: &str, cd: &str) {
        let from = self.cwd.clone().or(self.start.clone()).unwrap_or_default();
        let literal: Vec<&str> = path.split('/').take_while(|p| !folder_expands(p) && !p.contains(['*', '?', '[', '{'])).collect();
        match literal.join("/") {
            l if l.is_empty() && !path.starts_with('/') => self.blind = self.blind.take().or(Some((from, cd.to_string()))),
            l => self.maybe.extend(self.at(if l.is_empty() { "/" } else { &l })),
        }
        self.lose();
    }

    /// The folders the shell has been in during the command that it may go back to (`cd -`, `popd`), or may be in.
    pub(super) fn visited(&self) -> Vec<PathBuf> {
        self.stack.iter().flatten().chain(self.old.iter()).chain(&self.maybe).cloned().collect()
    }
}

/// A command's words as the agent wrote them, near enough to name it: the lexer keeps a `$( )` or backticks as a bare
/// `$`, shown as `$(…)`.
pub(super) fn shown(words: &[String]) -> String {
    let word = |w: &String| {
        let mut out = String::new();
        let mut chars = w.chars().peekable();
        while let Some(c) = chars.next() {
            out.push(c);
            if c == '$' && !chars.peek().is_some_and(|n| n.is_alphanumeric() || "_{@*#?!-$".contains(*n)) {
                out.push_str("(…)");
            }
        }
        out
    };
    words.iter().map(word).collect::<Vec<_>>().join(" ")
}

/// Every change `command`, run in `cwd` with git's `ceiling` folders (GIT_CEILING_DIRECTORIES), makes to a checkout
/// (see the module docs), each folder once. A command the guard can't place (`cd "$dir"`) asks about the checkout around
/// where it may run. The ceiling counts only for a command that is plain git (`plain_git`); any other can move it, so it
/// has none.
pub(crate) fn checkout_changes(command: &str, cwd: &Path, ceiling: &[PathBuf]) -> Vec<Change> {
    let mut found = vec![];
    let start = Some(cwd.to_path_buf());
    let ceiling: Vec<PathBuf> = ceiling.iter().filter(|c| c.is_absolute()).map(|c| real(c.clone())).collect();
    let ceiling = if plain_git(command, cwd, &ceiling) { ceiling } else { vec![] };
    changes(command, &mut Dirs { start: start.clone(), cwd: start, ceiling, ..Default::default() }, 0, &mut found);
    let mut out: Vec<Change> = vec![];
    for c in found {
        // A symlink into a user's checkout counts as that checkout.
        let too_complex = c.unchecked();
        let folder = real(c.folder);
        // Each folder once, and the ask of a command too deep to follow once besides.
        if !out.iter().any(|o| o.unchecked() == too_complex && (too_complex || o.folder == folder)) {
            out.push(Change { folder, ..c });
        }
    }
    // A folder that asks as too complex to check needn't ask again.
    let unchecked: Vec<PathBuf> = out.iter().filter(|c| c.unchecked()).map(|c| c.folder.clone()).collect();
    out.retain(|c| c.unchecked() || !unchecked.contains(&c.folder));
    out
}

/// The command of the Change a command gets when its shell text nests deeper than `MAX_DEPTH`. After a `cd` the guard
/// can't place, it is followed by that `cd`: `(too complex for Loft to check): cd $X`.
pub(super) const TOO_COMPLEX: &str = "(too complex for Loft to check)";

/// Shell text nested deeper than this (`sh -c "eval '...'"`, or `$( )` and backticks in one another) isn't scanned: a kill there runs, and a command there asks.
/// It keeps the hook from running on and on.
pub(super) const MAX_DEPTH: usize = 8;

/// The most work one command may take: each text it runs counts its length in bytes, plus `TEXT_WORK` for following
/// it. Substitutions and heredocs nested in one another are each read once per level, so nesting multiplies the
/// texts. Past this, the command asks, like one too deep.
pub(super) const MAX_WORK: usize = 1 << 20;
pub(super) const TEXT_WORK: usize = 100;

pub(super) fn changes(text: &str, dirs: &mut Dirs, depth: usize, out: &mut Vec<Change>) {
    let work = dirs.work.get() + text.len() + TEXT_WORK;
    dirs.work.set(work);
    match (depth <= MAX_DEPTH && work <= MAX_WORK).then(|| parse(text)).flatten() {
        Some(cmds) => run(&cmds, dirs, depth, out),
        None => {
            // Too deep or too long to follow: it asks, in the folder it starts in, wherever that is.
            let folder = dirs.start.as_deref().map(outermost_checkout).unwrap_or_default();
            out.push(Change { folder, command: TOO_COMPLEX.into() });
        }
    }
}

/// The commands `cmds` (a parse), run in order.
pub(super) fn run(cmds: &[Cmd], dirs: &mut Dirs, depth: usize, out: &mut Vec<Change>) {
    // The folders as each open subshell found them, to go back to when it ends.
    let mut saved: Vec<(usize, Dirs)> = vec![];
    // A change made after a `cd` the guard can't place at all (`blind`) may be in any checkout: Loft asks.
    let blind = |since: (usize, Option<Blind>), out: &mut Vec<Change>| {
        if let (Some((from, cd)), true) = (since.1, out.len() > since.0) {
            out.push(Change { folder: outermost_checkout(&from), command: format!("{TOO_COMPLEX}: {cd}") });
        }
    };
    let mut since = (out.len(), None);
    for (i, cmd) in cmds.iter().enumerate() {
        let scope = &cmd.scope;
        while saved.last().is_some_and(|(s, _)| !scope.contains(s)) {
            *dirs = saved.pop().unwrap().1;
        }
        for &s in &scope[saved.len()..] {
            saved.push((s, dirs.clone()));
        }
        blind(since, out);
        since = (out.len(), dirs.blind.clone());
        let all = &cmd.words;
        // `export GIT_DIR=x`, `declare -x GIT_DIR=x`, `GIT_DIR=x;`: later git commands use that folder.
        if all.first().is_some_and(|w| matches!(base(w), "export" | "declare" | "typeset" | "readonly" | "local")) || all.iter().all(|w| assignment(w).is_some()) {
            for v in all.iter().filter_map(|w| git_env_value(w)) {
                dirs.set_git_env(v);
            }
        }
        // A function's name (`cd() { … }`) isn't a command.
        if cmd.defines {
            continue;
        }
        // A here-document body may run commands (`$(…)`, backticks), whatever command reads it (a herestring's are parsed).
        for t in substitutions(&cmd.expands, &dirs.work) {
            changes(&t, &mut dirs.clone(), depth + 1, out);
        }
        let words = match unwrap(all, &mut false) {
            Run::Words(words) => words,
            Run::Text(text, used) => {
                // Text `env -C <folder> -S '...'` runs is run from that folder.
                let mut inner = dirs.clone();
                inner.enter(&env_chdir(&all[..used]));
                changes(&text, &mut inner, depth + 1, out);
                continue;
            }
        };
        let live = &cmd.live[all.len() - words.len()..];
        // `GIT_DIR=x git ...`, `env GIT_WORK_TREE=x git ...`
        let vars: Vec<&String> = all[..all.len() - words.len()].iter().filter(|w| assignment(w).is_some()).collect();
        let Some((name, args)) = words.split_first() else {
            continue;
        };
        let unknown = |dirs: &Dirs| unknown_in(dirs, None).into_iter().map(|folder| Change { folder, command: words.join(" ") });
        // `source <(…)` and `. =(…)` run text the command makes.
        if matches!(name.as_str(), "source" | ".") && args.iter().any(|a| a.contains("<(") || a.contains("=(")) {
            out.extend(unknown(dirs));
            continue;
        }
        // `source` runs a script in this shell: one from stdin (a heredoc) is read here; a file named by an expansion
        // or stdin may end anywhere.
        if matches!(name.as_str(), "source" | ".") {
            let body = shell_script(cmds, i, &["-s".to_string()]).unwrap_or_default();
            let unsure = dirs.unsure || cmd.maybe || piped(cmds, cmd);
            let was = std::mem::replace(&mut dirs.unsure, unsure);
            changes(&body, dirs, depth + 1, out);
            dirs.unsure = was;
            let file = args.iter().find(|a| !a.starts_with('-') || a.len() == 1);
            if file.is_none_or(|f| f == "-" || expands(f) || f.contains("/dev/")) {
                dirs.lose();
            }
            continue;
        }
        // A shell the guard doesn't read (`tcsh -c 'cd x; …'`, `fish --command`): what it runs is unknown, whatever its flags.
        // So is a command word from an expansion (`$X -C d reset`), braces or a glob (`pnpm{,} install`, `/bin/p*`).
        if (!shell_name(&program(name.trim_start_matches('='))) && unread_shell(name)) || expands(name) || (live.first().copied().unwrap_or(false) && !matches!(name.as_str(), "[" | "[[")) {
            out.extend(unknown(dirs));
            continue;
        }
        let (args, live) = (args, &live[1..]);
        // zsh's `=zsh` is the path of `zsh`. A program is found under any case and Windows extension (`GIT`, `git.exe`);
        // a builtin only as written (`program`).
        let prog = program(base(name.trim_start_matches('=')));
        let name = prog.as_str();
        let chdir = env_chdir(&all[..all.len() - words.len()]);
        // Another program's `cd` or `eval` (`env cd x`, `/x/eval`) runs nothing in this shell: it doesn't move it.
        let builtin = shell_builtin(&all[..all.len() - words.len()], &cmd.quoted, &words[0]);
        let moved = dirs.moved;
        // A move here may leave the shell where it was: it may not run (`false && cd x`, `cd x &`, a function's body,
        // `false && eval 'cd x'`), or bash runs it in a subshell (`cd x | cat`).
        let unsure = cmd.maybe || dirs.unsure || piped(cmds, cmd);
        let (mut cleared, mut olds) = (None, vec![]);
        if builtin && matches!(name, "cd" | "chdir" | "pushd" | "popd") {
            dirs.moved = true;
            cleared = dirs.cleared.take();
            olds = dirs.olds.clone();
            if unsure {
                dirs.maybe.extend(dirs.cwd.clone());
                dirs.cleared = cleared.clone();
                dirs.olds.extend(dirs.old.clone().or(dirs.start.clone()));
            } else {
                dirs.olds.clear();
            }
        }
        let folders = match name {
            // zsh's other name for `cd`.
            "cd" | "chdir" if builtin => {
                let (physical, i) = dir_word(args);
                // zsh's `cd old new` swaps `old` for `new` in the path.
                let two_words = args.iter().filter(|a| !a.starts_with('-') && *a != "}").count() >= 2;
                match i.map(|i| (args[i].as_str(), live[i])) {
                    None => dirs.cd(dirs::home_dir()),
                    Some(("-" | "~-" | "$OLDPWD" | "${OLDPWD}", _)) => {
                        dirs.maybe.extend(olds);
                        match cleared {
                            // Back to a folder the guard couldn't place: it still can't.
                            Some((blind @ Some(_), maybe)) => {
                                dirs.blind = blind;
                                dirs.maybe.extend(maybe);
                                dirs.lose();
                            }
                            Some((None, maybe)) => {
                                dirs.maybe.extend(maybe);
                                dirs.cd(dirs.old.clone());
                            }
                            None => dirs.cd(dirs.old.clone().or(dirs.start.clone())),
                        }
                    }
                    // zsh's `cd -2`, `cd +1`: a folder of the stack, which the guard doesn't follow. After `--` it's a folder.
                    Some((d, _)) if two_words || (stack_entry(d) && !after_dashes(args, i)) => dirs.lose(),
                    // A variable, a substitution, a glob or braces: the guard can't tell where the shell lands.
                    Some((d, live)) if folder_expands(d) || hides(d, live) => dirs.lose_to(d, &shown(words)),
                    Some((d, _)) => {
                        dirs.cd(if physical { dirs.at(d) } else { dirs.at_text(d) });
                        // A `cd` that surely runs to an absolute path (`cd $X; cd /x`): the shell is there, wherever it was.
                        if !unsure && !two_words && (d.starts_with('/') || d == "~" || d.starts_with("~/")) && dirs.cwd.is_some() {
                            dirs.cleared = Some((dirs.blind.take(), std::mem::take(&mut dirs.maybe)));
                        }
                    }
                }
                continue;
            }
            "pushd" if builtin => {
                let (physical, i) = dir_word(args);
                let from = dirs.cwd.clone();
                match i.map(|i| (args[i].as_str(), live[i])) {
                    // `pushd` swaps the top two folders.
                    None => {
                        let to = dirs.stack.pop();
                        dirs.stack.push(from);
                        match to {
                            None if moved => dirs.cd(dirs.start.clone()),
                            to => dirs.cd(to.flatten()),
                        }
                    }
                    // `pushd +1` rotates the stack, which the guard doesn't follow.
                    Some((d, _)) if (stack_entry(d) || d == "-") && !after_dashes(args, i) => {
                        dirs.stack.push(from);
                        dirs.lose();
                    }
                    Some((d, live)) if folder_expands(d) || hides(d, live) => {
                        dirs.stack.push(from);
                        dirs.lose_to(d, &shown(words));
                    }
                    Some((d, _)) => {
                        dirs.stack.push(from);
                        dirs.cd(if physical { dirs.at(d) } else { dirs.at_text(d) });
                    }
                }
                continue;
            }
            "popd" if builtin => {
                // `popd`, `popd -q`: the top folder. Another entry (`popd +1`), or `-n`, isn't one the guard follows.
                let (_, i) = dir_word(args);
                match dirs.stack.pop() {
                    _ if args.iter().any(|a| a == "-n") || i.is_some() => dirs.lose(),
                    Some(to) => dirs.cd(to),
                    None => dirs.cd(dirs.start.clone()),
                }
                continue;
            }
            "cd" | "chdir" | "pushd" | "popd" => continue,
            "sh" | "bash" | "zsh" | "dash" | "ksh" => {
                if let Some(t) = shell_script(cmds, i, args) {
                    let mut inner = dirs.clone();
                    for v in vars.iter().filter_map(|v| git_env_value(v)) {
                        inner.set_git_env(v);
                    }
                    inner.enter(&chdir);
                    changes(&t, &mut inner, depth + 1, out);
                }
                continue;
            }
            "eval" => {
                if builtin {
                    let was = std::mem::replace(&mut dirs.unsure, unsure);
                    changes(&args.join(" "), dirs, depth + 1, out);
                    dirs.unsure = was;
                } else {
                    changes(&args.join(" "), &mut dirs.clone(), depth + 1, out);
                }
                continue;
            }
            _ => {
                // `env -C <folder> cmd` runs cmd there. Where the guard can't tell, each folder it may be in, and where a
                // `cd` that may not have run left it.
                let places = std::iter::once(dirs.cwd.clone()).chain(dirs.maybe.iter().cloned().map(Some));
                let mut folders = vec![];
                for cwd in places {
                    let mut at = Dirs { cwd, ..dirs.clone() };
                    at.enter(&chdir);
                    folders.extend(match at.cwd {
                        Some(_) => command_folders(name, args, live, &vars, &mut at),
                        None => unknown_in(&at, None).into_iter().flat_map(|f| command_folders(name, args, live, &vars, &mut Dirs { cwd: Some(f), ..at.clone() })).collect(),
                    });
                }
                folders
            }
        };
        out.extend(folders.into_iter().map(|folder| Change { folder, command: words.join(" ") }));
    }
    blind(since, out);
}

/// Whether `cmd` is in a pipeline of more than one command, at any level (`{ cd x; } | cat`): bash runs each in a
/// subshell, zsh all but the last.
pub(super) fn piped(cmds: &[Cmd], cmd: &Cmd) -> bool {
    cmd.pipes.iter().any(|&(pipe, place)| place > 0 || cmds.iter().any(|c| c.pipes.contains(&(pipe, 1))))
}

/// The texts `$( … )` and `` ` … ` `` in `s` run (a here-document body), each as written between its brackets. What
/// it reads counts toward `work`: past `MAX_WORK` it stops, and `changes` asks.
pub(super) fn substitutions(s: &str, work: &std::cell::Cell<usize>) -> Vec<String> {
    // A backslash before a newline joins the lines first (`$\<newline>(` is `$(`); an escaped backslash stays as it is.
    let mut c: Vec<char> = vec![];
    let mut chars = s.chars().peekable();
    while let Some(ch) = chars.next() {
        match (ch, chars.peek()) {
            ('\\', Some('\n')) => {
                chars.next();
            }
            ('\\', Some(_)) => {
                c.push(ch);
                c.extend(chars.next());
            }
            _ => c.push(ch),
        }
    }
    let mut out = vec![];
    let mut i = 0;
    while i < c.len() {
        if c[i] == '\\' {
            // `\`` and `\$(` are literal text.
            i += 2;
        } else if c[i] == '$' && c.get(i + 1) == Some(&'(') {
            // Up to its `)`, read as the shell reads it (a `)` in a quote or after a backslash doesn't end it), or to
            // the end of the body.
            let end = lex(&mut Parse::default(), &c, i + 2, Some(')'));
            work.set(work.get() + end - i);
            let body = if end > i + 2 && c[end - 1] == ')' { &c[i + 2..end - 1] } else { &c[i + 2..end] };
            out.push(body.iter().collect());
            i += 2;
        } else if c[i] == '`' {
            // Up to the next backtick that isn't escaped, unescaped as the shell does. Each backtick starts one, whatever
            // pairing the ones before it would make: a backtick in a quote or a comment inside `$(…)` is only text.
            let (body, next) = backtick_body(&c, i + 1, false);
            work.set(work.get() + next - i);
            out.push(body.into_iter().collect());
            i += 1;
        } else {
            i += 1;
        }
        // The `changes` call for the last one asks.
        if work.get() > MAX_WORK {
            break;
        }
    }
    out
}
/// Where cd's and pushd's folder is among `args`, past their options (`-L`, `-P`, `-q`, bundles like `-LP`, up to and
/// including `--`), and whether `-P` is among them (zsh takes it over `-L` in any order). A lone `-` and a stack entry (`-2`, `+1`) are the word.
pub(super) fn dir_word(args: &[String]) -> (bool, Option<usize>) {
    let mut physical = false;
    for (i, a) in args.iter().enumerate() {
        if a == "--" {
            return (physical, Some(i + 1).filter(|&n| n < args.len()));
        }
        if a.len() < 2 || !a.starts_with('-') || stack_entry(a) {
            return (physical, Some(i));
        }
        physical |= a.contains('P');
    }
    (physical, None)
}

/// Whether the word at `i` follows a `--`: a folder, whatever it looks like.
pub(super) fn after_dashes(args: &[String], i: Option<usize>) -> bool {
    i.is_some_and(|i| i > 0 && args[i - 1] == "--")
}

/// `-2` or `+1`: an entry of the directory stack.
pub(super) fn stack_entry(word: &str) -> bool {
    word.len() > 1 && word.starts_with(['-', '+']) && word[1..].bytes().all(|b| b.is_ascii_digit())
}

/// Each `-C <folder>`, `-C<folder>`, `--chdir=<folder>` or `--chdir <folder>` of the `env`s before a command, in order
/// (a relative one goes from the one before), as one option or bundled (`-iC <folder>`).
pub(super) fn env_chdir(prefix: &[String]) -> Vec<&str> {
    let mut found = vec![];
    let mut it = prefix.iter().skip_while(|w| program(w) != "env").skip(1);
    while let Some(o) = it.next() {
        if let Some(d) = o.strip_prefix("--chdir=") {
            found.push(d);
        } else if o == "--chdir" {
            found.extend(it.next().map(String::as_str));
        } else if o.starts_with('-') && !o.starts_with("--") {
            // A bundle: options up to the first that takes a value, which is the rest of the word or the next word.
            let Some(at) = o.find(['C', 'u', 'P', 'S']) else { continue };
            let rest = &o[at + 1..];
            let value = if rest.is_empty() { it.next().map(String::as_str) } else { Some(rest) };
            if o.as_bytes()[at] == b'C' {
                found.extend(value);
            }
        }
    }
    found
}

/// The folders one command (not a `cd`, a shell or an `eval`) changes, run in `dirs`.
pub(super) fn command_folders(name: &str, args: &[String], live: &[bool], vars: &[&String], dirs: &mut Dirs) -> Vec<PathBuf> {
    match name {
        // These read a folder option anywhere: a word from an expansion may be one (`npm install $K`).
        "cargo" | "npm" | "pnpm" | "yarn" | "bun" if hidden_arg(name, args) => with_named(unknown_in(dirs, None), &option_folders(dirs, args)),
        "git" => git_changes(dirs, vars, args, live),
        "cargo" => match flags(args, &["--manifest-path"], CARGO_CHANGES) {
            (manifests, Some(s)) if CARGO_CHANGES.contains(&s) => match manifests[..] {
                [] => dirs.cwd.clone().into_iter().collect(),
                _ => manifests
                    .iter()
                    .flat_map(|&m| match m {
                        m if folder_expands(m) => unknown_in(dirs, None),
                        m => dirs.at(m).and_then(|f| f.parent().map(Path::to_path_buf)).into_iter().collect(),
                    })
                    .collect(),
            },
            _ => vec![],
        },
        pm @ ("npm" | "pnpm" | "yarn" | "bun") => {
            let dir_flags: &[&str] = match pm {
                "npm" => &["--prefix", "-C"],
                "pnpm" => &["--dir", "-C"],
                _ => &["--cwd"],
            };
            // Node folds `..` as text, the kernel after the links: both are asked about.
            let folders = |dir: Option<&str>| match dir {
                None => dirs.cwd.clone().into_iter().collect::<Vec<_>>(),
                Some(d) if folder_expands(d) => unknown_in(dirs, None),
                Some(d) => [dirs.at_text(d), dirs.at(d)].into_iter().flatten().collect(),
            };
            let each = |dirs: Vec<&str>| if dirs.is_empty() { folders(None) } else { dirs.into_iter().flat_map(|d| folders(Some(d))).collect() };
            match flags(args, dir_flags, PM_CHANGES) {
                (dir, Some(s)) if PM_CHANGES.contains(&s) => each(dir),
                (dir, None) if pm == "yarn" => each(dir), // a bare `yarn` installs
                _ => vec![],
            }
        }
        "xcodebuild" => {
            let reads = ["-list", "-showBuildSettings", "-version", "-showsdks", "-showdestinations", "-help"];
            if args.iter().any(|a| reads.contains(&a.as_str())) {
                return vec![];
            }
            // The folder of the project or workspace it names builds there too.
            let named = args.windows(2).filter(|w| matches!(w[0].as_str(), "-project" | "-workspace")).map(|w| w[1].as_str());
            let named: Vec<PathBuf> = named.flat_map(|n| if folder_expands(n) { unknown_in(dirs, None) } else { dirs.at(n).and_then(|p| p.parent().map(Path::to_path_buf)).into_iter().collect() }).collect();
            dirs.cwd.clone().into_iter().chain(named).collect()
        }
        _ => vec![],
    }
}

/// Every value of the folder `options` in `args` (`--dir x`, `--dir=x`, `-Cx`, `-sC x`, `--dir` by a prefix of three or
/// more letters, as npm takes it), since a tool may take the last of a repeated one. And the subcommand: the first word
/// that isn't the word after an option, or is in `subs`; else the first word. (`--filter x` takes a value the guard can't
/// tell from a subcommand.)
pub(super) fn flags<'a>(args: &'a [String], options: &[&str], subs: &[&str]) -> (Vec<&'a str>, Option<&'a str>) {
    let (mut values, mut words, mut after_option) = (vec![], vec![], false);
    // npm reads an attached value that starts with `-` as another option (`--tag=--prefix=x`).
    let mut items: Vec<&str> = vec![];
    for a in args {
        let mut a = a.as_str();
        items.push(a);
        while let Some(v) = a.strip_prefix('-').and_then(|_| a.split_once('=')).map(|(_, v)| v).filter(|v| v.starts_with('-')) {
            items.push(v);
            a = v;
        }
    }
    let mut it = items.into_iter();
    while let Some(a) = it.next() {
        let was = std::mem::replace(&mut after_option, false);
        let name = a.split_once('=').map_or(a, |(n, _)| n);
        let long = |o: &&str| o.starts_with("--") && name.len() > 2 && o.starts_with(name);
        let short = |o: &&str| !o.starts_with("--") && a.starts_with('-') && !a.starts_with("--") && a[1..].contains(&o[1..]);
        if options.iter().any(|o| long(o)) {
            // npm ignores an ambiguous prefix (`--pre`, `--pre=x`): the folder may be the current one.
            if !options.contains(&name) {
                values.push(".");
            }
            match a.strip_prefix(name).and_then(|r| r.strip_prefix('=')) {
                Some(v) => values.push(v),
                // The next word may be a value or the subcommand, so it's both.
                None if !options.contains(&name) => {
                    values.extend(it.clone().next());
                    after_option = true;
                }
                None => values.extend(it.next()),
            }
        } else if let Some(o) = options.iter().find(|o| short(o)) {
            let rest = a[1..].split_once(&o[1..]).map_or("", |(_, r)| r);
            let rest = rest.strip_prefix('=').unwrap_or(rest);
            match rest {
                "" => values.extend(it.next()),
                v => values.push(v),
            }
        } else if !a.starts_with(['-', '+']) {
            words.push((a, was));
        } else {
            after_option = true;
        }
    }
    let sub = words.iter().find(|w| !w.1 || subs.contains(&w.0)).or(words.first()).map(|w| w.0);
    (values, sub)
}

/// Whether an argument of cargo, npm, pnpm, yarn or bun comes from an expansion the guard can't read, other than the
/// attached value of an option that names no folder (`--filter=$PKG`; npm, yarn and bun read a value that starts with `-`
/// as an option: `npm --tag=$K`) or the script after `run`. A separate value (`npm --tag $K`) may be an option itself.
pub(super) fn hidden_arg(tool: &str, args: &[String]) -> bool {
    const VALUED: &[&str] = &["--filter", "-F", "-p", "--package", "--workspace", "-w", "--features", "--bin", "--example", "--test", "--bench", "--target", "--profile", "--loglevel", "--reporter", "--registry", "--tag", "--jobs", "-j", "--color"];
    args.iter().enumerate().any(|(i, a)| {
        let run = i > 0 && matches!(args[i - 1].as_str(), "run" | "run-script") && args[..i - 1].iter().all(|b| b.starts_with('-'));
        let value = if a.starts_with('-') { a.split_once('=').map_or(a.as_str(), |(_, v)| v) } else { a.as_str() };
        folder_expands(value) && !run && !(matches!(tool, "cargo" | "pnpm") && a.split_once('=').is_some_and(|(o, _)| VALUED.contains(&o)))
    })
}

/// Git's own subcommands. Anything else may be an alias, which can run any shell command (`!…`).
pub(super) const GIT_BUILTINS: &[&str] = &[
    "add", "am", "apply", "blame", "branch", "checkout", "cherry-pick", "clean", "clone", "commit", "config", "describe",
    "diff", "fetch", "grep", "init", "log", "ls-files", "merge", "mv", "pull", "push", "rebase", "remote", "reset", "restore",
    "revert", "rev-parse", "rm", "show", "stash", "status", "submodule", "switch", "tag", "worktree",
];

/// Git's global options that take no value and don't change where git looks or what it runs.
pub(super) const GIT_PLAIN_OPTIONS: &[&str] = &["-p", "--paginate", "-P", "--no-pager", "--no-replace-objects", "--no-optional-locks", "--literal-pathspecs", "--no-advice"];

/// Whether `command` is plain git, so it runs with the run's GIT_CEILING_DIRECTORIES: only `git <subcommand> <args>`,
/// one or more joined by `&&` or `;`, each run directly (`plain_shell`), with only the global options git can't be
/// moved by and a built-in subcommand (`plain_git_args`). Anything else may move the ceiling, so the guard walks up.
pub(super) fn plain_git(command: &str, cwd: &Path, ceiling: &[PathBuf]) -> bool {
    let cmds = if plain_shell(command) { parse(command).unwrap_or_default() } else { vec![] };
    !cmds.is_empty()
        && cmds.iter().all(|c| match c.words.split_first() {
            Some((git, args)) if git == "git" => plain_git_args(args, cwd, ceiling),
            _ => false,
        })
}

/// Whether `command` has no shell feature but quotes, `;` and `&&`: no wrapper syntax, pipe, redirection, subshell,
/// expansion, glob, history, comment, background job or second line.
pub(super) fn plain_shell(command: &str) -> bool {
    !command.contains(['$', '`', '\\', '|', '<', '>', '(', ')', '{', '}', '*', '?', '[', ']', '~', '#', '!', '\n']) && !command.replace("&&", "").contains('&')
}

/// Whether git's `args` are global options from `GIT_PLAIN_OPTIONS` or a `-C` inside a `ceiling` folder, then a
/// built-in subcommand. Any other option before the subcommand may take a value (`--namespace x`) or move git.
pub(super) fn plain_git_args(args: &[String], cwd: &Path, ceiling: &[PathBuf]) -> bool {
    let mut it = args.iter().map(String::as_str);
    loop {
        match it.next() {
            Some("-C") => {
                if !it.next().is_some_and(|d| inside_ceiling(d, cwd, ceiling)) {
                    return false;
                }
            }
            Some(o) if GIT_PLAIN_OPTIONS.contains(&o) => {}
            Some(sub) => return GIT_BUILTINS.contains(&sub),
            None => return false,
        }
    }
}

/// Whether `dir`, from `cwd` with symlinks followed, is in one of the `ceiling` folders.
pub(super) fn inside_ceiling(dir: &str, cwd: &Path, ceiling: &[PathBuf]) -> bool {
    resolve(cwd, dir, true).map(real).is_some_and(|d| ceiling.iter().any(|c| crate::sys::within(&d, c)))
}

/// The folders a git command changes, past its global options: its work tree (`--work-tree`, `GIT_WORK_TREE`) and
/// the checkout its repository is in (`--git-dir`, `GIT_DIR`), each by default the repository git finds from the
/// folder (`-C`): the nearest one up, which for an agent's workspace that isn't a clone is the user's checkout around
/// it. Every subcommand changes them but the ones that only read (`git_reads`).
///
/// What the shell expands (braces, globs) or an earlier command of this run may still make (a folder, a link, a
/// `.git` file) hides the folder or repository: then the answer is `unknown_in`.
pub(super) fn git_changes(outer: &mut Dirs, vars: &[&String], args: &[String], live: &[bool]) -> Vec<PathBuf> {
    let mut dirs = outer.clone();
    let literal = named_folders(&dirs, vars, args);
    let (mut tree, mut git_dir) = (None, None);
    for v in vars {
        if let Some(d) = v.strip_prefix("GIT_WORK_TREE=") {
            tree = Some(dirs.at(d));
        } else if let Some(d) = v.strip_prefix("GIT_DIR=") {
            git_dir = Some(dirs.at(d));
        }
    }
    // Braces the shell expands before git sees them (`git -C {../..,reset} --hard`).
    let Some(args) = expand_args(args, live) else { return with_named(unknown_in(&dirs, None), &literal) };
    let hid = |k: usize| args.get(k).is_some_and(|(w, live)| hides(w, *live));
    let mut i = 0;
    let sub = loop {
        let Some((a, _)) = args.get(i) else { return vec![] };
        i += 1;
        let a = a.as_str();
        // An option or subcommand from an expansion (`git $K checkout .`) may be any of them.
        if expands(a) {
            return with_named(unknown_in(&dirs, None), &literal);
        }
        let value = |o: &str| a.strip_prefix(o).and_then(|r| r.strip_prefix('='));
        let takes_value = matches!(a, "-C" | "--work-tree" | "--git-dir" | "-c" | "--namespace" | "--config-env" | "--super-prefix");
        // A variable or a substitution in a folder option: the shell tells git where, the guard can't.
        let dir_option = matches!(a, "-C" | "--work-tree" | "--git-dir");
        if (dir_option && args.get(i).is_some_and(|(d, _)| folder_expands(d))) || ["--work-tree", "--git-dir"].iter().any(|o| value(o).is_some_and(folder_expands)) {
            return with_named(unknown_in(&dirs, None), &literal);
        }
        if hid(i - 1) || (takes_value && hid(i)) {
            let path = if takes_value && hid(i) { args.get(i).map(|w| w.0.as_str()) } else { value("--git-dir").or(value("--work-tree")) };
            return with_named(unknown_in(&dirs, path), &literal);
        }
        let mut next = || {
            i += 1;
            args.get(i - 1).and_then(|(d, _)| dirs.at(d))
        };
        match a {
            "-C" => {
                let to = next();
                dirs.cwd = to;
            }
            "--work-tree" => {
                tree = Some(next());
            }
            "--git-dir" => {
                git_dir = Some(next());
            }
            _ if value("--work-tree").is_some() => {
                tree = Some(value("--work-tree").and_then(|d| dirs.at(d)));
            }
            _ if value("--git-dir").is_some() => {
                git_dir = Some(value("--git-dir").and_then(|d| dirs.at(d)));
            }
            // `-c core.worktree=x` names the work tree as `--work-tree` does.
            "-c" => {
                // A key from an expansion (`-c $K=x`, `-c $E`) may be `core.worktree`.
                if args.get(i).is_some_and(|(w, _)| expands(w.split_once('=').map_or(w.as_str(), |(k, _)| k))) {
                    return with_named(unknown_in(&dirs, None), &literal);
                }
                if let Some((_, v)) = args.get(i).and_then(|(w, _)| w.split_once('=')).filter(|(k, _)| k.eq_ignore_ascii_case("core.worktree")) {
                    // A variable or a substitution, as in any folder option.
                    if folder_expands(v) {
                        return with_named(unknown_in(&dirs, None), &literal);
                    }
                    tree = Some(dirs.at(v));
                }
                i += 1;
            }
            "--config-env" if args.get(i).is_some_and(|(w, _)| w.to_ascii_lowercase().starts_with("core.worktree")) => {
                return with_named(unknown_in(&dirs, None), &literal);
            }
            _ if a.to_ascii_lowercase().starts_with("--config-env=core.worktree") => return with_named(unknown_in(&dirs, None), &literal),
            "--namespace" | "--config-env" | "--super-prefix" => i += 1,
            o if o.starts_with('-') => {}
            sub => break sub,
        }
    };
    let rest: Vec<&str> = args[i..].iter().map(|(w, _)| w.as_str()).collect();
    if git_reads(sub, &rest) || (sub == "config" && rest.iter().any(|a| matches!(*a, "--global" | "--system"))) {
        return vec![];
    }
    // GIT_DIR or GIT_WORK_TREE anywhere in the command: git may use a repository the guard can't follow. A relative
    // one is read from the folder `-C` moves to, not from the one before it.
    // `clone` and `init` make a new repository: in the folder they name, or the folder they run in, not the one around it.
    if let Some(valued) = match sub {
        "clone" => Some(&["--branch", "--origin", "--config", "--depth", "--reference", "--reference-if-able", "--template", "--separate-git-dir", "--upload-pack", "--jobs", "--filter", "--shallow-since", "--shallow-exclude", "--server-option", "--bundle-uri", "-b", "-o", "-c", "-u", "-j"][..]),
        "init" => Some(&["--initial-branch", "--template", "--separate-git-dir", "--object-format", "--ref-format", "-b"][..]),
        _ => None,
    } {
        let (mut words, mut git_dir) = (vec![], None);
        let mut it = rest.iter();
        while let Some(a) = it.next() {
            // Git takes a long option by any unique prefix (`--orig`, `--dep`, `--separate-g`).
            let (name, inline) = a.split_once('=').map_or((*a, None), |(n, v)| (n, Some(v)));
            let long = if name.starts_with("--") { valued.iter().copied().find(|v| *v == name).or_else(|| valued.iter().copied().find(|v| v.starts_with(name))) } else { valued.iter().copied().find(|v| *v == name) };
            match (long, inline) {
                (Some("--separate-git-dir"), Some(d)) => git_dir = Some(d),
                (Some("--separate-git-dir"), None) => git_dir = it.next().copied(),
                (Some(_), None) => drop(it.next()),
                (Some(_), Some(_)) => {}
                (None, _) if !a.starts_with('-') => words.push(*a),
                (None, _) => {}
            }
        }
        // `clone <repository> [<folder>]`, `init [<folder>]`, and the repository's own folder when it's apart.
        let target = words.get(if sub == "clone" { 1 } else { 0 });
        let target = target.map_or(dirs.cwd.clone(), |t| dirs.at(t));
        return [target, git_dir.and_then(|d| dirs.at(d))].into_iter().flatten().collect();
    }
    let found = dirs.cwd.map(|d| repo_root(d, &dirs.ceiling));
    // A `.git` file or link points at the repository, which may be another checkout's.
    let linked = found.as_deref().map(linked_repos).unwrap_or_default();
    // The checkout a `.git` folder belongs to.
    let repos: Vec<PathBuf> = match git_dir {
        Some(d) => d.into_iter().collect(),
        None if linked.is_empty() => found.clone().into_iter().collect(),
        None => linked,
    };
    let repos = repos.into_iter().map(|d| if d.ends_with(".git") { d.parent().map(Path::to_path_buf).unwrap_or(d) } else { d });
    tree.unwrap_or(found).into_iter().chain(repos).chain(outer.git_env.iter().cloned()).collect()
}

/// The folder an assignment to `GIT_WORK_TREE` or `GIT_DIR` names (`GIT_DIR=x/.git` is `x/.git`).
pub(super) fn git_env_value(word: &str) -> Option<&str> {
    word.strip_prefix("GIT_WORK_TREE=").or(word.strip_prefix("GIT_DIR="))
}

/// The folders a git command names with a literal absolute path before its subcommand (`-C`, `--work-tree`, `--git-dir`,
/// `-c core.worktree=`, `GIT_DIR=`, `GIT_WORK_TREE=`), and those an earlier command of the line set: they are asked
/// about even when the folder git runs in is unknown.
pub(super) fn named_folders(dirs: &Dirs, vars: &[&String], args: &[String]) -> Vec<PathBuf> {
    let mut values: Vec<&str> = vars.iter().filter_map(|v| git_env_value(v)).collect();
    let mut it = args.iter().map(String::as_str);
    while let Some(a) = it.next() {
        match a {
            "-C" | "--work-tree" | "--git-dir" => values.extend(it.next()),
            "-c" => values.extend(it.next().and_then(|c| c.split_once('=')).filter(|(k, _)| k.eq_ignore_ascii_case("core.worktree")).map(|(_, v)| v)),
            "--namespace" | "--config-env" | "--super-prefix" => drop(it.next()),
            _ => match a.strip_prefix("--work-tree=").or(a.strip_prefix("--git-dir=")) {
                Some(v) => values.push(v),
                None if a.starts_with('-') || expands(a) => {}
                None => break,
            },
        }
    }
    let absolute = |p: &str| p.starts_with(['/', '~']) || p.starts_with("$HOME") || p.starts_with("${HOME}");
    let paths = values.into_iter().filter(|v| absolute(v) && !folder_expands(v)).filter_map(|v| dirs.at(v));
    paths.map(|p| if p.ends_with(".git") { p.parent().map(Path::to_path_buf).unwrap_or(p) } else { p }).chain(dirs.git_env.iter().cloned()).collect()
}

/// The folders a package manager or cargo is given with a literal absolute folder option (`-C`, `--dir`, `--prefix`, `--cwd`,
/// `--manifest-path`), attached or not: asked about even when another word of the command can't be placed.
pub(super) fn option_folders(dirs: &Dirs, args: &[String]) -> Vec<PathBuf> {
    let mut found = vec![];
    let mut it = args.iter().map(String::as_str);
    while let Some(a) = it.next() {
        let (name, attached) = a.split_once('=').map_or((a, None), |(n, v)| (n, Some(v)));
        if !matches!(name, "-C" | "--dir" | "--prefix" | "--cwd" | "--manifest-path") {
            continue;
        }
        let Some(v) = attached.or_else(|| it.next()) else { break };
        if v.starts_with(['/', '~']) || v.starts_with("$HOME") || v.starts_with("${HOME}") {
            let p = dirs.at(v).filter(|_| !folder_expands(v));
            found.extend(p.map(|p| if name == "--manifest-path" { p.parent().map(Path::to_path_buf).unwrap_or(p) } else { p }));
        }
    }
    found
}

pub(super) fn with_named(mut found: Vec<PathBuf>, named: &[PathBuf]) -> Vec<PathBuf> {
    found.extend(named.iter().cloned());
    found
}

/// What a command whose folder, work tree or repository the guard can't name may change: the folder the literal part of
/// `path` names (`<projects>/lof?` is `<projects>`) and the topmost checkout around where it runs. A folder it can't
/// name isn't asked about.
pub(super) fn unknown_in(dirs: &Dirs, path: Option<&str>) -> Vec<PathBuf> {
    let literal = path.and_then(|p| literal_folder(dirs, p));
    let hidden = dirs.cwd.as_deref().or(dirs.start.as_deref()).map(outermost_checkout);
    literal.into_iter().chain(hidden).chain(dirs.visited()).collect()
}

/// The folder a path with a glob or braces starts from: the parts before the first one that has one.
pub(super) fn literal_folder(dirs: &Dirs, path: &str) -> Option<PathBuf> {
    let mut keep = vec![];
    for part in path.split('/') {
        if part.contains(['*', '?', '[', '{']) {
            break;
        }
        keep.push(part);
    }
    let prefix = keep.join("/");
    dirs.at(if prefix.is_empty() && path.starts_with('/') { "/" } else if prefix.is_empty() { "." } else { &prefix })
}

/// `path` with symlinks followed, even when it doesn't exist yet (a folder `clone` will make): its nearest folder that
/// exists is resolved, and the rest put back on. A dangling symlink on the way counts as where it points.
pub(super) fn real(path: PathBuf) -> PathBuf {
    real_at(path, 0)
}

pub(super) fn real_at(path: PathBuf, links: usize) -> PathBuf {
    for base in path.ancestors() {
        let rest = path.strip_prefix(base).unwrap_or(Path::new(""));
        if let Ok(r) = crate::sys::canonical(base) {
            return if rest.as_os_str().is_empty() { r } else { r.join(rest) };
        }
        // As many links as the system follows (a loop never resolves).
        if links < 40
            && let Ok(to) = std::fs::read_link(base)
        {
            let to = base.parent().map_or(to.clone(), |p| p.join(&to));
            return real_at(to.join(rest), links + 1);
        }
    }
    path
}

/// The checkout git works on from `folder`: the nearest folder up holding a `.git`, or `folder` when none does.
/// Symlinks are followed first, as git does. From below a `ceiling` folder, git doesn't look in it or above.
pub(super) fn repo_root(folder: PathBuf, ceiling: &[PathBuf]) -> PathBuf {
    let folder = real(folder);
    let below = |d: &Path| ceiling.iter().any(|c| d != c && crate::sys::within(d, c));
    let stop = ceiling.iter().any(|c| folder != *c && crate::sys::within(&folder, c));
    folder.ancestors().take_while(|d| !stop || below(d)).find(|d| d.join(".git").exists()).map(Path::to_path_buf).unwrap_or(folder)
}

/// Where a `.git` in `root` that isn't a plain folder (a file `gitdir: x`, or a link to another `.git`) sends git: the
/// checkout that holds that repository, and the one that holds the common repository its `commondir` file names.
pub(super) fn linked_repos(root: &Path) -> Vec<PathBuf> {
    use std::io::Read;
    // The first line of a small file, with `prefix` taken off.
    let line = |file: &Path, prefix: &str| -> Option<String> {
        let mut text = String::new();
        std::fs::File::open(file).ok()?.take(4096).read_to_string(&mut text).ok()?;
        text.lines().next()?.strip_prefix(prefix).map(|l| l.trim().to_string())
    };
    let dot = root.join(".git");
    let Ok(meta) = std::fs::symlink_metadata(&dot) else { return vec![] };
    let target = real(dot.clone());
    let gitdir = if meta.is_file() || (meta.is_symlink() && target.is_file()) {
        let from = if meta.is_file() { root } else { target.parent().unwrap_or(root) };
        match line(&target, "gitdir:") {
            Some(d) => real(from.join(d)),
            None => return vec![],
        }
    } else if meta.is_symlink() {
        target
    } else {
        return vec![];
    };
    // The checkout holding a `.git` folder: the one it is in, else the repository's folder itself.
    let checkout = |d: &Path| d.ancestors().find(|a| a.file_name().is_some_and(|n| n == ".git")).and_then(Path::parent).map_or(d.to_path_buf(), Path::to_path_buf);
    let common = line(&gitdir.join("commondir"), "").map(|c| real(gitdir.join(c)));
    [Some(checkout(&gitdir)), common.map(|c| checkout(&c))].into_iter().flatten().collect()
}

/// The topmost checkout around `folder`: where a command whose target the guard can't list may act.
pub(super) fn outermost_checkout(folder: &Path) -> PathBuf {
    let folder = real(folder.to_path_buf());
    folder.ancestors().filter(|d| d.join(".git").exists()).last().map(Path::to_path_buf).unwrap_or(folder)
}

/// Whether the shell turns `word` into names the guard can't list: it has a glob or braces (`{a,b}`, `{1..3}`) outside
/// quotes (`live`, from the lexer). The ones a git word has are expanded first (`expand_args`).
/// A folder word with a variable, a command substitution or a backtick: where it goes is known only to the shell.
pub(super) fn expands(word: &str) -> bool {
    // `~-`, `~1`: another folder, which the guard can't tell (`~`, `~/x`, `~+` and `~user` of a user that exists it can).
    let other_tilde = word.starts_with('~') && !(word == "~" || word.starts_with("~/") || word == "~+" || word.starts_with("~+/") || tilde_user(word).is_some());
    word.contains(['$', '`']) || other_tilde
}

/// `expands` for a folder option's value: `$HOME` and `${HOME}` at the start are the home folder, which the guard knows.
/// `$PWD` and `$(pwd)` are not: a command can set `PWD`, redefine `pwd`, or run in another folder than the shell expands it in.
pub(super) fn folder_expands(word: &str) -> bool {
    let rest = ["$HOME", "${HOME}"].iter().find_map(|h| word.strip_prefix(h).filter(|r| r.is_empty() || r.starts_with('/'))).unwrap_or(word);
    expands(rest)
}

pub(super) fn hides(word: &str, live: bool) -> bool {
    let braces = word.find('{').is_some_and(|i| !word[..i].ends_with('$') && word[i..].contains('}') && (word[i..].contains(',') || word[i..].contains("..")));
    live && (word.contains(['*', '?', '[']) || braces)
}

/// `args` with the braces of each unquoted word expanded as the shell does, each with whether it still may hold a glob.
/// None when it can't tell: braces in a word that is partly quoted, or an expansion too long to list.
pub(super) fn expand_args(args: &[String], live: &[bool]) -> Option<Vec<(String, bool)>> {
    let mut out = vec![];
    for (a, &live) in args.iter().zip(live) {
        if !live || !a.contains('{') {
            out.push((a.clone(), live));
        } else if a.contains(char::is_whitespace) {
            return None;
        } else {
            let mut budget = 4096;
            out.extend(expand_braces(a, &mut budget)?.into_iter().filter(|w| !w.is_empty()).map(|w| (w, true)));
        }
    }
    Some(out)
}

/// The words the shell makes of `word` by brace expansion: `{a,b}` is two. `${x}`, `{x}` and `{}` are literal, and a
/// sequence (`{1..3}`) stays as it is (`hides`). None past `budget` words.
pub(super) fn expand_braces(word: &str, budget: &mut usize) -> Option<Vec<String>> {
    let b = word.as_bytes();
    let Some(open) = (0..b.len()).find(|&i| b[i] == b'{' && (i == 0 || b[i - 1] != b'$')) else { return Some(vec![word.to_string()]) };
    let (mut depth, mut commas, mut close) = (0, vec![], None);
    for (i, c) in b.iter().enumerate().skip(open) {
        match c {
            b'{' => depth += 1,
            b'}' => {
                depth -= 1;
                if depth == 0 {
                    close = Some(i);
                    break;
                }
            }
            b',' if depth == 1 => commas.push(i),
            _ => {}
        }
    }
    let Some(close) = close.filter(|_| !commas.is_empty()) else { return Some(vec![word.to_string()]) };
    let (pre, post) = (&word[..open], &word[close + 1..]);
    let mut out = vec![];
    let mut start = open + 1;
    for end in commas.iter().chain([&close]) {
        out.extend(expand_braces(&format!("{pre}{}{post}", &word[start..*end]), budget)?);
        start = end + 1;
    }
    *budget = budget.checked_sub(out.len())?;
    Some(out)
}

/// Whether a git subcommand, with its arguments, only reads.
pub(super) fn git_reads(sub: &str, rest: &[&str]) -> bool {
    let has = |opts: &[&str]| rest.iter().any(|a| opts.contains(a));
    let words = || rest.iter().filter(|a| !a.starts_with('-'));
    let first = rest.first().copied();
    match sub {
        "status" | "log" | "diff" | "show" | "fetch" | "rev-parse" | "rev-list" | "ls-files" | "ls-tree" | "ls-remote" | "blame"
        | "grep" | "describe" | "shortlog" | "cat-file" | "show-ref" | "for-each-ref" | "merge-base" | "name-rev"
        | "range-diff" | "cherry" | "check-ignore" | "count-objects" | "var" | "help" | "version" | "patch-id" | "diff-tree"
        | "diff-index" | "diff-files" | "check-ref-format" | "check-attr" | "show-branch" | "whatchanged" | "verify-commit"
        | "verify-tag" => true,
        // Plumbing that writes only with an option: `-w` stores the object, `--lost-found` keeps the dangling ones. Git takes bundled short options (`-wt blob`) and unique long prefixes (`--lost-f`, `--write-t`), so any `w` in a short option and any `--l*` or `--w*` asks. `merge-tree` writes by default, so it always asks.
        "hash-object" | "fsck" => !rest.iter().any(|a| a.starts_with("--l") || a.starts_with("--w") || (a.starts_with('-') && !a.starts_with("--") && a.contains('w'))),
        // Listing: no name given, or a listing option (`--merged` and the like imply `--list`).
        "branch" => {
            let lists = ["--list", "-l", "--show-current", "--contains", "--no-contains", "--merged", "--no-merged", "--points-at"];
            let changes = ["-d", "-D", "--delete", "-m", "-M", "--move", "-c", "-C", "--copy", "-f", "--force", "-u", "--set-upstream-to", "--unset-upstream", "--edit-description"];
            !has(&changes) && !rest.iter().any(|a| a.starts_with("--set-upstream-to=")) && (words().next().is_none() || has(&lists))
        }
        "tag" => !has(&["-d", "--delete", "-a", "-s", "-f", "--force", "-m", "-F", "-u"]) && (words().next().is_none() || has(&["-l", "--list"])),
        "remote" => matches!(first, None | Some("-v" | "--verbose" | "show" | "get-url")),
        "stash" => matches!(first, Some("list" | "show")),
        "clean" => has(&["-n", "--dry-run"]),
        "worktree" => first == Some("list"),
        "submodule" => matches!(first, Some("status" | "summary")),
        "reflog" => matches!(first, None | Some("show" | "exists")),
        // `config <key>` reads it; `config <key> <value>` sets it.
        "config" => {
            let sets = rest.iter().any(|a| ["--unset", "--add", "--replace", "--remove", "--rename", "--edit", "-e"].iter().any(|o| a.starts_with(o)));
            has(&["--get", "--get-all", "--get-regexp", "--get-urlmatch", "--list", "-l"])
                || matches!(first, Some("get" | "list"))
                || (!sets && words().count() == 1)
        }
        _ => false,
    }
}

/// `~name` or `~name/rest` with the home folder of the user `name` (from the user database). None when there is no such user.
#[cfg(unix)]
pub(super) fn tilde_user(path: &str) -> Option<String> {
    let (name, rest) = path.strip_prefix('~')?.split_once('/').map_or((&path[1..], ""), |(n, r)| (n, &path[path.len() - r.len() - 1..]));
    if name.is_empty() || !name.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.')) {
        return None;
    }
    let name = std::ffi::CString::new(name).ok()?;
    let mut buf = vec![0 as libc::c_char; 4096];
    let mut pw: libc::passwd = unsafe { std::mem::zeroed() };
    let mut found: *mut libc::passwd = std::ptr::null_mut();
    // SAFETY: the buffer outlives the call, and `pw_dir` is read before it is dropped.
    let home = unsafe {
        libc::getpwnam_r(name.as_ptr(), &mut pw, buf.as_mut_ptr(), buf.len(), &mut found);
        if found.is_null() || pw.pw_dir.is_null() {
            return None;
        }
        std::ffi::CStr::from_ptr(pw.pw_dir).to_string_lossy().into_owned()
    };
    Some(format!("{home}{rest}"))
}

/// Windows has no user database to look `~name` up in.
#[cfg(not(unix))]
pub(super) fn tilde_user(_path: &str) -> Option<String> {
    None
}

/// `path` from `cwd`, `~` and `$HOME` expanded, a Git Bash path (`/c/...`, `/tmp`) read where Git Bash mounts it on
/// Windows, and `..` folded (after the links on the way are followed when `physical`). None when it holds another
/// variable or a substitution, or is a Git Bash path Loft can't place (`/proc/self/cwd`).
pub(super) fn resolve(cwd: &Path, path: &str, physical: bool) -> Option<PathBuf> {
    let home = || dirs::home_dir().map(|h| h.to_string_lossy().into_owned());
    let path = match path {
        p if p.starts_with('/') => crate::sys::from_bash_path(p)?.into_owned(),
        p if p == "~" || p.starts_with("~/") => format!("{}{}", home()?, &p[1..]),
        p if p.starts_with("$HOME") => format!("{}{}", home()?, &p[5..]),
        p if p.starts_with("${HOME}") => format!("{}{}", home()?, &p[7..]),
        // `~-`, `~1`: another folder the guard can't tell.
        p if p.starts_with('~') => tilde_user(p)?,
        p => p.to_string(),
    };
    if path.contains(['$', '`']) {
        return None;
    }
    let mut out = PathBuf::new();
    for c in cwd.join(path).components() {
        match c {
            // Git and the kernel follow a link before they go up: `lnk/..` is the folder holding what `lnk` points at.
            // The shell's `cd` folds the text (`physical` is false).
            Component::ParentDir => {
                if physical {
                    out = real(out);
                }
                out.pop();
            }
            Component::CurDir => {}
            c => out.push(c),
        }
    }
    Some(out)
}
