//! Splits shell text into simple commands, and reads their words.

use super::*;

pub(super) fn base(name: &str) -> &str {
    name.rsplit('/').next().unwrap_or_default()
}

/// Shell builtins the guards match by name. Only the exact name is the builtin: `EVAL` or `CD` is a program (macOS
/// runs /usr/bin/cd, which moves nothing) or no command at all.
pub(super) const BUILTINS: &[&str] = &["cd", "chdir", "pushd", "popd", "eval", "source", "alias", "unalias", "trap", "exec", "builtin", "export", "declare", "typeset", "local", "readonly", "unset", "unfunction", "unhash", "functions", "hash", "enable", "disable", "noglob", "nocorrect", "coproc", "repeat"];

/// The program a command word runs, as both guards match it: its name without the path (its last part, after `/`, `\\`
/// or a drive's `:`), case-folded and without a Windows `.exe`, `.cmd`, `.bat` or `.com`. macOS and Windows find a
/// program under any case (`GIT`, and `baſh` with a long s, run git and bash), and Windows under those extensions
/// (`git.exe`, `npm.cmd`, `C:\\Windows\\System32\\taskkill.exe`). A shell builtin's name is kept as written.
pub(super) fn program(name: &str) -> String {
    let written = name.rsplit(['/', '\\', ':']).next().unwrap_or_default();
    // Case folding as APFS does it: lower case, and the letters that fold to ASCII ones lower case leaves alone.
    let mut folded = String::new();
    for c in written.chars().flat_map(char::to_lowercase) {
        match c {
            'ſ' => folded.push('s'),
            'ß' => folded.push_str("ss"),
            'ﬀ' => folded.push_str("ff"),
            'ﬁ' => folded.push_str("fi"),
            'ﬂ' => folded.push_str("fl"),
            'ﬃ' => folded.push_str("ffi"),
            'ﬄ' => folded.push_str("ffl"),
            'ﬅ' | 'ﬆ' => folded.push_str("st"),
            c => folded.push(c),
        }
    }
    let folded = match folded.rsplit_once('.') {
        Some((stem, "exe" | "cmd" | "bat" | "com")) if !stem.is_empty() => stem.to_string(),
        _ => folded,
    };
    if BUILTINS.contains(&folded.as_str()) && folded != written { written.to_string() } else { folded }
}

