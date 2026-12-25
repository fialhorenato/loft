//! A project's DESIGN.md (docs/adr/0007-design-md-is-the-norm-for-the-look.md), in Google's format: `attach_design`
//! takes it at the end of a UI grill, Loft checks it and commits it at the root of the spec branch, so it ships in
//! the spec PR. The check is Loft's own, not Google's lint: the YAML of the tokens is read only as far as its keys
//! and references, and what the format doesn't know (a section, a token, a property) is fine.

use std::collections::{HashMap, HashSet};

use crate::state::AppState;

/// Where the file goes, at the root of the repo.
pub const PATH: &str = "DESIGN.md";
pub const MAX_BYTES: usize = 100_000;

/// The format's sections, in its order, each with the names it also goes by (lowercase).
const SECTIONS: &[&[&str]] = &[
    &["overview", "brand & style"],
    &["colors"],
    &["typography"],
    &["layout", "layout & spacing"],
    &["elevation & depth", "elevation"],
    &["shapes"],
    &["motion & micro-interaction", "motion & micro-interactions", "motion"],
    &["voice & content strategy"],
    &["components"],
    &["do's and don'ts"],
];
const ORDER: &str = "Overview, Colors, Typography, Layout, Elevation & Depth, Shapes, Motion & Micro-interaction, Voice & Content Strategy, Components, Do's and Don'ts";

/// The DESIGN.md `attach_design` was given: its text, or the local path of the file (a relative one is taken from
/// the agent's workspace). A single line is a path, since the file opens with a `---` line of its own.
pub fn given(state: &AppState, agent_id: &str, v: &str) -> Result<String, String> {
    if v.trim().contains('\n') {
        return Ok(v.to_string());
    }
    use crate::uploads::ReadError;
    let bytes = crate::uploads::read_file(state, agent_id, v, MAX_BYTES as u64).map_err(|e| match e {
        ReadError::Missing => format!("there's no file at {} (give the file's content, or its path)", v.trim()),
        ReadError::TooBig(len) => format!("it's {len} bytes, over the {MAX_BYTES} Loft takes"),
        ReadError::Outside => format!("{} isn't in your workspace: Loft reads files only there (or give the file's content)", v.trim()),
        ReadError::Io(e) => format!("can't read {}: {e}", v.trim()),
    })?;
    String::from_utf8(bytes).map_err(|_| format!("{} isn't UTF-8 text", v.trim()))
}

