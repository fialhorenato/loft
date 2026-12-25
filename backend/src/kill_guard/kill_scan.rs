//! The kill scan: kills that skip Loft's, and programs Loft can't watch.

use super::*;

/// What a piece of shell text, or one simple command in it, does that the guard cares about.
#[derive(Default, Clone, Copy)]
pub(super) struct Found {
    /// A kill that skips Loft's on its own: by path, through `sudo`, `command` or `builtin`, with PATH reset, or in
    /// another shell.
    pub(super) unscoped: bool,
    /// Any kill, pkill or killall.
    pub(super) kill: bool,
    /// Changes PATH (`PATH=/bin; xargs kill` finds the real kill), or unsets it.
    pub(super) path: bool,
    /// The first program it runs that can stop any process and that Loft can't watch (`UNWATCHED`): the user is asked.
    pub(super) asks: Option<&'static str>,
    /// Part of it nests past `MAX_DEPTH`, where a kill isn't looked for: Loft asks the user.
    pub(super) deep: bool,
}

impl Found {
    pub(super) fn add(&mut self, f: Found) {
        self.unscoped |= f.unscoped;
        self.kill |= f.kill;
        self.path |= f.path;
        self.asks = self.asks.or(f.asks);
        self.deep |= f.deep;
    }
}

/// `shell`: the text runs in a shell of its own, which has no `kill` function from Loft.
pub(super) fn scan(text: &str, depth: usize, shell: bool) -> Found {
    let mut f = Found::default();
    let Some(cmds) = (depth <= MAX_DEPTH).then(|| parse(text)).flatten() else {
        f.deep = true;
        return f;
    };
    for i in 0..cmds.len() {
        f.add(scan_command(&cmds, i, depth, shell));
    }
    f
}

/// The kill tools Loft's functions stand in for (`taskkill` only on Windows).
pub(super) const KILLS: [&str; 4] = ["kill", "pkill", "killall", "taskkill"];

/// Programs that can stop any process in a way the guard can't read (PowerShell's `Stop-Process`, `wmic process ...
/// delete`, `tskill`) and Loft has no function for: a command that runs one, by any spelling, asks the user, like one
/// too complex to check.
pub(super) const UNWATCHED: [&str; 4] = ["powershell", "pwsh", "wmic", "tskill"];

/// What one simple command does, through its wrappers and any shell text it hands on.
pub(super) fn scan_command(cmds: &[Cmd], i: usize, depth: usize, shell: bool) -> Found {
    let mut f = Found::default();
    // A command that only assigns, PATH among them (`PATH=/bin; ...`, `path+=(/bin)`).
    f.path |= cmds[i].words.iter().all(|w| assignment(w).is_some()) && cmds[i].words.iter().any(|w| sets_path(w));
    let mut runs = vec![cmds[i].words.clone()];
    while let Some(words) = runs.pop() {
        let mut bypass = false;
        let words = match unwrap(&words, &mut bypass) {
            Run::Words(words) => words,
            Run::Text(text, _) => {
                f.add(scan(&text, depth + 1, true));
                continue;
            }
        };
        let Some((name, args)) = words.split_first() else { continue };
        let prog = program(name);
        if let Some(p) = unwatched_program(name) {
            f.asks = f.asks.or(Some(p));
            continue;
        }
        if let Some(k) = kill_program(name) {
            f.kill = true;
            // A path, or another spelling Windows finds (`taskkill.exe`, `KILL`), runs the real command, not Loft's
            // function.
            f.unscoped |= bypass || name != k || (k == "kill" && shell);
            continue;
        }
        if prog == "cmd" {
            if let Some(text) = cmd_text(args).or_else(|| shell_script(cmds, i, &[])) {
                f.add(scan_cmd(&text, depth + 1));
            }
            continue;
        }
        // A shell by any spelling Windows finds (`bash.exe`, `"C:\Program Files\Git\bin\bash.exe"`).
        if shell_name(&prog) {
            if let Some(text) = shell_script(cmds, i, args) {
                f.add(scan(&text, depth + 1, true));
            }
            continue;
        }
        // Git Bash's `start` (`/usr/bin/start`) runs its command through cmd's, which gets the words quoted as Git Bash
        // passes them on: only the ones with a space, or empty.
        if prog == "start" {
            let line: Vec<String> = words.iter().map(|w| if w.is_empty() || w.contains(char::is_whitespace) { format!("\"{w}\"") } else { w.clone() }).collect();
            f.add(scan_cmd(&line.join(" "), depth + 1));
            continue;
        }
        match base(name) {
            _ if prog == "find" => runs.extend(find_execs(args)),
            "eval" => f.add(scan(&args.join(" "), depth + 1, shell)),
            "unset" => f.path |= args.iter().any(|a| a == "PATH" || a == "path"),
            "export" | "typeset" | "declare" | "local" | "readonly" => f.path |= args.iter().any(|a| sets_path(a)),
            _ => {}
        }
    }
    f
}