/// The name a `NAME=value` (or `NAME+=value`) word assigns.
pub(super) fn assignment(w: &str) -> Option<&str> {
    let (k, _) = w.split_once('=')?;
    let k = k.strip_suffix('+').unwrap_or(k);
    (!k.is_empty() && k.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')).then_some(k)
}

pub(super) const KEYWORDS: &[&str] = &["!", "{", "}", "always", "if", "then", "else", "elif", "fi", "do", "done", "while", "until", "esac"];

/// Whether the next word after `words` is in command position, where a keyword counts: past keywords and a
/// `function NAME...`. A quoted word (`quoted` says which) is no keyword.
pub(super) fn command_position(words: &[String], quoted: &[bool]) -> bool {
    let keyword = |i: usize| !quoted.get(i).copied().unwrap_or(false) && (KEYWORDS.contains(&words[i].as_str()) || words[i] == "time");
    // Keywords and `function NAME...`, in any order (`{ function f { function g {`).
    let mut from = 0;
    loop {
        from += (from..words.len()).take_while(|&i| keyword(i)).count();
        if !(words.get(from).is_some_and(|f| f == "function") && !quoted[from]) {
            break;
        }
        let names = (from + 1..words.len()).take_while(|&i| !keyword(i)).count();
        if names == 0 {
            return false;
        }
        from += 1 + names;
    }
    (from..words.len()).all(keyword)
}

/// Whether a `cd`, `pushd` or `popd` is the shell's own: what `unwrap` peeled off before it (`prefix`, with `quoted` for each
/// word) is, in this order, unquoted keywords, `time` and `!` (and a `function`'s names), then unquoted assignments to
/// valid names, then at most one of `builtin`, `noglob`, `nocorrect` and `-`; and its name (`name`, as written) isn't a
/// path. Another program's `cd` (`env cd x`, `/usr/bin/cd x`, `"time" cd x`) succeeds and the shell stays where it was.
pub(super) fn shell_builtin(prefix: &[String], quoted: &[bool], name: &str) -> bool {
    if name.contains('/') {
        return false;
    }
    // 0: keywords, 1: assignments, 2: a modifier.
    let (mut phase, mut names, mut timed) = (0, false, false);
    for (w, &q) in prefix.iter().zip(quoted) {
        if names {
            if q || !KEYWORDS.contains(&w.as_str()) {
                continue;
            }
            names = false;
        }
        let keyword = !q && (KEYWORDS.contains(&w.as_str()) || matches!(w.as_str(), "time" | "function"));
        let assign = !q && assignment(w).is_some_and(|k| !k.starts_with(|c: char| c.is_ascii_digit()));
        let modifier = !q && matches!(w.as_str(), "builtin" | "noglob" | "nocorrect" | "-");
        if keyword && phase == 0 && !(w == "time" && std::mem::replace(&mut timed, true)) {
            names = w == "function";
        } else if assign && phase <= 1 {
            phase = 1;
        } else if modifier && phase < 2 {
            phase = 2;
        } else {
            return false;
        }
    }
    true
}

/// What a simple command runs once its wrappers are peeled off.
pub(super) enum Run<'a> {
    Words(&'a [String]),
    /// Shell text a wrapper runs (`watch 'pkill x'`, `env -S '...'`), and how many of the words before it the wrappers used.
    Text(String, usize),
}

/// The command a simple command runs: past variable assignments, shell keywords and wrappers that run the
/// command they're given (`sudo`, `env`, `xargs`, `nohup`, `watch`, ...). `command -v` runs nothing. `bypass` is set
/// when a wrapper skips the shell's functions or PATH (`sudo`, `doas`, `command`, `builtin`).
pub(super) fn unwrap<'a>(words: &'a [String], bypass: &mut bool) -> Run<'a> {
    let rest = |i: usize| words.get(i..).unwrap_or_default();
    let mut i = 0;
    while let Some(w) = words.get(i) {
        if assignment(w).is_some() || KEYWORDS.contains(&w.as_str()) {
            // `PATH=/bin xargs kill` finds the real kill.
            *bypass |= sets_path(w);
            i += 1;
            // zsh's short `if [[ … ]] cmd`: the condition is not the command.
            // The command follows the last `]]` (`[[ a ]] && [[ b ]] cmd`, a quoted `]]`, `if ! [[ … ]] cmd`).
            let j = i + words[i..].iter().take_while(|c| *c == "!").count();
            if matches!(w.as_str(), "if" | "elif" | "while" | "until") && words.get(j).is_some_and(|c| c == "[[") {
                i = words[j..].iter().rposition(|c| c == "]]").map_or(words.len(), |e| j + e + 1);
            }
            continue;
        }
        // `[[ a ]] cmd` after `&&`: the condition of zsh's short `if`, not the command.
        if w == "[[" && words[i..].iter().rposition(|c| c == "]]").is_some_and(|e| i + e + 1 < words.len()) {
            i += words[i..].iter().rposition(|c| c == "]]").unwrap_or_default() + 1;
            continue;
        }
        if w == "function" {
            // and the function's names: `function f { pkill x; }`, `function f g { pkill x; }`
            i += 1;
            while words.get(i).is_some_and(|n| !KEYWORDS.contains(&n.as_str())) {
                i += 1;
            }
            continue;
        }
        // `env -iC <folder>`: a bundle whose last option takes the next word.
        let ends_valued = |o: &str| !o.starts_with("--") && o.find(['C', 'u', 'P', 'S']).is_some_and(|at| at + 1 == o.len());
        // Each wrapper with its options that take a value.
        let prog = program(w);
        let name = prog.as_str();
        let valued: &[&str] = match name {
            "sudo" => &["-u", "-g", "-C", "-D", "-h", "-p", "-r", "-t", "-U", "-T"],
            "doas" => &["-u", "-C"],
            "env" => &["-u", "-C", "-P", "--chdir"],
            "xargs" => &["-n", "-I", "-L", "-P", "-s", "-E", "-J", "-R", "-S", "-d", "-a"],
            "parallel" => &["-j", "-n", "-N", "-S", "-I", "-a", "-d", "-E", "--jobs", "--delay", "--timeout"],
            "nice" => &["-n"],
            "timeout" => &["-s", "-k"],
            "caffeinate" => &["-t", "-w"],
            "exec" => &["-a"],
            "stdbuf" => &["-i", "-o", "-e"],
            "arch" => &["-arch", "-e", "-d"],
            "watch" => &["-n", "--interval"],
            "script" => &["-t", "-T", "-E", "-I", "-O", "-B"],
            "command" | "builtin" | "nohup" | "time" | "chronic" | "repeat" | "noglob" | "nocorrect" | "coproc" | "-" => &[],
            _ => return Run::Words(rest(i)),
        };
        *bypass |= matches!(name, "sudo" | "doas" | "command" | "builtin");
        i += 1;
        while let Some(o) = words.get(i).filter(|o| o.starts_with('-')) {
            i += 1;
            match (name, o.as_str()) {
                (_, "--") => break,
                ("command", o) if o.contains(['v', 'V']) => return Run::Words(&[]),
                // `env -S '...'`, `-iS '...'`, `-iS'...'`: env splits the string into its own options and a command.
                ("env", "--split-string") => return Run::Text(format!("env {}", rest(i).join(" ")), i),
                ("env", o) if o.starts_with("--split-string=") => return Run::Text(format!("env {} {}", &o["--split-string=".len()..], rest(i).join(" ")), i),
                ("env", o) if !o.starts_with("--") && o[1..].find(['C', 'u', 'P', 'S']).is_some_and(|at| o.as_bytes()[at + 1] == b'S') => {
                    let attached = &o[o[1..].find('S').unwrap_or_default() + 2..];
                    return Run::Text(format!("env {attached} {}", rest(i).join(" ")), i);
                }
                ("script", "-c" | "--command") => return Run::Text(rest(i).first().cloned().unwrap_or_default(), i),
                // A command run with an emptied environment, another PATH or a variable unset (`env -u PATH`).
                ("env", o) if o == "-" || o.starts_with("--ignore") || o.starts_with("--unset") || (!o.starts_with("--") && o.contains(['i', 'P', 'u'])) => {
                    *bypass = true;
                    if valued.contains(&o) || ends_valued(o) {
                        i += 1;
                    }
                }
                (_, o) if valued.contains(&o) || (name == "env" && ends_valued(o)) => i += 1,
                _ => {}
            }
        }
        match name {
            "timeout" | "script" | "repeat" => i += 1, // the duration, the typescript file, the count
            "watch" => return Run::Text(rest(i).join(" "), i),
            "parallel" => return Run::Text(rest(i).iter().take_while(|w| !w.starts_with(":::")).cloned().collect::<Vec<_>>().join(" "), i),
            _ => {}
        }
    }
    Run::Words(rest(i))
}