/// Checks a DESIGN.md against the format: the YAML front matter that opens and closes, each top-level key once (the
/// front matter and the ```yaml blocks are one token tree), each `##` section once and the known ones in the format's
/// order, every `{group.name}` reference to a token that exists (to a single value, outside `components`), and the
/// size. The error says what and where.
pub fn check(text: &str) -> Result<(), String> {
    if text.len() > MAX_BYTES {
        return Err(format!("it's {} bytes, over the {MAX_BYTES} Loft takes", text.len()));
    }
    let lines: Vec<&str> = text.strip_prefix('\u{feff}').unwrap_or(text).lines().map(|l| l.trim_end_matches('\r')).collect();
    if lines.first().map(|l| l.trim_end()) != Some("---") {
        return Err("line 1: the file must open with its YAML front matter, a line of exactly `---`".into());
    }
    let close = lines.iter().skip(1).position(|l| l.trim_end() == "---").map(|i| i + 1).ok_or("the YAML front matter opened at line 1 never closes: end it with a line of exactly `---`")?;
    let mut tree = Tree::default();
    tree.read(lines[1..close].iter().enumerate().map(|(i, l)| (i + 2, *l)))?;

    // The body: its `##` sections and its ```yaml blocks, outside other code blocks.
    let mut fences = Fences::default();
    let mut yaml = false;
    let mut block: Vec<(usize, &str)> = vec![];
    let mut seen: HashMap<String, usize> = HashMap::new();
    let mut known: Vec<Option<usize>> = vec![None; SECTIONS.len()];
    let mut last: Option<(usize, usize, &str)> = None;
    for (i, line) in lines.iter().enumerate().skip(close + 1) {
        let n = i + 1;
        let t = match fences.line(line) {
            Fenced::Opens(info) => {
                yaml = matches!(info.split_whitespace().next().map(|w| w.to_ascii_lowercase()).as_deref(), Some("yaml" | "yml"));
                continue;
            }
            Fenced::Closes => {
                if yaml {
                    tree.read(block.drain(..))?;
                }
                continue;
            }
            Fenced::Code => {
                if yaml {
                    block.push((n, line));
                }
                continue;
            }
            Fenced::Text(t) => t,
        };
        let Some(name) = t.and_then(|t| t.strip_prefix("## ")) else { continue };
        let name = name.trim().trim_end_matches('#').trim();
        let key = name.to_lowercase().replace(['’', '‘'], "'");
        if let Some(first) = seen.insert(key.clone(), n) {
            return Err(format!("line {n}: the section `## {name}` is there twice (first at line {first})"));
        }
        let Some(at) = SECTIONS.iter().position(|names| names.contains(&key.as_str())) else { continue };
        if let Some(first) = known[at] {
            return Err(format!("line {n}: `## {name}` is the same section as the one at line {first}"));
        }
        known[at] = Some(n);
        if let Some((_, line_before, name_before)) = last.filter(|(b, _, _)| *b > at) {
            return Err(format!("line {n}: `## {name}` comes after `## {name_before}` (line {line_before}); the format's sections go in this order: {ORDER}"));
        }
        last = Some((at, n, name));
    }
    if fences.open.is_some() && yaml {
        tree.read(block.drain(..))?;
    }

    for (r, n, components) in &tree.refs {
        if !tree.keys.contains_key(r) {
            return Err(format!("line {n}: `{{{r}}}` refers to a token that doesn't exist"));
        }
        if !components && tree.groups.contains(r) {
            return Err(format!("line {n}: `{{{r}}}` refers to a group of tokens: outside `components`, a reference points to a single value"));
        }
    }
    Ok(())
}

/// What Loft reads of the YAML of the tokens: every key's dotted path with its line, the keys that hold other keys,
/// and every `{group.name}` reference with its line and whether it's under `components`.
#[derive(Default)]
struct Tree {
    keys: HashMap<String, usize>,
    /// The bytes of the paths in `keys`: a child repeats its parents' names, so a long key with many children would
    /// keep far more than the file's size. Past `MAX_PATH_BYTES` the file is refused.
    path_bytes: usize,
    groups: HashSet<String>,
    refs: Vec<(String, usize, bool)>,
}

/// A key on the way to the line being read.
struct Open {
    indent: usize,
    path: String,
    /// Whether it opens a mapping (nothing after its colon), and the indentation of its keys once one is read.
    map: bool,
    child: Option<usize>,
}