/// The kill tool a command name runs, by any spelling (see [`program`]).
pub(super) fn kill_program(name: &str) -> Option<&'static str> {
    let p = program(name);
    KILLS.iter().copied().find(|k| *k == p)
}

/// The `UNWATCHED` program a command name runs, by any spelling (see [`program`]).
pub(super) fn unwatched_program(name: &str) -> Option<&'static str> {
    let p = program(name);
    UNWATCHED.iter().copied().find(|u| *u == p)
}

/// The command line `cmd` runs after `/c`, `/k` or `/r` (in any case, attached or not, and written `//c` in Git Bash,
/// which would read `/c` as a path). Switches may share a word (`/d/c`, `/q//c`). None when it reads its commands
/// from stdin.
pub(super) fn cmd_text(args: &[String]) -> Option<String> {
    for (at, a) in args.iter().enumerate() {
        let mut opt = a.as_str();
        loop {
            opt = opt.strip_prefix("//").or_else(|| opt.strip_prefix('/'))?;
            if opt.starts_with(['c', 'C', 'k', 'K', 'r', 'R']) {
                let rest = std::iter::once(&opt[1..]).chain(args[at + 1..].iter().map(String::as_str));
                return Some(rest.collect::<Vec<_>>().join(" "));
            }
            // A switch ends at the next `/`, or with its word.
            let Some(next) = opt.find('/') else { break };
            opt = &opt[next..];
        }
    }
    None
}

/// What a word cmd may run as its program finds: a kill tool or an `UNWATCHED` program, read as the whole word (a path:
/// `C:/Windows/System32/taskkill.exe`) or, unquoted, up to its first `/`, where cmd ends a program's name
/// (`taskkill/pid 1`).
pub(super) fn cmd_word(word: &str, quoted: bool) -> Found {
    let word = word.trim_start_matches('@');
    let head = if quoted { word } else { word.split('/').next().unwrap_or_default() };
    let mut f = Found::default();
    for name in [word, head] {
        if kill_program(name).is_some() {
            (f.kill, f.unscoped) = (true, true);
        }
        f.asks = f.asks.or(unwatched_program(name));
    }
    f
}