/// One simple command, and where its input comes from and its output goes.
#[derive(Default)]
pub(super) struct Cmd {
    /// Its words with quotes removed. Redirections aren't words.
    pub(super) words: Vec<String>,
    /// Whether each word has a `*`, `?`, `[` or `{` the shell expands: one outside any quotes. A quoted one is a plain
    /// character, and a partly quoted word with an unquoted one counts.
    pub(super) live: Vec<bool>,
    /// Whether each word has a quoted or escaped part: such a word is no keyword.
    pub(super) quoted: Vec<bool>,
    /// The files its redirections write or read.
    pub(super) targets: Vec<String>,
    /// Each pipeline it sits in, from the outermost (one a compound command it's in sits in) in: the pipeline and
    /// its place there.
    pub(super) pipes: Vec<(usize, usize)>,
    /// Its heredoc bodies and herestrings.
    pub(super) stdin: String,
    /// The part of `stdin` a shell expands: herestrings and unquoted here-document bodies.
    pub(super) expands: String,
    /// The subshells it runs in (`( )`, `$( )`, backticks), outermost first, by number: a `cd` there stays there.
    pub(super) scope: Vec<usize>,
    /// `NAME()` follows it: it is a function's name.
    pub(super) defines: bool,
    /// It may not run, or runs in the background: it comes after `&&` or `||`, before `&`, or in an `if`, a loop, a
    /// `case` or a function's body. A `cd` there may leave the shell where it was.
    pub(super) maybe: bool,
}

#[derive(Clone, Copy)]
pub(super) enum Redirect {
    /// The target is a file or a file descriptor (`2>&1`).
    File,
    /// `<<<`: the target is a herestring.
    Here,
}

/// A pipeline being built: one at the top, and one more inside each compound command open (`{`, `(`, `while`, `if`).
#[derive(Default)]
pub(super) struct Frame {
    pub(super) pipe: Option<usize>,
    /// The next command's place in it.
    pub(super) place: usize,
    /// In a `case`: whether the next words are a pattern (up to its `)`).
    pub(super) pattern: Option<bool>,
    /// `end` closes it (zsh `foreach`).
    pub(super) foreach: bool,
    /// Its commands may not run: an `if`, a loop, a `case`, or a `{` group that may not (after `&&`, a function's body).
    pub(super) maybe: bool,
    /// The first command of the list being lexed in it, since its last `;`, newline or `&`: a `&` runs the whole list in
    /// the background (bash; zsh only its last pipeline).
    pub(super) list: usize,
}