impl Tree {
    /// Reads one YAML block (the front matter or a ```yaml block), as `(line number, line)`: block mappings and the
    /// flow collections in their values (`{a: 1}`, `[a, b]`), with sequences, block scalars and continued values read
    /// past.
    fn read<'a>(&mut self, lines: impl IntoIterator<Item = (usize, &'a str)>) -> Result<(), String> {
        let mut stack: Vec<Open> = vec![];
        // Lines indented past this belong to the value above them: a sequence item, a block scalar, a continued value.
        let mut past: Option<usize> = None;
        // A flow collection that goes on over the lines below its key: its text so far, the key's path and line, and
        // its brackets so far (counted as each line comes, so a long one is read in linear time).
        let mut open_flow: Option<(String, String, usize, Brackets)> = None;
        for (n, line) in lines {
            if let Some((text, _, _, brackets)) = open_flow.as_mut() {
                let more = strip_comment(line.trim());
                text.push(' ');
                text.push_str(more);
                brackets.feed(" ");
                brackets.feed(more);
                if brackets.closed()
                    && let Some((text, path, at, _)) = open_flow.take()
                {
                    self.flow_value(&text, &path, at)?;
                }
                continue;
            }
            let body = line.trim_start_matches([' ', '\t']);
            if body.is_empty() || body.starts_with('#') {
                continue;
            }
            let lead = &line[..line.len() - body.len()];
            if lead.contains('\t') {
                return Err(format!("line {n}: YAML is indented with spaces, not tabs"));
            }
            let indent = lead.len();
            let components = stack.first().is_some_and(|o| o.path == "components");
            if past.is_some_and(|p| indent > p) {
                self.refs_in(body, n, components);
                continue;
            }
            past = None;
            if body == "-" || body.starts_with("- ") {
                self.refs_in(body, n, components);
                past = Some(indent);
                continue;
            }
            let Some((key, value)) = key_value(body) else {
                // A plain value continued on the lines below its key.
                if let Some(o) = stack.last().filter(|o| !o.map && indent > o.indent) {
                    past = Some(o.indent);
                    self.refs_in(body, n, components);
                    continue;
                }
                return Err(format!("line {n}: `{}` isn't `key: value`", body.trim_end()));
            };
            while stack.last().is_some_and(|o| o.indent >= indent) {
                stack.pop();
            }
            let parent = match stack.last_mut() {
                None if indent > 0 => return Err(format!("line {n}: `{key}` is indented under nothing")),
                None => None,
                Some(o) if !o.map => return Err(format!("line {n}: `{key}` is indented under `{}`, which already has a value", o.path)),
                Some(o) => {
                    if o.child.is_some_and(|c| c != indent) {
                        return Err(format!("line {n}: `{key}` is indented differently from the other keys of `{}`", o.path));
                    }
                    o.child = Some(indent);
                    Some(o.path.clone())
                }
            };
            let path = parent.map(|p| format!("{p}.{key}")).unwrap_or_else(|| key.clone());
            self.key(&path, n)?;
            let value = value.trim();
            if value.starts_with('|') || value.starts_with('>') {
                past = Some(indent);
            } else if value.starts_with(['{', '[']) {
                let mut brackets = Brackets::new();
                brackets.feed(value);
                if brackets.closed() {
                    self.flow_value(value, &path, n)?;
                } else {
                    open_flow = Some((value.to_string(), path.clone(), n, brackets));
                }
            } else {
                self.refs_in(value, n, path.split('.').next() == Some("components"));
            }
            stack.push(Open { indent, path, map: value.is_empty(), child: None });
        }
        if let Some((text, path, at, _)) = open_flow {
            return Err(format!("line {at}: the `{}` that opens the value of `{path}` never closes", &text[..1]));
        }
        Ok(())
    }

    /// Notes a key by its dotted path, and its parent as a group; refuses it when it's there already.
    fn key(&mut self, path: &str, n: usize) -> Result<(), String> {
        self.path_bytes += path.len();
        if self.path_bytes > MAX_PATH_BYTES {
            return Err(format!("line {n}: the token names add up to over {MAX_PATH_BYTES} bytes, counting each one with its parents' names: shorten the long keys"));
        }
        if let Some(first) = self.keys.insert(path.to_string(), n) {
            return Err(match path.rsplit_once('.') {
                None => format!("line {n}: the top-level key `{path}` is defined again (first at line {first}): each one goes once in the whole file, front matter and ```yaml blocks together"),
                Some(_) => format!("line {n}: `{path}` is defined again (first at line {first})"),
            });
        }
        if let Some((parent, _)) = path.rsplit_once('.') {
            self.groups.insert(parent.to_string());
        }
        Ok(())
    }

    /// Reads the flow collection that is the whole value of the key at `path` (line `n`).
    fn flow_value(&mut self, text: &str, path: &str, n: usize) -> Result<(), String> {
        let rest = self.flow(text, Some(path), n, path.split('.').next() == Some("components"), 1)?;
        match strip_comment(rest).trim() {
            "" => Ok(()),
            extra => Err(format!("line {n}: `{extra}` follows the end of the value of `{path}`")),
        }
    }

    /// Reads the flow collection (`{a: 1, b: {c: 2}}` or `[x, y]`) that opens `s`: the keys of its mappings under
    /// `path` (none inside a sequence, which a reference can't reach into) and the references in its values. Returns
    /// what follows its closing bracket. `depth` is how many collections it is in, itself included: past
    /// `MAX_NESTING` it's refused.
    fn flow<'a>(&mut self, s: &'a str, path: Option<&str>, n: usize, components: bool, depth: usize) -> Result<&'a str, String> {
        if depth > MAX_NESTING {
            return Err(format!("line {n}: the value nests more than {MAX_NESTING} brackets deep"));
        }
        let close = if s.starts_with('{') { '}' } else { ']' };
        let invalid = |rest: &str| format!("line {n}: `{}` isn't valid YAML at `{}`", s.trim(), rest.trim());
        let mut rest = &s[1..];
        loop {
            rest = rest.trim_start();
            if let Some(r) = rest.strip_prefix(close) {
                return Ok(r);
            }
            if let Some(r) = rest.strip_prefix(',') {
                rest = r;
                continue;
            }
            let key = if rest.starts_with(['{', '[']) {
                rest = self.flow(rest, None, n, components, depth + 1)?;
                None
            } else {
                let (k, r) = flow_scalar(rest).ok_or_else(|| invalid(rest))?;
                if r.len() == rest.len() {
                    return Err(invalid(rest));
                }
                rest = r;
                Some(k)
            };
            let child = match (key, path) {
                (Some(k), Some(p)) if close == '}' => Some(format!("{p}.{k}")),
                _ => None,
            };
            let Some(r) = rest.trim_start().strip_prefix(':') else {
                // `{a.b}` alone is read as a reference, as Loft reads it in a plain value.
                if let Some(k) = key {
                    self.refs_in(&format!("{{{k}}}"), n, components);
                }
                continue;
            };
            if let Some(c) = &child {
                self.key(c, n)?;
            }
            rest = r.trim_start();
            if rest.starts_with(['{', '[']) {
                rest = self.flow(rest, child.as_deref(), n, components, depth + 1)?;
            } else {
                let (v, r) = flow_scalar(rest).ok_or_else(|| invalid(rest))?;
                self.refs_in(v, n, components);
                rest = r;
            }
        }
    }

    /// Notes the `{a.b}` references in a value: a dotted path of names between braces.
    fn refs_in(&mut self, value: &str, n: usize, components: bool) {
        let mut rest = value;
        while let Some(start) = rest.find('{') {
            let after = &rest[start + 1..];
            let Some(end) = after.find('}') else { break };
            let inner = after[..end].trim();
            let named = |p: &str| !p.is_empty() && p.chars().all(|c| c.is_alphanumeric() || "-_".contains(c));
            if inner.contains('.') && inner.split('.').all(named) {
                self.refs.push((inner.to_string(), n, components));
            }
            rest = &after[end + 1..];
        }
    }
}