/// What a `cmd` command line runs (see the module docs): each command in it, split at `&`, `|`, `(`, `)` and new lines
/// outside quotes (with `^` escaping a character), past `@`, `call`, `start` and its options, a `for`'s `do`, and in an
/// `if` any word. cmd has none of Loft's functions and finds the real taskkill, so any kill tool it runs skips Loft's.
pub(super) fn scan_cmd(text: &str, depth: usize) -> Found {
    let mut f = Found::default();
    if depth > MAX_DEPTH {
        f.deep = true;
        return f;
    }
    // Each command's words, and whether each was quoted.
    let mut commands: Vec<Vec<(String, bool)>> = vec![vec![]];
    let (mut word, mut quoted, mut in_quote, mut started) = (String::new(), false, false, false);
    let mut chars = text.chars();
    while let Some(ch) = chars.next() {
        let end_word = |words: &mut Vec<(String, bool)>, word: &mut String, quoted: &mut bool, started: &mut bool| {
            if std::mem::take(started) {
                words.push((std::mem::take(word), std::mem::take(quoted)));
            }
        };
        match ch {
            '"' => {
                in_quote = !in_quote;
                (quoted, started) = (true, true);
            }
            '^' if !in_quote => {
                if let Some(next) = chars.next() {
                    word.push(next);
                    started = true;
                }
            }
            '&' | '|' | '(' | ')' | '\n' | '\r' if !in_quote => {
                end_word(commands.last_mut().unwrap(), &mut word, &mut quoted, &mut started);
                commands.push(vec![]);
            }
            c if c.is_whitespace() && !in_quote => end_word(commands.last_mut().unwrap(), &mut word, &mut quoted, &mut started),
            c => {
                word.push(c);
                started = true;
            }
        }
    }
    if started {
        commands.last_mut().unwrap().push((word, quoted));
    }
    for words in commands {
        let mut k = 0;
        while let Some((w, q)) = words.get(k) {
            let w = w.trim_start_matches('@');
            // cmd ends an unquoted program name at a `/` (`cmd/c`, `start/b`): the rest of the word is its switches.
            let (head, switches) = match w.find('/') {
                Some(at) if !q && !program(&w[..at]).is_empty() => (&w[..at], &w[at..]),
                _ => (w, ""),
            };
            match program(head).as_str() {
                // `do` and `else` start a command after a `for`'s or an `if`'s parentheses.
                "" | "call" | "do" | "else" => k += 1,
                "start" => {
                    // `/d <folder>` may take the next word as its value, and Git Bash may have dropped a title's
                    // quotes: any kill among its words counts.
                    words[k + 1..].iter().for_each(|(x, q)| f.add(cmd_word(x, *q)));
                    k += 1;
                    // Its options (`/b`, `/min`) and its window's title (a quoted word, with more after it), in any order.
                    let mut titled = false;
                    loop {
                        match words.get(k) {
                            Some((o, false)) if o.starts_with('/') => k += 1,
                            Some((_, true)) if !titled && words.len() > k + 1 => (titled, k) = (true, k + 1),
                            _ => break,
                        }
                    }
                }
                "for" => match words[k..].iter().position(|(d, q)| !q && d.eq_ignore_ascii_case("do")) {
                    Some(at) => k += at + 1,
                    None => break,
                },
                "if" => {
                    words[k + 1..].iter().for_each(|(x, q)| f.add(cmd_word(x, *q)));
                    break;
                }
                "cmd" => {
                    let args: Vec<String> = std::iter::once(switches).filter(|s| !s.is_empty()).map(String::from).chain(words[k + 1..].iter().map(|(x, _)| x.clone())).collect();
                    if let Some(text) = cmd_text(&args) {
                        f.add(scan_cmd(&text, depth + 1));
                    }
                    break;
                }
                _ => {
                    f.add(cmd_word(w, *q));
                    break;
                }
            }
        }
    }
    f
}

/// Whether a word assigns PATH (or zsh's `path` array) so that another folder comes before Loft's: anything but
/// adding to the end (`PATH="$PATH:/opt/bin"`).
pub(super) fn sets_path(w: &str) -> bool {
    let Some(name @ ("PATH" | "path")) = assignment(w) else { return false };
    let value = w.split_once('=').map_or("", |(_, v)| v);
    !(name == "PATH" && (value.starts_with("$PATH") || value.starts_with("${PATH}")) || w.starts_with("PATH+="))
}

/// The commands `find` runs with `-exec`, `-execdir`, `-ok` and `-okdir`.
pub(super) fn find_execs(args: &[String]) -> Vec<Vec<String>> {
    let mut execs = vec![];
    let mut it = args.iter();
    while let Some(a) = it.next() {
        if matches!(a.as_str(), "-exec" | "-execdir" | "-ok" | "-okdir") {
            execs.push(it.by_ref().take_while(|w| *w != ";" && *w != "+").cloned().collect());
        }
    }
    execs
}