#[derive(Default)]
pub(super) struct Parse {
    pub(super) cmds: Vec<Cmd>,
    pub(super) pipes: usize,
    /// The subshells open, and how many there have been.
    pub(super) scope: Vec<usize>,
    pub(super) scopes: usize,
    /// The substitutions open, and whether one went past `MAX_DEPTH`.
    pub(super) nest: usize,
    pub(super) too_deep: bool,
}

impl Parse {
    pub(super) fn open_scope(&mut self) {
        self.scopes += 1;
        self.scope.push(self.scopes);
    }
}

/// Splits shell text into its simple commands, including the commands inside `$(...)`, backticks and `<(...)`.
/// None when substitutions nest deeper than `MAX_DEPTH`: too complex to check.
pub(super) fn parse(text: &str) -> Option<Vec<Cmd>> {
    let c: Vec<char> = text.chars().collect();
    let mut p = Parse::default();
    lex(&mut p, &c, 0, None);
    (!p.too_deep).then_some(p.cmds)
}

/// The state of one `lex`: the top level or one substitution.
pub(super) struct Level {
    /// The command being lexed.
    pub(super) cur: Option<usize>,
    pub(super) word: String,
    pub(super) in_word: bool,
    /// The word has an unquoted `*`, `?`, `[` or `{`.
    pub(super) live: bool,
    /// What the next word is a redirection's target of.
    pub(super) redirect: Option<Redirect>,
    pub(super) frames: Vec<Frame>,
    /// Heredocs started on this line: their delimiter and command.
    pub(super) heredocs: Vec<(String, usize, bool)>,
    /// The word has a quoted or escaped part: it is never a keyword.
    pub(super) quoted: bool,
    /// A group (or `if`, loop) just closed: a zsh `always` may follow it.
    pub(super) closed: bool,
    /// A `case` was opened and its `in` (or zsh's `{`) hasn't come.
    pub(super) case_pending: bool,
    /// The command the last `(` ended: `()` right after it makes it a function's name.
    pub(super) paren_cmd: Option<usize>,
    /// A `&&` or `||`, or a function's `()`, came before the next command: it may not run.
    pub(super) chained: bool,
}

impl Level {
    /// `list`: the next command's index, where its first list starts.
    pub(super) fn new(list: usize) -> Self {
        Level { cur: None, word: String::new(), in_word: false, live: false, redirect: None, frames: vec![Frame { list, ..Default::default() }], heredocs: vec![], quoted: false, closed: false, paren_cmd: None, case_pending: false, chained: false }
    }

    pub(super) fn frame(&mut self) -> &mut Frame {
        self.frames.last_mut().unwrap()
    }

    /// The command being lexed, started if need be.
    pub(super) fn cmd(&mut self, p: &mut Parse) -> usize {
        *self.cur.get_or_insert_with(|| {
            p.cmds.push(Cmd { scope: p.scope.clone(), maybe: self.chained, ..Default::default() });
            p.cmds.len() - 1
        })
    }

    pub(super) fn end_word(&mut self, p: &mut Parse) {
        let quoted = std::mem::take(&mut self.quoted);
        if !std::mem::take(&mut self.in_word) {
            self.word.clear();
            self.live = false;
            return;
        }
        let word = std::mem::take(&mut self.word);
        let live = std::mem::take(&mut self.live);
        let id = self.cmd(p);
        let cmd = &mut p.cmds[id];
        match self.redirect.take() {
            Some(Redirect::File) => cmd.targets.push(word),
            Some(Redirect::Here) => {
                cmd.stdin += &word;
                cmd.stdin.push('\n');
                cmd.expands += &word;
                cmd.expands.push('\n');
            }
            // A quoted `]]` or `[[` isn't one that ends or opens a condition.
            None if quoted && matches!(word.as_str(), "]]" | "[[") => self.command_word(p, id, format!("\\{word}"), live, quoted),
            None => self.command_word(p, id, word, live, quoted),
        }
    }