/// A `key: value` (or `key:`) line's key, unquoted, and its value without a trailing comment.
fn key_value(line: &str) -> Option<(String, &str)> {
    let (key, rest) = match line.chars().next()? {
        q @ ('"' | '\'') => {
            let end = line[1..].find(q)? + 1;
            (line[1..end].to_string(), line[end + 1..].trim_start().strip_prefix(':')?)
        }
        _ => {
            let at = line.match_indices(':').map(|(i, _)| i).find(|&i| line[i + 1..].is_empty() || line[i + 1..].starts_with([' ', '\t']))?;
            (line[..at].trim().to_string(), &line[at + 1..])
        }
    };
    (!key.is_empty() && (rest.is_empty() || rest.starts_with([' ', '\t']))).then_some(())?;
    Some((key, strip_comment(rest)))
}

/// A scalar inside a flow collection, unquoted, and what follows it: a quoted one ends at its closing quote, a plain
/// one before `,`, a bracket, or a `:` followed by a space. None when a quote never closes.
fn flow_scalar(s: &str) -> Option<(&str, &str)> {
    match s.chars().next() {
        Some(q @ ('"' | '\'')) => {
            let mut escaped = false;
            let end = s[1..].char_indices().find(|&(_, c)| {
                let ends = c == q && !escaped;
                escaped = q == '"' && c == '\\' && !escaped;
                ends
            })?.0 + 1;
            Some((&s[1..end], &s[end + 1..]))
        }
        _ => {
            let b = s.as_bytes();
            let end = (0..b.len()).find(|&i| b",[]{}".contains(&b[i]) || (b[i] == b':' && b.get(i + 1).is_none_or(|c| b" \t,[]{}".contains(c)))).unwrap_or(b.len());
            Some((s[..end].trim(), &s[end..]))
        }
    }
}