/// The script a shell runs, when the guard can read it: its `-c` text, or what it reads on stdin (a heredoc, a
/// herestring, or an `echo`, `printf` or `cat <<EOF` piped in). None when it runs a script file.
pub(super) fn shell_script(cmds: &[Cmd], i: usize, args: &[String]) -> Option<String> {
    let (mut rest, mut stdin) = (args, false);
    while let Some((a, tail)) = rest.split_first() {
        if a == "--" {
            rest = tail;
            break;
        }
        if !a.starts_with(['-', '+']) {
            break;
        }
        rest = tail;
        let flags = &a[1..];
        if a.starts_with("--") {
            if a == "--rcfile" || a == "--init-file" {
                rest = rest.get(1..).unwrap_or_default();
            }
            continue;
        }
        if a.starts_with('-') && flags.contains('c') {
            return rest.iter().find(|a| *a != "--").cloned(); // `sh -c -- 'script'`
        }
        stdin |= a.starts_with('-') && flags.contains('s');
        if flags.ends_with(['o', 'O']) {
            rest = rest.get(1..).unwrap_or_default();
        }
    }
    // `zsh /dev/stdin` reads the script from stdin like `-s`.
    stdin |= rest.first().is_some_and(|f| f == "-" || f.contains("/dev/") || f.contains("/proc/"));
    if !rest.is_empty() && !stdin {
        return None;
    }
    let c = &cmds[i];
    let mut text = c.stdin.clone();
    for up in cmds.iter().filter(|up| up.pipes.iter().any(|&(p, at)| c.pipes.contains(&(p, at + 1)))) {
        if let Run::Words([name, args @ ..]) = unwrap(&up.words, &mut false) {
            match program(name).as_str() {
                "echo" | "printf" => text += &args.join(" ").replace("\\n", "\n"),
                "cat" => text += &up.stdin,
                _ => {}
            }
            text.push('\n');
        }
    }
    Some(text)
}

/// A shell the guard reads.
pub(super) fn shell_name(name: &str) -> bool {
    matches!(name, "sh" | "bash" | "zsh" | "dash" | "ksh")
}

/// A shell the guard can't read: a known one by its name under any path (`./tcsh`, `../bin/fish`), or any bare name or absolute path
/// ending in `sh` (csh, fish, oksh, rzsh, pwsh, ...), with a version (`zsh-5.9`, `ksh93`), but not sh, bash, zsh, dash or ksh
/// themselves, which it reads, nor `ssh`. A script (`./build.sh`, `scripts/test.sh`) or an everyday command that ends in `sh` (`hash`,
/// `rehash`, `trash`) isn't one.
pub(super) fn unread_shell(name: &str) -> bool {
    let name = name.trim_start_matches('=');
    let whole = base(name).to_lowercase();
    let b = whole.trim_end_matches(|c: char| c.is_ascii_digit() || matches!(c, '.' | '-')).trim_end_matches(".exe");
    if shell_name(&whole) || whole == "ssh" {
        return false;
    }
    // A version of a shell it reads (`zsh-5.9`, `bash5`, `ksh93`) is one it can't tell from another program.
    if shell_name(b) {
        return true;
    }
    let listed = matches!(b, "csh" | "tcsh" | "fish" | "oksh" | "pdksh" | "mksh" | "lksh" | "posh" | "rbash" | "rzsh" | "yash" | "ash" | "hush" | "xonsh" | "pwsh" | "nsh" | "osh" | "ion" | "nu" | "rc" | "es" | "elvish" | "busybox" | "powershell");
    let script = (name.contains('/') && !name.starts_with('/')) || whole.ends_with(".sh");
    let everyday = matches!(b, "hash" | "rehash" | "trash" | "publish" | "mosh" | "refresh" | "flush" | "finish" | "push" | "stash" | "squash" | "crash" | "wash");
    listed || (!script && !everyday && b.ends_with("sh"))
}