    /// Adds a word to the command, opening or closing a compound command when it's a keyword in command position.
    /// A quoted or escaped word is never a keyword.
    pub(super) fn command_word(&mut self, p: &mut Parse, id: usize, word: String, live: bool, quoted: bool) {
        let closed = std::mem::take(&mut self.closed);
        let keyword = !quoted;
        if self.frame().pattern == Some(true) && !(keyword && matches!(word.as_str(), "esac" | "}")) {
            return; // a `case` pattern
        }
        let first = keyword && command_position(&p.cmds[id].words, &p.cmds[id].quoted);
        if first {
            match word.as_str() {
                // The command the `{` begins (`{ cd x; }`) is in the group. A group after `&&` or `||`, or a function's
                // body (`function f { cd x; }`), may not run.
                "{" => {
                    let cmd = &mut p.cmds[id];
                    cmd.maybe |= cmd.words.iter().zip(&cmd.quoted).any(|(w, q)| w == "function" && !q);
                    self.frames.push(Frame { maybe: cmd.maybe, list: id, ..Default::default() });
                }
                "while" | "until" | "if" | "for" | "select" | "repeat" => self.frames.push(Frame { maybe: true, list: id, ..Default::default() }),
                "foreach" => self.frames.push(Frame { foreach: true, maybe: true, list: id, ..Default::default() }),
                "case" => self.case_pending = true,
                "}" | "done" | "fi" | "esac" if self.frames.len() > 1 => self.pop(),
                "end" if self.frames.len() > 1 && self.frame().foreach => self.pop(),
                _ => {}
            }
        }
        // `in`, or zsh's `{`, after a `case`'s word.
        let opens_case = keyword && self.case_pending && (word == "in" || (word == "{" && !first));
        // A `}` ends a group (zsh needs no `;` before it) and the command in it: `always { ... }` is a command of its own.
        let closes = keyword && word == "}" && self.frames.len() > 1;
        let word_is_always = word == "always";
        p.cmds[id].words.push(word);
        p.cmds[id].live.push(live);
        // `always` is a keyword only right after a group's `}`: anywhere else it is a command's name.
        p.cmds[id].quoted.push(quoted || (word_is_always && !closed));
        if closes {
            if !first {
                self.pop();
            }
            return self.end(p);
        }
        if opens_case {
            self.case_pending = false;
            self.end(p);
            self.frames.push(Frame { pattern: Some(true), maybe: true, list: p.cmds.len(), ..Default::default() });
        }
    }

    /// Closes the compound command open.
    pub(super) fn pop(&mut self) {
        self.closed = self.frames.pop().is_some();
    }

    /// Ends the command being lexed: it takes its place in each open pipeline.
    pub(super) fn end(&mut self, p: &mut Parse) {
        self.end_word(p);
        if let Some(id) = self.cur.take() {
            p.cmds[id].maybe |= self.frames.iter().any(|f| f.maybe);
            for f in &mut self.frames {
                let pipe = *f.pipe.get_or_insert_with(|| {
                    p.pipes += 1;
                    p.pipes
                });
                p.cmds[id].pipes.push((pipe, f.place));
            }
        }
    }

    /// `;`, `&&`, `||`, `&` or a newline: the next command starts a new pipeline.
    pub(super) fn separate(&mut self, p: &mut Parse) {
        self.end_word(p);
        // A `&&` or `||` at the end of a line (or before a comment) still holds for the command on the next one.
        if self.cur.is_some() {
            self.chained = false;
        }
        self.end(p);
        // `always` after a `;` is a command's name, not the keyword.
        self.closed = false;
        self.case_pending = false;
        let f = self.frame();
        (f.pipe, f.place) = (None, 0);
    }

    /// `|`: the next command reads this one's output.
    pub(super) fn pipe(&mut self, p: &mut Parse) {
        self.end_word(p);
        self.closed = false;
        self.end(p);
        self.frame().place += 1;
    }
}