/// How deep flow collections may nest in one another (`[[[…]]]`): a DESIGN.md that goes deeper is refused, before
/// reading it would run the stack out.
const MAX_NESTING: usize = 64;
/// How many bytes of token paths (`colors.light.surface`) a check keeps: a real DESIGN.md keeps a few dozen KB.
const MAX_PATH_BYTES: usize = 2_000_000;

/// The `{` and `[` a flow collection's text opens and closes, outside quotes, counted as its text comes in.
struct Brackets {
    depth: i64,
    quote: Option<char>,
    prev: char,
    escaped: bool,
}

impl Brackets {
    fn new() -> Self {
        Brackets { depth: 0, quote: None, prev: ' ', escaped: false }
    }

    fn feed(&mut self, text: &str) {
        for c in text.chars() {
            match (self.quote, c) {
                (Some('"'), '\\') if !self.escaped => self.escaped = true,
                (Some(q), c) if c == q && !self.escaped => self.quote = None,
                (None, '"' | '\'') if self.prev.is_whitespace() || "{[,:".contains(self.prev) => self.quote = Some(c),
                (None, '{' | '[') => self.depth += 1,
                (None, '}' | ']') => self.depth -= 1,
                _ => self.escaped = false,
            }
            self.prev = c;
        }
    }

    /// Whether the text so far closes every bracket it opens.
    fn closed(&self) -> bool {
        self.depth <= 0
    }
}

/// Markdown's fenced code blocks, read line by line: the fence open, if any (its character and length).
#[derive(Default)]
pub(crate) struct Fences {
    pub(crate) open: Option<(char, usize)>,
}

/// A Markdown line, as [`Fences`] reads it.
pub(crate) enum Fenced<'a> {
    /// It opens a fence, with this info string (`yaml`).
    Opens(&'a str),
    Closes,
    /// A line inside a fence.
    Code,
    /// A line outside any fence, without its indentation when that is three spaces at most (None past that).
    Text(Option<&'a str>),
}

impl Fences {
    pub(crate) fn line<'a>(&mut self, line: &'a str) -> Fenced<'a> {
        let indent = line.len() - line.trim_start_matches(' ').len();
        let t = (indent <= 3).then(|| &line[indent..]);
        // A run of three or more ` or ~, and what follows it; a backtick fence's info string has no backtick.
        let marker = t.and_then(|t| {
            let c = t.chars().next().filter(|c| "`~".contains(*c))?;
            let n = t.chars().take_while(|&x| x == c).count();
            (n >= 3 && !(c == '`' && t[n..].contains('`'))).then(|| (c, n, t[n..].trim()))
        });
        match (self.open, marker) {
            (None, Some((c, n, info))) => {
                self.open = Some((c, n));
                Fenced::Opens(info)
            }
            (Some((c, n)), Some((c2, n2, rest))) if c2 == c && n2 >= n && rest.is_empty() => {
                self.open = None;
                Fenced::Closes
            }
            (Some(_), _) => Fenced::Code,
            (None, None) => Fenced::Text(t),
        }
    }
}

/// A value without its ` # comment`, outside quotes.
fn strip_comment(value: &str) -> &str {
    let mut quote: Option<char> = None;
    let mut prev = ' ';
    for (i, c) in value.char_indices() {
        match (quote, c) {
            (None, '"' | '\'') => quote = Some(c),
            (Some(q), c) if c == q => quote = None,
            (None, '#') if prev.is_whitespace() => return &value[..i],
            _ => {}
        }
        prev = c;
    }
    value
}

/// Whether `branch` of `repo` has a DESIGN.md at its root. No when GitHub can't say.
pub async fn on_branch(state: &AppState, repo: &str, branch: &str) -> bool {
    crate::github::get(state, &format!("/repos/{repo}/contents/{PATH}?ref={}", crate::workflows::encode(branch))).await.is_ok_and(|f| f.is_object())
}

/// Commits `text` as DESIGN.md at the root of `branch` on `repo`, unless it's there with this text already; `what` is
/// what the UI grill's design is for ("spec #40", "ticket #41"). The new commit's SHA; None when nothing changed.
pub async fn commit(state: &AppState, repo: &str, branch: &str, what: &str, text: &str) -> Result<Option<String>, String> {
    use base64::Engine;
    let existing = match crate::github::get(state, &format!("/repos/{repo}/contents/{PATH}?ref={}", crate::workflows::encode(branch))).await {
        Ok(f) => Some((f["sha"].as_str().unwrap_or("").to_string(), crate::workflows::decode(&f))),
        Err(e) if crate::github::is_gone(&e) => None,
        Err(e) => return Err(e.to_string()),
    };
    if existing.as_ref().is_some_and(|(_, old)| old.as_deref() == Some(text)) {
        return Ok(None);
    }
    let verb = if existing.is_some() { "Update" } else { "Add" };
    let mut put = serde_json::json!({
        "message": format!("{verb} DESIGN.md from the UI grill of {what}"),
        "content": base64::engine::general_purpose::STANDARD.encode(text),
        "branch": branch,
    });
    if let Some((sha, _)) = &existing {
        put["sha"] = serde_json::json!(sha);
    }
    let made = crate::github::request(state, reqwest::Method::PUT, &format!("/repos/{repo}/contents/{PATH}"), Some(put)).await.map_err(|e| e.to_string())?;
    Ok(Some(made["commit"]["sha"].as_str().unwrap_or("").to_string()))
}

#[cfg(test)]
mod tests {
    use super::*;

    const GOOD: &str = "---\nversion: alpha\nname: Daylight # the name\ncolors:\n  primary: \"#1A1C1E\"\n  light:\n    surface: \"#FAFDF7\"\nrounded:\n  md: 8px\nomitted:\n  - spacing\n  - section: motion\n    reason: \"none yet\"\ndescription: >\n  Calm and: dense.\ntagline: Calm\n  and dense.\n---\n\n# Daylight\n\n## Overview\n\nCalm.\n\n## Colors\n\n```yaml\ntypography:\n  body-md:\n    fontFamily: Public Sans\n```\n\n```markdown\n## Colors\n```\n\n## Iconography\n\nLine icons.\n\n## Components\n\n```yaml\ncomponents:\n  button-primary:\n    backgroundColor: \"{colors.primary}\"\n    textColor: \"{colors.light.surface}\"\n    typography: \"{typography.body-md}\"\n    rounded: \"{rounded.md}\"\n    borderColor: \"{colors.primary}\"\n```\n";

    #[test]
    fn a_file_in_the_format_passes_with_sections_and_tokens_it_doesnt_know() {
        assert_eq!(check(GOOD), Ok(()));
        assert_eq!(check(&GOOD.replace("## Overview", "## Brand & Style").replace("## Components", "## Do’s and Don’ts")), Ok(()));
        assert_eq!(check(&GOOD.replace('\n', "\r\n")), Ok(()));
    }

    #[test]
    fn lofts_own_design_md_passes() {
        assert_eq!(check(include_str!("../../DESIGN.md")), Ok(()));
    }