/// Lexes from `i` to the end, or past the `stop` (`)`, or NUL for the text of a backtick command, which `backtick_body` has cut out) that closes a substitution, adding the
/// commands it finds to `p`. Returns the index it stopped at.
pub(super) fn lex(p: &mut Parse, c: &[char], mut i: usize, stop: Option<char>) -> usize {
    let mut l = Level::new(p.cmds.len());
    let scope = p.scope.len();
    if stop.is_some() {
        // Deeper would only run the stack out: nothing past here is read.
        if p.nest >= MAX_DEPTH {
            p.too_deep = true;
            return c.len();
        }
        p.nest += 1;
        p.open_scope();
    }
    let mut depth = 0; // subshell parens open inside a `$(`
    let mut array = 0; // parens open in an array assignment, `pids=($(pgrep x))`: its elements stay in the word
    let mut arith = 0; // parens open in `(( … ))` and `for (( … ))`: a `<<` there is a shift
    let mut brackets = 0; // brackets open in `$[ … ]`: so is one there
    while let Some(&ch) = c.get(i) {
        let next = c.get(i + 1).copied();
        i += 1;
        let opens_array = ch == '(' && l.in_word && l.word.ends_with('=') && assignment(&l.word).is_some();
        // `(` inside a word (`bin/(pnpm|zzz)`, `pnpm(.)`) is a zsh glob, kept in the word up to its `)`; `f()` is a function.
        if ch == '(' && l.in_word && array == 0 && !opens_array && next != Some(')') && l.frame().pattern != Some(true) && !l.word.ends_with(['$', '=', '<', '>']) {
            let mut open = 1;
            l.word.push(ch);
            while let Some(&n) = c.get(i) {
                i += 1;
                l.word.push(n);
                open += (n == '(') as i32 - (n == ')') as i32;
                if open == 0 {
                    break;
                }
            }
            l.live = true;
            continue;
        }
        // A `#` that starts an element comments out the rest of the line.
        if array > 0 && ch == '#' && i >= 2 && matches!(c[i - 2], ' ' | '\t' | '\n' | '(') {
            while c.get(i).is_some_and(|&n| n != '\n') {
                i += 1;
            }
            continue;
        }
        if opens_array || (array > 0 && matches!(ch, '(' | ')' | ' ' | '\t' | '\n')) {
            match ch {
                '(' => array += 1,
                ')' => array -= 1,
                _ => {}
            }
            l.word.push(ch);
            continue;
        }
        // In a `case` pattern (`pkill|killall)`), `|` and `(` are part of it and `)` ends it.
        if l.frame().pattern == Some(true) && matches!(ch, '|' | '(' | ')') {
            l.end_word(p);
            if ch == ')' {
                l.frame().pattern = Some(false);
            }
            continue;
        }
        match ch {
            '\\' => {
                if let Some(n) = next {
                    if n != '\n' {
                        l.word.push(n);
                        l.in_word = true;
                        l.quoted = true;
                    }
                    i += 1;
                }
            }
            '$' if next == Some('\'') => {
                l.in_word = true;
                l.quoted = true;
                i = ansi_c_quoted(c, i + 1, &mut l.word);
            }
            '\'' => {
                l.in_word = true;
                l.quoted = true;
                while let Some(&q) = c.get(i) {
                    i += 1;
                    if q == '\'' {
                        break;
                    }
                    l.word.push(q);
                }
            }
            '"' => {
                l.in_word = true;
                l.quoted = true;
                while let Some(&q) = c.get(i) {
                    i += 1;
                    match q {
                        '"' => break,
                        // Bash keeps a backslash in double quotes but before these (`"C:\Windows\..."` is that
                        // path), and drops it with a new line after it.
                        '\\' if matches!(c.get(i), Some('$' | '`' | '"' | '\\')) => {
                            l.word.extend(c.get(i));
                            i += 1;
                        }
                        '\\' if c.get(i) == Some(&'\n') => i += 1,
                        '$' if c.get(i) == Some(&'(') => {
                            l.word.push('$');
                            l.cmd(p);
                            i = lex(p, c, i + 1, Some(')'));
                        }
                        '`' => {
                            l.word.push('$');
                            l.cmd(p);
                            let (body, next) = backtick_body(c, i, true);
                            lex(p, &body, 0, Some('\0'));
                            i = next;
                        }
                        _ => l.word.push(q),
                    }
                }
            }
            '`' => {
                l.in_word = true;
                l.word.push('$');
                l.cmd(p);
                let (body, next) = backtick_body(c, i, false);
                lex(p, &body, 0, Some('\0'));
                i = next;
            }
            '$' | '<' | '>' if next == Some('(') => {
                l.in_word = true;
                if ch == '$' {
                    l.word.push('$');
                }
                l.cmd(p);
                i = lex(p, c, i + 1, Some(')'));
            }
            '$' if next == Some('[') => {
                brackets += 1;
                l.in_word = true;
                l.word.push('$');
                l.word.push('[');
                i += 1;
            }
            '[' if brackets > 0 => {
                brackets += 1;
                l.in_word = true;
                l.word.push(ch);
            }
            ']' if brackets > 0 => {
                brackets -= 1;
                l.word.push(ch);
            }
            '$' if next == Some('{') => {
                l.in_word = true;
                l.word.push('$');
                while let Some(&n) = c.get(i) {
                    i += 1;
                    l.word.push(n);
                    if n == '}' {
                        break;
                    }
                    // `${$(cmd)}` runs cmd.
                    if n == '$' && c.get(i) == Some(&'(') {
                        l.cmd(p);
                        i = lex(p, c, i + 1, Some(')'));
                    }
                    // `${x:-`cmd`}` too.
                    if n == '`' {
                        l.cmd(p);
                        let (body, next) = backtick_body(c, i, false);
                        lex(p, &body, 0, Some('\0'));
                        i = next;
                    }
                }
            }
            '#' if !l.in_word => {
                while c.get(i).is_some_and(|&n| n != '\n') {
                    i += 1;
                }
            }
            ' ' | '\t' => l.end_word(p),
            '(' => {
                if arith > 0 || (next == Some('(') && !l.in_word && closes_arithmetic(c, i)) {
                    arith += 1;
                }
                if stop == Some(')') {
                    depth += 1;
                }
                let named = if l.in_word { Some(l.cmd(p)) } else { l.cur };
                l.end(p);
                l.paren_cmd = named;
                l.frames.push(Frame { list: p.cmds.len(), ..Default::default() });
                p.open_scope();
            }
            ')' if stop == Some(')') && depth == 0 => break,
            ')' => {
                arith = (arith - 1).max(0);
                if stop == Some(')') {
                    depth -= 1;
                }
                l.end(p);
                // `()` after a name, or alone (zsh): a function whose body follows.
                if c[..i - 1].iter().rev().find(|ch| !matches!(ch, ' ' | '\t')) == Some(&'(')
                    && let Some(id) = l.paren_cmd.take()
                {
                    p.cmds[id].defines = true;
                    // Its body runs only when the function is called.
                    l.chained = true;
                }
                if l.frames.len() > 1 {
                    l.frames.pop();
                }
                if p.scope.len() > scope + stop.is_some() as usize {
                    p.scope.pop();
                }
            }
            ';' => {
                l.separate(p);
                l.frame().list = p.cmds.len();
                // `;;`, `;&`, `;;&` end a `case` branch: a pattern comes next.
                if matches!(next, Some(';' | '&')) {
                    i += 1;
                    if c.get(i) == Some(&'&') {
                        i += 1;
                    }
                    if l.frame().pattern.is_some() {
                        l.frame().pattern = Some(true);
                    }
                }
            }
            '&' if next == Some('>') => {
                l.end_word(p);
                i = redirect(&mut l, c, i + 1, '>');
            }
            '&' => {
                // `&&` goes on with the list, `&` ends it and runs the command before it in the background.
                if next == Some('&') {
                    i += 1;
                } else {
                    // `{ cd x; }&`: the `}` closes the group first.
                    l.end_word(p);
                    // bash runs the whole list in the background (`cd x && make &`, `{ cd x; } &`), not only its last command.
                    let from = l.frame().list;
                    for c in &mut p.cmds[from..] {
                        c.maybe = true;
                    }
                }
                l.separate(p);
                l.chained = next == Some('&');
                if !l.chained {
                    l.frame().list = p.cmds.len();
                }
            }
            '|' if next == Some('|') => {
                i += 1;
                l.separate(p);
                l.chained = true;
            }
            '|' => {
                if next == Some('&') {
                    i += 1;
                }
                l.pipe(p);
            }
            '\n' => {
                // `function f` + newline: the `{` on the next line is its body, which runs only when it is called.
                l.end_word(p);
                let body_next = l.cur.is_some_and(|id| {
                    let c = &p.cmds[id];
                    c.words.iter().zip(&c.quoted).any(|(w, q)| w == "function" && !q) && command_position(&c.words, &c.quoted)
                });
                // `case x` + newline + `in` goes on.
                let case_pending = l.case_pending;
                l.separate(p);
                l.case_pending = case_pending;
                // A `&&` or `||` at the end of the line goes on with the list on the next one.
                if !l.chained {
                    l.frame().list = p.cmds.len();
                }
                l.chained |= body_next;
                i = read_heredocs(p, c, i, &mut l.heredocs);
            }
            '<' | '>' => {
                if l.word.chars().all(|d| d.is_ascii_digit()) {
                    l.in_word = false; // `2>`: a file descriptor, not a word
                }
                l.end_word(p);
                let is_let = l.cur.is_some_and(|id| p.cmds[id].words.first().is_some_and(|w| w == "let"));
                if ch == '<' && next == Some('<') && (arith > 0 || brackets > 0 || is_let) {
                    // A shift, not a here-document.
                    i += 1;
                    l.word.push_str("<<");
                    l.in_word = true;
                } else if ch == '<' && next == Some('<') && c.get(i + 1) != Some(&'<') {
                    i += 1;
                    if c.get(i) == Some(&'-') {
                        i += 1;
                    }
                    while c.get(i).is_some_and(|&n| n == ' ' || n == '\t') {
                        i += 1;
                    }
                    let mut delimiter = String::new();
                    // Any quote or backslash in the delimiter makes the body plain text, as in zsh and bash.
                    let mut quoted = false;
                    while let Some(&n) = c.get(i).filter(|&&n| !n.is_whitespace() && !";&|()<>".contains(n)) {
                        // A backslash before a newline is a line continuation, not quoting.
                        if n == '\\' && c.get(i + 1) == Some(&'\n') {
                            i += 2;
                            continue;
                        }
                        if "'\"\\".contains(n) {
                            quoted = true;
                        } else {
                            delimiter.push(n);
                        }
                        i += 1;
                    }
                    let id = l.cmd(p);
                    l.heredocs.push((delimiter, id, quoted));
                } else {
                    i = redirect(&mut l, c, i, ch);
                }
            }
            _ => {
                l.word.push(ch);
                l.in_word = true;
                l.live |= matches!(ch, '*' | '?' | '[' | '{');
            }
        }
    }
    l.end(p);
    p.scope.truncate(scope);
    if stop.is_some() {
        p.nest -= 1;
    }
    i
}