    #[test]
    fn each_mistake_is_refused_with_its_line() {
        let refused = |text: &str| check(text).unwrap_err();
        assert_eq!(refused("# Daylight\n---\nname: x\n---\n"), "line 1: the file must open with its YAML front matter, a line of exactly `---`");
        assert_eq!(refused("---\nname: x\n\n## Colors\n"), "the YAML front matter opened at line 1 never closes: end it with a line of exactly `---`");
        assert!(refused(&GOOD.replace("rounded:\n  md: 8px", "rounded:\n  md: 8px\ncolors:\n  x: red")).starts_with("line 10: the top-level key `colors` is defined again (first at line 4)"));
        assert_eq!(refused(&GOOD.replace("## Components\n\n```yaml\ncomponents:", "## Components\n\n```yaml\nrounded:\n  sm: 4px\ncomponents:")), "line 45: the top-level key `rounded` is defined again (first at line 8): each one goes once in the whole file, front matter and ```yaml blocks together");
        assert_eq!(refused(&GOOD.replace("  md: 8px", "  md: 8px\n  md: 9px")), "line 10: `rounded.md` is defined again (first at line 9)");
        assert_eq!(refused(&GOOD.replace("## Iconography", "## Overview")), "line 38: the section `## Overview` is there twice (first at line 22)");
        assert_eq!(refused(&GOOD.replace("## Iconography", "## Brand & Style")), "line 38: `## Brand & Style` is the same section as the one at line 22");
        assert_eq!(refused(&GOOD.replace("## Iconography", "## Do's and Don'ts")), format!("line 42: `## Components` comes after `## Do's and Don'ts` (line 38); the format's sections go in this order: {ORDER}"));
        assert_eq!(refused(&GOOD.replace("{rounded.md}", "{rounded.lg}")), "line 50: `{rounded.lg}` refers to a token that doesn't exist");
        assert_eq!(refused(&format!("{GOOD}\n{}", "x".repeat(MAX_BYTES))), format!("it's {} bytes, over the 100000 Loft takes", GOOD.len() + 1 + MAX_BYTES));
        assert_eq!(refused("---\nname: x\ncolors\n---\n"), "line 3: `colors` isn't `key: value`");
        assert_eq!(refused("---\nname: x\n  colors: {}\n---\n"), "line 3: `colors` is indented under `name`, which already has a value");
        assert_eq!(refused("---\n  name: x\n---\n"), "line 2: `name` is indented under nothing");
        assert_eq!(refused("---\ncolors:\n  a: red\n   b: blue\n---\n"), "line 4: `b` is indented under `colors.a`, which already has a value");
        assert_eq!(refused("---\ncolors:\n    a: red\n  b: blue\n---\n"), "line 4: `b` is indented differently from the other keys of `colors`");
        assert_eq!(refused("---\ncolors:\n\ta: red\n---\n"), "line 3: YAML is indented with spaces, not tabs");
    }

    #[test]
    fn flow_mappings_are_token_groups_like_block_ones() {
        assert_eq!(check("---\ncolors: {primary: \"#fff\"}\ncomponents:\n  b:\n    textColor: \"{colors.primary}\"\n---\n"), Ok(()));
        let md = |front: &str, uses: &str| format!("---\n{front}\ncomponents:\n  card:\n    {uses}\n---\n");
        assert_eq!(check(&md("spacing: { sm: 8px, md: 16px } # short", "padding: \"{spacing.sm}\"")), Ok(()));
        assert_eq!(check(&md("colors: {light: {surface: '#FAFDF7', \"on, top\": \"#000\"}, dark: {}}", "backgroundColor: \"{colors.light.surface}\"")), Ok(()));
        assert_eq!(check(&md("rounded: {\n  sm: 4px, # small\n  md: 8px\n}\nomitted: [motion, {section: voice}]", "rounded: \"{rounded.md}\"")), Ok(()));
        assert_eq!(check(&md("rounded:\n  sm: 4px", "style: {rounded: \"{rounded.sm}\", color: {colors.x}}")), Err("line 6: `{colors.x}` refers to a token that doesn't exist".into()));
        assert_eq!(check(&md("spacing: { sm: 8px, md: 16px }", "padding: \"{spacing.lg}\"")), Err("line 5: `{spacing.lg}` refers to a token that doesn't exist".into()));
        assert_eq!(check(&md("spacing: {sm: 8px, sm: 9px}", "x: 1")), Err("line 2: `spacing.sm` is defined again (first at line 2)".into()));
        assert_eq!(check(&md("spacing: {\n  sm: 8px", "x: 1")), Err("line 2: the `{` that opens the value of `spacing` never closes".into()));
        assert_eq!(check(&md("spacing: {sm: 8px} px", "x: 1")), Err("line 2: `px` follows the end of the value of `spacing`".into()));
        assert_eq!(check(&md("spacing: {sm: 8px]", "x: 1")), Err("line 2: `{sm: 8px]` isn't valid YAML at `]`".into()));
    }

    #[test]
    fn a_reference_outside_components_points_to_a_single_value() {
        assert_eq!(check(&GOOD.replace("rounded: \"{rounded.md}\"", "surface: \"{colors.light}\"")), Ok(()));
        assert_eq!(check(&GOOD.replace("  md: 8px", "  md: 8px\n  card: \"{colors.light}\"")), Err("line 10: `{colors.light}` refers to a group of tokens: outside `components`, a reference points to a single value".into()));
        assert_eq!(check(&GOOD.replace("  md: 8px", "  card: \"{colors.light.surface}\"\n  md: 8px")), Ok(()));
    }