/// Whether the `(` at `i` (the second of `((`) closes with `))`: arithmetic. `((cmd); …)` is a subshell in a subshell.
pub(super) fn closes_arithmetic(c: &[char], i: usize) -> bool {
    let mut depth = 0;
    for (j, &ch) in c.iter().enumerate().skip(i) {
        match ch {
            '(' => depth += 1,
            ')' => {
                depth -= 1;
                if depth == 0 {
                    return c.get(j + 1) == Some(&')');
                }
            }
            _ => {}
        }
    }
    false
}

/// The command a backtick at `i - 1` opens: the text to the next backtick that isn't escaped, with its `\``, `\\` and
/// `\$` (and `\"`, in double quotes) unescaped as the shell does, and where the text after it starts.
pub(super) fn backtick_body(c: &[char], mut i: usize, in_quotes: bool) -> (Vec<char>, usize) {
    let mut body = vec![];
    while let Some(&ch) = c.get(i) {
        i += 1;
        match ch {
            '`' => break,
            '\\' if matches!(c.get(i), Some('`' | '\\' | '$')) || (in_quotes && c.get(i) == Some(&'"')) => {
                body.push(c[i]);
                i += 1;
            }
            _ => body.push(ch),
        }
    }
    (body, i)
}

/// Reads a `$'...'` string from `i` (past its opening quote) into `word`, with its escapes (`\n`, `\x70`, `\160`)
/// decoded. Returns the index past its closing quote.
pub(super) fn ansi_c_quoted(c: &[char], mut i: usize, word: &mut String) -> usize {
    while let Some(&q) = c.get(i) {
        i += 1;
        match q {
            '\'' => break,
            '\\' => {
                let Some(&e) = c.get(i) else { break };
                i += 1;
                let digits = |i: &mut usize, radix: u32, max: usize| {
                    let start = *i;
                    while *i - start < max && c.get(*i).is_some_and(|d| d.is_digit(radix)) {
                        *i += 1;
                    }
                    let s: String = c[start..*i].iter().collect();
                    u32::from_str_radix(&s, radix).ok().and_then(char::from_u32)
                };
                match e {
                    'n' => word.push('\n'),
                    't' => word.push('\t'),
                    'x' => word.extend(digits(&mut i, 16, 2)),
                    'u' => word.extend(digits(&mut i, 16, 4)),
                    'U' => word.extend(digits(&mut i, 16, 8)),
                    '0'..='7' => {
                        i -= 1;
                        word.extend(digits(&mut i, 8, 3));
                    }
                    _ => word.push(e),
                }
            }
            _ => word.push(q),
        }
    }
    i
}