    /// A DESIGN.md a Designer can attach (prompt injection) whose value nests 49 thousand brackets deep is refused
    /// with its line: reading it doesn't run the stack out and take Loft down.
    #[test]
    fn a_value_nested_too_deep_is_refused_not_a_crash() {
        let deep = |n: usize| format!("---\nspacing: {}{}\n---\n", "[".repeat(n), "]".repeat(n));
        assert!(deep(49_000).len() <= MAX_BYTES);
        assert_eq!(check(&deep(49_000)), Err(format!("line 2: the value nests more than {MAX_NESTING} brackets deep")));
        assert_eq!(check(&deep(MAX_NESTING)), Ok(()));
        assert!(check(&deep(MAX_NESTING + 1)).is_err());
        // Mappings in mappings, and in a ```yaml block.
        let maps = format!("---\nname: x\n---\n\n```yaml\nspacing: {}{}\n```\n", "{a:".repeat(24_000), "}".repeat(24_000));
        assert!(maps.len() <= MAX_BYTES);
        assert_eq!(check(&maps), Err(format!("line 6: the value nests more than {MAX_NESTING} brackets deep")));
    }

    /// A flow collection over 49 thousand lines that never closes is read in linear time: its brackets are counted as
    /// each line comes, not again from the start.
    #[test]
    fn a_long_open_flow_is_read_in_linear_time() {
        let text = format!("---\nspacing: [\n{}---\n", "[\n".repeat(49_000));
        assert!(text.len() <= MAX_BYTES);
        let start = std::time::Instant::now();
        assert_eq!(check(&text), Err("line 2: the `[` that opens the value of `spacing` never closes".into()));
        assert!(start.elapsed() < std::time::Duration::from_secs(2), "took {:?}", start.elapsed());
    }

    /// Security's shape: one 50,000-character key with thousands of short children kept 505 MB of paths. It is refused
    /// once the paths pass `MAX_PATH_BYTES`, block and flow alike; Loft's own DESIGN.md keeps far less.
    #[test]
    fn a_long_key_with_many_children_is_refused_before_it_takes_much_memory() {
        let long = "k".repeat(50_000);
        // Short names: 0, 1, …, z, 10, … in base 36.
        let name = |mut i: u32| {
            let mut s = String::new();
            loop {
                s.insert(0, char::from_digit(i % 36, 36).unwrap());
                i /= 36;
                if i == 0 {
                    return s;
                }
            }
        };
        let refused = format!("the token names add up to over {MAX_PATH_BYTES} bytes, counting each one with its parents' names: shorten the long keys");
        let block = format!("---\n{long}:\n{}---\n", (0..7_000).map(|i| format!("  {}:\n", name(i))).collect::<String>());
        assert!(block.len() <= MAX_BYTES);
        assert_eq!(check(&block), Err(format!("line 41: {refused}")));
        let flow = format!("---\nx: {{{long}: {{{}}}}}\n---\n", (0..5_000).map(|i| format!("{}: 1", name(i))).collect::<Vec<_>>().join(", "));
        assert!(flow.len() <= MAX_BYTES);
        assert_eq!(check(&flow), Err(format!("line 2: {refused}")));
        let mut tree = Tree::default();
        tree.read(include_str!("../../DESIGN.md").lines().skip(1).take_while(|l| *l != "---").enumerate().map(|(i, l)| (i + 2, l))).unwrap();
        assert!(tree.path_bytes < MAX_PATH_BYTES / 20, "{}", tree.path_bytes);
    }

    #[test]
    fn keys_values_and_comments() {
        assert_eq!(key_value("primary: \"#1A1C1E\" # ink"), Some(("primary".into(), " \"#1A1C1E\" ")));
        assert_eq!(key_value("\"on: top\": red"), Some(("on: top".into(), " red")));
        assert_eq!(key_value("url: http://x.y/z"), Some(("url".into(), " http://x.y/z")));
        assert_eq!(key_value("colors:"), Some(("colors".into(), "")));
        assert_eq!(key_value("just text"), None);
    }
}