/// Reads the rest of a redirection operator that started with `ch` (`>>`, `2>&`, `<<<`), from `i`, and marks the
/// next word as its target. Returns the index past the operator.
pub(super) fn redirect(l: &mut Level, c: &[char], mut i: usize, ch: char) -> usize {
    let mut op = String::new();
    while let Some(&n) = c.get(i).filter(|&&n| "<>&|".contains(n)) {
        op.push(n);
        i += 1;
    }
    l.redirect = Some(if ch == '<' && op == "<<" { Redirect::Here } else { Redirect::File });
    i
}

/// Reads the bodies of the heredocs started on the line that ended just before `i` into their commands' stdin.
pub(super) fn read_heredocs(p: &mut Parse, c: &[char], mut i: usize, heredocs: &mut Vec<(String, usize, bool)>) -> usize {
    for (delimiter, id, quoted) in heredocs.drain(..) {
        while i < c.len() {
            let end = c[i..].iter().position(|&n| n == '\n').map_or(c.len(), |p| i + p);
            let line: String = c[i..end].iter().collect();
            i = end + 1;
            if line.trim() == delimiter {
                break;
            }
            p.cmds[id].stdin += &line;
            p.cmds[id].stdin.push('\n');
            if !quoted {
                p.cmds[id].expands += &line;
                p.cmds[id].expands.push('\n');
            }
        }
    }
    i.min(c.len())
}
