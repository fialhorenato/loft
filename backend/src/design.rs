//! The end of a UI grill: `attach_design` writes the UI section, in text, on the spec and its UI tickets, and keeps
//! the spec mockups in a folder per spec in Loft's storage: never in the repo, and outside the workspaces and the
//! uploads (docs/adr/0005-workspaces-outside-the-checkout.md). The Delivery records it, so the Dev's and the
//! reviewers' briefs name the mockups. The folder goes when the Delivery ends (its spec PR merged or closed, or a plan
//! kept in Loft merged); the daily sweep removes what is left of closed specs, and Clean lists every folder, the ones
//! of closed specs ticked and the others locked ("spec #N in progress").
//! Given the project's DESIGN.md, it checks it and commits it at the root of the spec branch (`crate::design_md`).
//! A UI grill on a free topic (`/grill-ui`) attaches its design the same way to the standalone UI ticket it published:
//! the ticket's Delivery keeps it, its mockups get a folder of their own, and its DESIGN.md goes on the ticket branch.
//! A UI grill on one published ticket (`/grill-ui #N`) writes the section on that ticket only: a ticket of a spec adds
//! its mockups to the spec's folder and leaves the spec alone; a standalone ticket goes like a free topic's.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use serde_json::{Value, json};

use crate::db::{Agent, Delivery, Design};
use crate::grill::{GrillSpec, GrillTicket, Session};
use crate::state::AppState;

/// The heading of the UI section.
const HEADING: &str = "## UI";
/// Next to the workspaces folder, in Loft's storage: a folder per spec.
const FOLDER: &str = "spec-mockups";
const MAX_MOCKUPS: usize = 30;

pub fn mcp_tools() -> Vec<Value> {
    vec![json!({
        "name": "attach_design",
        "description": "At the end of a UI grill, before `grill_end`: write the UI section (`## UI`, in text) on the grill's spec and on each of its UI tickets (on a free topic, `/grill-ui`: on the standalone UI ticket the grill published; on one ticket, `/grill-ui #N`: on that ticket only, never its spec), and hand Loft the final mockups. Each section names the tokens and components it uses as the project's DESIGN.md names them, and ends with an Open list (“Em aberto” in Portuguese) of what the grill didn't decide. Loft writes or replaces the section on GitHub (or on the Loft issues of a plan kept in Loft), so calling it again replaces it and never doubles it. It copies the mockups into the spec mockups folder in its own storage (a standalone ticket's own folder on a free topic), outside the repo, and the Dev and the reviewers get their paths in their briefs. A body must stay within the 20000 characters a Loft issue keeps. With `design_md`, Loft checks the project's DESIGN.md and commits it at the root of the spec branch, so it ships in the spec PR; on a free topic, at the root of the ticket's branch, which Loft creates and the ticket's Delivery builds on.",
        "inputSchema": { "type": "object", "properties": {
            "spec": { "type": "string", "description": "The spec's UI section in Markdown, without the `## UI` heading: per screen, its flow, states (empty, loading, error, full), copy, the components to reuse and the names of its mockups. Name the tokens and components as the project's DESIGN.md names them (`{colors.primary}`, `button-primary`), and end with an Open list (“Em aberto” in Portuguese): what the grill didn't decide. Use `###` for subheadings, never `##`. Leave it out on a free topic, which has no spec, and on one ticket (`/grill-ui #N`), whose spec stays as it is." },
            "tickets": { "type": "array", "description": "The UI section of every UI ticket of the spec; on a free topic, of the one standalone UI ticket the grill published; on one ticket (`/grill-ui #N`), of that ticket.", "items": { "type": "object", "properties": {
                "ticket": { "type": ["integer", "string"], "description": "The ticket: its GitHub issue number, or its Loft issue id in a plan kept in Loft." },
                "section": { "type": "string", "description": "The ticket's UI section, like the spec's, for its own screens only." }
            }, "required": ["ticket", "section"] } },
            "mockups": { "type": "array", "items": { "type": "string" }, "description": "The local paths of the final mockups (PNG, JPEG, GIF or WebP, at most 3.75 MB each), named as the sections name them (`home-empty.png`). They replace the ones attached before; leave it out to keep those. On one ticket of a spec (`/grill-ui #N`) they join the spec's mockups, so a name those already use is refused." },
            "design_md": { "type": "string", "description": "The project's DESIGN.md, when the grill created or changed it: its full text, or the local path of the file. It must follow Google's DESIGN.md format (https://github.com/google-labs-code/design.md/blob/main/docs/spec.md). Loft refuses it, saying what and on which line, and writes nothing (no section, mockup or commit) when: the YAML front matter doesn't open on the first line with `---` or never closes with `---`; a top-level key (`colors`, `typography`...) is defined twice, front matter and ```yaml blocks counted together; a `##` section is there twice; the format's sections (Overview, Colors, Typography, Layout, Elevation & Depth, Shapes, Motion & Micro-interaction, Voice & Content Strategy, Components, Do's and Don'ts) are out of that order; a `{group.name}` reference names a token that doesn't exist, or a group of tokens outside `components`; or the file is over 100000 bytes. Sections and tokens the format doesn't know are fine. Calling again with the same text makes no new commit. A plan kept in Loft has no repo, so it takes none, and neither does a project that turned its `design_md` Project setting off. Leave it out when the grill didn't touch the file." }
        }, "required": ["tickets"] }
    })]
}

/// Handles `attach_design`. None for any other tool.
pub async fn mcp_call(state: &AppState, me: &Agent, name: &str, args: &Value) -> Option<Result<String, String>> {
    (name == "attach_design").then_some(())?;
    Some(attach(state, me, args).await)
}

/// The spec mockups folder of spec #spec on `repo` (`loft:<project>` for a plan kept in Loft): beside the workspaces,
/// in Loft's storage. Named after the spec, with a hash of it so two names that read alike never share one.
pub fn mockups_dir(state: &AppState, repo: &str, spec: i64) -> PathBuf {
    use sha2::{Digest, Sha256};
    let name: String = repo.chars().map(|c| if c.is_ascii_alphanumeric() || c == '-' { c } else { '_' }).collect();
    let hash: String = Sha256::digest(format!("{repo}#{spec}")).iter().take(4).map(|b| format!("{b:02x}")).collect();
    mockups_root(state).join(format!("{name}-{spec}-{hash}"))
}

/// The folder that holds every spec's mockups folder.
pub fn mockups_root(state: &AppState) -> PathBuf {
    let storage = &state.cfg.storage_dir;
    storage.parent().unwrap_or(storage).join(FOLDER)
}

/// Whether `path` is named as a spec mockups folder (an entry of [`mockups_root`]), for Clean to tell it from a
/// workspace item. [`remove_folder`] checks it again on disk.
pub fn is_mockups(state: &AppState, path: &Path) -> bool {
    path.parent() == Some(mockups_root(state).as_path())
}

/// Removes the spec mockups of `d`, and any staged ones, now that its Delivery has ended. What can't go is left
/// for the daily sweep.
pub fn forget_mockups(state: &AppState, d: &Delivery) {
    let dir = mockups_dir(state, &d.repo, d.spec);
    for path in [staging(&dir), dir] {
        if let Err(e) = remove_folder(state, &path) {
            tracing::warn!("couldn't remove the spec mockups in {}: {e}", path.display());
        }
    }
}

/// Removes `path`, an entry of the spec mockups folder: never anything outside it, and never through a symlink (a
/// link goes, not what it points to). One already gone is fine.
pub fn remove_folder(state: &AppState, path: &Path) -> Result<(), String> {
    use crate::sys::Canonical;
    let meta = match path.symlink_metadata() {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Err(e) => return Err(e.to_string()),
        Ok(m) => m,
    };
    let root = mockups_root(state).canonical().map_err(|e| e.to_string())?;
    let named = path.file_name().is_some_and(|n| n != ".." && n != ".");
    if !named || path.parent().and_then(|p| p.canonical().ok()) != Some(root) {
        return Err("not a spec mockups folder".into());
    }
    let r = if meta.is_dir() { std::fs::remove_dir_all(path) } else { std::fs::remove_file(path) };
    r.map_err(|e| e.to_string())
}

/// A spec mockups folder on disk, and whether its spec still needs it.
#[derive(Clone, Debug, PartialEq)]
pub struct Leftover {
    pub path: PathBuf,
    pub name: String,
    /// Why it stays ("spec #40 in progress", or that Loft couldn't tell); None when it can go.
    pub kept: Option<String>,
    /// Why it can go ("spec #40 closed", "spec #40 not found on GitHub", "no Delivery"), or what it belongs to when kept.
    pub why: String,
}

/// Every spec mockups folder (staged ones too), each with whether its spec is still open: its Delivery hasn't ended
/// and its spec isn't closed, on GitHub or in Loft. A folder no Delivery names is left over.
pub async fn leftovers(state: &AppState) -> Vec<Leftover> {
    let root = mockups_root(state);
    let mut found: Vec<(String, PathBuf)> = std::fs::read_dir(&root).into_iter().flatten().flatten().map(|e| (e.file_name().to_string_lossy().into_owned(), e.path())).collect();
    if found.is_empty() {
        return vec![];
    }
    found.sort();
    let deliveries = match state.db.all_deliveries() {
        Ok(d) => d,
        Err(e) => {
            let kept = format!("couldn't read the Deliveries: {e}");
            return found.into_iter().map(|(name, path)| Leftover { path, name, kept: Some(kept.clone()), why: String::new() }).collect();
        }
    };
    let by_name: HashMap<String, &Delivery> = deliveries.iter().filter_map(|d| Some((mockups_dir(state, &d.repo, d.spec).file_name()?.to_string_lossy().into_owned(), d))).collect();
    let mut out = vec![];
    for (name, path) in found {
        let base = name.strip_suffix(".new").unwrap_or(&name);
        let (kept, why) = match by_name.get(base) {
            None => (None, "no Delivery".to_string()),
            Some(d) => spec_state(state, d).await,
        };
        out.push(Leftover { path, name, kept, why });
    }
    out
}

/// Whether spec `d` still needs its mockups: (why it stays, None when it can go; what is said about it).
async fn spec_state(state: &AppState, d: &Delivery) -> (Option<String>, String) {
    let what = crate::delivery::subject(d);
    if matches!(d.state.as_str(), "settled" | "merged") {
        return (None, format!("{what} ended"));
    }
    let open = if d.local {
        match state.db.get_task(&d.spec_id) {
            Ok(t) => Ok(t.is_some_and(|t| t.state() == "open")),
            Err(e) => Err(format!("{what}: couldn't read its Loft issue: {e}")),
        }
    } else {
        match crate::github::get(state, &format!("/repos/{}/issues/{}", d.repo, d.spec)).await {
            Ok(v) => Ok(v["state"] != "closed"),
            // Gone, or the token can no longer see it: Loft reads that as gone, as it does for the Delivery itself, but
            // says so rather than "closed".
            Err(e) if crate::github::is_gone(&e) => return (None, format!("{what} not found on GitHub")),
            Err(_) => Err(format!("{what}: couldn't check GitHub")),
        }
    };
    match open {
        Ok(true) => (Some(format!("{what} in progress")), what),
        Ok(false) => (None, format!("{what} closed")),
        Err(e) => (Some(e), what),
    }
}

/// The line of a ticket's brief that names the spec mockups, for a UI ticket of a Delivery whose UI grill attached its design.
pub fn brief_line(d: &Delivery, n: i64, what: &str) -> Option<String> {
    let design = d.design.as_ref().filter(|g| g.tickets.contains(&n))?;
    let whose = if d.standalone { "ticket" } else { "spec" };
    let mockups = if design.mockups.is_empty() {
        String::new()
    } else {
        format!(" and the {whose} mockups it names, in `{}`: {}", design.dir, design.mockups.iter().map(|m| format!("`{m}`")).collect::<Vec<_>>().join(", "))
    };
    Some(format!("This is a UI ticket whose screens the UI grill decided: {what} the ticket's `## UI` section{mockups}."))
}

/// An issue the design goes on.
#[derive(Debug, Clone, PartialEq)]
enum Target {
    Github { repo: String, number: i64 },
    Loft { id: String },
}

impl Target {
    fn shown(&self) -> String {
        match self {
            Target::Github { number, .. } => format!("#{number}"),
            Target::Loft { id } => format!("Loft issue {id}"),
        }
    }
}

/// Where a ticket of `spec` is: a GitHub issue (maybe of another repo, by its URL) or, in a plan kept in Loft, its Loft issue.
fn ticket_target(spec: &GrillSpec, t: &GrillTicket) -> Option<Target> {
    if spec.repo.is_empty() {
        return t.url.strip_prefix("/issues/").filter(|id| !id.is_empty()).map(|id| Target::Loft { id: id.into() });
    }
    let path = t.url.strip_prefix("https://github.com/")?;
    let mut parts = path.splitn(4, '/');
    let (owner, repo, issues, n) = (parts.next()?, parts.next()?, parts.next()?, parts.next()?);
    (issues == "issues").then_some(())?;
    Some(Target::Github { repo: format!("{owner}/{repo}"), number: n.parse().ok()? })
}

/// Whether `given` (a number, `#42`, a Loft issue id) names ticket `t`.
fn names(given: &Value, t: &GrillTicket, target: &Target) -> bool {
    let n = given.as_i64().or_else(|| given.as_str().and_then(|s| s.trim().trim_start_matches('#').parse().ok()));
    match target {
        Target::Loft { id } => given.as_str().is_some_and(|s| s.trim() == id) || n == Some(t.number),
        Target::Github { .. } => n == Some(t.number),
    }
}

/// The lines of `text`, each with whether it's a `##` heading (up to three spaces, then `## `) and not a line of a
/// fenced code block, where specs and tickets quote `## UI` or `## Branch`; and the fence left open, if any: its
/// character and length.
fn headings(text: &str) -> (Vec<(&str, bool)>, Option<(char, usize)>) {
    use crate::design_md::{Fenced, Fences};
    let mut fences = Fences::default();
    let out = text.lines().map(|line| (line, matches!(fences.line(line), Fenced::Text(Some(t)) if t.starts_with("## ")))).collect();
    (out, fences.open)
}

/// The UI section the agent wrote, without a `## UI` heading of its own. Refused when empty, when it has a `##`
/// heading or leaves a code fence open: either would end the section early, or swallow the next one, and leave its
/// rest behind the next time it's replaced.
fn section_text(v: &Value, what: &str) -> Result<String, String> {
    let text = v.as_str().unwrap_or("").trim();
    let text = text.strip_prefix(HEADING).filter(|r| r.starts_with('\n') || r.is_empty()).unwrap_or(text).trim();
    if text.is_empty() {
        return Err(format!("{what}'s UI section is empty: write its screens' flow, states, copy and components."));
    }
    let (lines, open) = headings(text);
    if lines.iter().any(|(_, h)| *h) {
        return Err(format!("{what}'s UI section has a `##` heading: use `###` inside it, since `##` would end the section. Nothing was written."));
    }
    if open.is_some() {
        return Err(format!("{what}'s UI section leaves a code fence open: close it. Nothing was written."));
    }
    Ok(text.to_string())
}

/// `body` with this UI section in place of the one it had, or else before its "## Branch" section, or at its end.
/// Headings inside fenced code blocks are text, not sections. A fence the body leaves open is closed at its end, where
/// GitHub ends it too: nothing the body says changes, and the section lands after it, found again on the next run.
pub(crate) fn with_section(body: &str, text: &str) -> String {
    let section = format!("{HEADING}\n\n{text}");
    let closed;
    let (mut lines, open) = headings(body);
    if let Some((c, n)) = open {
        closed = format!("{}\n{}", body.trim_end(), c.to_string().repeat(n));
        lines = headings(&closed).0;
    }
    // The part before the first `##` heading, then one block per section.
    let mut blocks: Vec<(bool, Vec<&str>)> = vec![(false, vec![])];
    for (line, heading) in lines {
        if heading {
            blocks.push((true, vec![]));
        }
        blocks.last_mut().unwrap().1.push(line);
    }
    let blocks: Vec<(bool, String)> = blocks.into_iter().map(|(h, b)| (h, b.join("\n").trim().to_string())).collect();
    let is = |(h, b): &(bool, String), name: &str| *h && b.lines().next().is_some_and(|l| l.trim() == name);
    let mut out: Vec<String> = vec![];
    let mut placed = false;
    for b in blocks.iter().filter(|(_, b)| !b.is_empty()) {
        if is(b, HEADING) {
            if !placed {
                out.push(section.clone());
                placed = true;
            }
            continue;
        }
        if !placed && is(b, "## Branch") {
            out.push(section.clone());
            placed = true;
        }
        out.push(b.1.clone());
    }
    if !placed {
        out.push(section);
    }
    out.join("\n\n")
}

/// Whether `body` has a UI section (`## UI` outside a code block): a UI grill wrote it there with `attach_design`.
pub(crate) fn has_section(body: &str) -> bool {
    headings(body).0.iter().any(|(line, heading)| *heading && line.trim() == HEADING)
}

/// A mockup's name in the folder: the file's own name, with the extension its bytes call for. Letters and digits of
/// any script stay (`Início vazio.png` is `Início-vazio.png`, as a section written in Portuguese names it), and so do
/// other non-ASCII characters, such as the accents of a name in decomposed form; spaces, controls, invisible
/// characters and ASCII punctuation other than `-_.` become `-`.
fn mockup_name(path: &str, ext: &str) -> String {
    let file = std::path::Path::new(path.trim()).file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
    let keep = |c: char| !is_invisible(c) && (c.is_alphanumeric() || "-_.".contains(c) || !(c.is_ascii() || c.is_whitespace() || c.is_control()));
    let stem: String = file.chars().map(|c| if keep(c) { c } else { '-' }).collect();
    let stem = stem.trim_matches(['.', '-']);
    format!("{}.{ext}", if stem.is_empty() { "mockup" } else { stem })
}

/// Whether `c` is a Unicode format character (General Category Cf), invisible, such as a zero-width space, or
/// reordering the text around it, such as a bidi override; or another character that shows nothing: Hangul fillers,
/// the grapheme joiner and variation selectors. A name holding one doesn't read as what it is.
pub(crate) fn is_invisible(c: char) -> bool {
    const CF: &[(u32, u32)] = &[
        (0xAD, 0xAD), (0x600, 0x605), (0x61C, 0x61C), (0x6DD, 0x6DD), (0x70F, 0x70F), (0x890, 0x891), (0x8E2, 0x8E2),
        (0x180E, 0x180E), (0x200B, 0x200F), (0x202A, 0x202E), (0x2060, 0x2064), (0x2066, 0x206F), (0xFEFF, 0xFEFF),
        (0xFFF9, 0xFFFB), (0x110BD, 0x110BD), (0x110CD, 0x110CD), (0x13430, 0x1343F), (0x1BCA0, 0x1BCA3),
        (0x1D173, 0x1D17A), (0xE0001, 0xE0001), (0xE0020, 0xE007F),
        // Not Cf, but blank all the same.
        (0x34F, 0x34F), (0x115F, 0x1160), (0x3164, 0x3164), (0xFFA0, 0xFFA0), (0xFE00, 0xFE0F), (0xE0100, 0xE01EF),
    ];
    CF.iter().any(|&(a, b)| (a..=b).contains(&(c as u32)))
}

/// The newest UI grill of `me` that wasn't replaced by another: running, or ended (a second call after `grill_end`).
fn ui_grill(state: &AppState, me: &Agent) -> Option<Session> {
    state.db.list_grills(&me.id).ok()?.into_iter().find(|s| s.is_ui() && s.end_reason.as_deref() != Some("superseded"))
}

/// The mockups of a spec's `design` that the UI grill `grill` on one of its tickets can't replace: the ones it had before
/// that grill attached anything.
pub fn taken_mockups(design: Option<&Design>, grill: &str) -> Vec<String> {
    match design {
        Some(g) if g.grill.as_deref() == Some(grill) => g.before.clone(),
        Some(g) => g.mockups.clone(),
        None => vec![],
    }
}

/// Where a UI grill's design goes: the Delivery that keeps it, how replies name what it delivers, each issue that gets a
/// UI section (with its section and how replies name it), and the Delivery's tickets among them. `merge`: the design is
/// one ticket's, added to its spec's (`/grill-ui #N` on a ticket of a spec): its mockups join the spec's instead of
/// replacing them.
struct Plan {
    d: Delivery,
    shown: String,
    sections: Vec<(Target, String, String)>,
    tickets: Vec<i64>,
    merge: bool,
}

/// The design of a UI grill on `spec`: on the spec and each of its UI tickets, in the spec's Delivery.
fn spec_plan(state: &AppState, spec: &GrillSpec, args: &Value) -> Result<Plan, String> {
    if let Some(n) = spec.ticket {
        return ticket_plan(state, spec, n, args);
    }
    let spec_target = if spec.repo.is_empty() { Target::Loft { id: spec.id.clone() } } else { Target::Github { repo: spec.repo.clone(), number: spec.number } };
    let spec_shown = if spec.repo.is_empty() { format!("the spec “{}”", spec.title) } else { format!("spec #{}", spec.number) };
    let d = spec.delivery(state).ok_or_else(|| format!("{spec_shown} has no Delivery, so there is nowhere to attach its design."))?;
    if matches!(d.state.as_str(), "settled" | "merged") {
        return Err(format!("{spec_shown} has ended: its design can't be attached any more."));
    }

    // Every UI ticket gets its section, and only UI tickets do.
    let mut sections: Vec<(Target, String, String)> = vec![(spec_target, section_text(&args["spec"], "The spec")?, spec_shown.clone())];
    let given = args["tickets"].as_array().cloned().unwrap_or_default();
    let mut tickets: Vec<i64> = vec![];
    for t in &spec.tickets {
        let target = ticket_target(spec, t).ok_or_else(|| format!("Loft can't tell where the UI ticket “{}” is ({}).", t.title, t.url))?;
        let what = if spec.repo.is_empty() { format!("“{}”", t.title) } else { format!("#{}", t.number) };
        let mine: Vec<&Value> = given.iter().filter(|g| names(&g["ticket"], t, &target)).collect();
        match mine.as_slice() {
            [] => return Err(format!("{what} is a UI ticket of {spec_shown} and has no UI section: give one for every UI ticket. Nothing was written.")),
            [g] => sections.push((target.clone(), section_text(&g["section"], &what)?, what)),
            _ => return Err(format!("{what} has more than one UI section: give one. Nothing was written.")),
        }
        let n = match &target {
            Target::Loft { id } => d.tickets.iter().find(|x| &x.id == id).map(|x| x.number),
            Target::Github { .. } => Some(t.number),
        };
        tickets.extend(n);
    }
    let known = |g: &&Value| spec.tickets.iter().any(|t| ticket_target(spec, t).is_some_and(|target| names(&g["ticket"], t, &target)));
    if let Some(g) = given.iter().find(|g| !known(g)) {
        let ui: Vec<String> = spec.tickets.iter().map(|t| if spec.repo.is_empty() { format!("“{}”", t.title) } else { format!("#{}", t.number) }).collect();
        return Err(format!("{} isn't a UI ticket of {spec_shown} (they are {}). Nothing was written.", g["ticket"], if ui.is_empty() { "none".into() } else { ui.join(", ") }));
    }
    Ok(Plan { d, shown: spec_shown, sections, tickets, merge: false })
}

/// The design of a UI grill on one published ticket (`/grill-ui #N`): on that ticket only. A ticket of a spec keeps it in
/// the spec's Delivery, beside the spec's mockups, and the spec's own body is left alone; a standalone ticket in its own.
fn ticket_plan(state: &AppState, spec: &GrillSpec, n: i64, args: &Value) -> Result<Plan, String> {
    let what = format!("#{n}");
    if args["spec"].as_str().is_some_and(|x| !x.trim().is_empty()) {
        let spec_is = if spec.standalone() { "it has no spec".to_string() } else { format!("spec #{} stays as it is", spec.number) };
        return Err(format!("This UI grill is on ticket {what} only, and {spec_is}: leave out `spec` and give the ticket's UI section in `tickets`. Nothing was written."));
    }
    let shown = if spec.standalone() { format!("ticket {what}") } else { format!("spec #{}", spec.number) };
    let d = spec.delivery(state).ok_or_else(|| format!("{shown} has no Delivery, so there is nowhere to attach its design."))?;
    if matches!(d.state.as_str(), "settled" | "merged") {
        return Err(format!("{shown} has ended: its design can't be attached any more."));
    }
    let ticket = spec.tickets.first().cloned().unwrap_or(GrillTicket { number: n, title: String::new(), url: String::new() });
    let target = Target::Github { repo: spec.repo.clone(), number: n };
    let section = one_section(args, &ticket, &target, &what)?;
    Ok(Plan { d, shown, sections: vec![(target, section, what)], tickets: vec![n], merge: !spec.standalone() })
}

/// The one UI section `args` gives, for `ticket` (named `what`): refused when it gives none, several, or one for
/// another ticket.
fn one_section(args: &Value, ticket: &GrillTicket, target: &Target, what: &str) -> Result<String, String> {
    let given = args["tickets"].as_array().cloned().unwrap_or_default();
    let section = match given.iter().filter(|g| names(&g["ticket"], ticket, target)).collect::<Vec<_>>().as_slice() {
        [] => return Err(format!("{what} is this grill's UI ticket and has no UI section: give it in `tickets`. Nothing was written.")),
        [g] => section_text(&g["section"], what)?,
        _ => return Err(format!("{what} has more than one UI section: give one. Nothing was written.")),
    };
    if let Some(g) = given.iter().find(|g| !names(&g["ticket"], ticket, target)) {
        return Err(format!("{} isn't this grill's UI ticket (it is {what}). Nothing was written.", g["ticket"]));
    }
    Ok(section)
}

/// The design of a UI grill on a free topic (`/grill-ui`): on the standalone UI ticket it published, in that ticket's
/// own Delivery, so its mockups get a folder of their own. A Loft issue's Delivery is made now when it has none yet (its
/// Start delivery would make the same one), with `me` as its planner.
async fn topic_plan(state: &AppState, me: &Agent, s: &Session, args: &Value) -> Result<Plan, String> {
    let (repo, t) = crate::grill::topic_ticket(s).ok_or(
        "This UI grill is on a free topic and hasn't published its ticket yet: once the user said yes in a round, publish it with `mcp__loft__publish_tickets` (one standalone ticket: no `spec`, `ui: true`), then attach the design to it. Nothing was written.",
    )?;
    if args["spec"].as_str().is_some_and(|x| !x.trim().is_empty()) {
        return Err("This UI grill is on a free topic, with no spec: leave out `spec` and give the ticket's UI section in `tickets`. Nothing was written.".into());
    }
    let (target, d, shown) = if repo.is_empty() {
        let shown = format!("the ticket “{}”", t.title);
        if crate::delivery::local_of_issue(state, &t.id).is_none() {
            let issue = state.db.get_task(&t.id).ok().flatten().ok_or_else(|| format!("Loft issue {} is gone. Nothing was written.", t.id))?;
            let project = issue.project.trim();
            let _held = state.publish_locks.of(&crate::delivery::local_repo(project)).lock_owned().await;
            crate::delivery::record_local_standalone(state, project, &issue.id, &issue.title, &me.id);
        }
        let d = crate::delivery::local_of_issue(state, &t.id).ok_or_else(|| format!("{shown} has no Delivery, so there is nowhere to attach its design."))?;
        (Target::Loft { id: t.id.clone() }, d, shown)
    } else {
        let shown = format!("ticket #{}", t.number);
        let d = state.db.get_delivery(&repo, t.number).ok().flatten().ok_or_else(|| format!("{shown} has no Delivery, so there is nowhere to attach its design."))?;
        (Target::Github { repo: repo.clone(), number: t.number }, d, shown)
    };
    if matches!(d.state.as_str(), "settled" | "merged") {
        return Err(format!("{shown} has ended: its design can't be attached any more."));
    }
    let ticket = GrillTicket { number: t.number, title: t.title.clone(), url: String::new() };
    let what = if repo.is_empty() { format!("“{}”", t.title) } else { format!("#{}", t.number) };
    let section = one_section(args, &ticket, &target, &what)?;
    let n = match &target {
        Target::Loft { id } => d.tickets.iter().find(|x| &x.id == id).map_or(t.number, |x| x.number),
        Target::Github { .. } => t.number,
    };
    Ok(Plan { d, shown, sections: vec![(target, section, what)], tickets: vec![n], merge: false })
}

async fn body_of(state: &AppState, t: &Target) -> Result<String, String> {
    match t {
        Target::Github { repo, number } => {
            let i = crate::github::get(state, &format!("/repos/{repo}/issues/{number}")).await.map_err(|e| format!("Couldn't read #{number} on {repo}: {e}. Nothing was written."))?;
            Ok(i["body"].as_str().unwrap_or("").to_string())
        }
        Target::Loft { id } => state.db.get_task(id).ok().flatten().map(|t| t.description).ok_or_else(|| format!("Loft issue {id} is gone. Nothing was written.")),
    }
}

async fn write(state: &AppState, t: &Target, body: &str) -> Result<(), String> {
    match t {
        Target::Github { repo, number } => crate::mirror::write_body(state, repo, *number, body).await.map_err(|e| e.to_string()),
        Target::Loft { id } => {
            let mut task = state.db.get_task(id).ok().flatten().ok_or("it's gone")?;
            task.description = body.to_string();
            task.updated_at = crate::db::now();
            state.db.save_task(&task).map_err(|e| e.to_string())?;
            crate::tasks::emit(state, &task);
            Ok(())
        }
    }
}

/// Where new mockups wait, beside the spec's folder, until every body is written.
fn staging(dir: &std::path::Path) -> PathBuf {
    let name = dir.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    dir.with_file_name(format!("{name}.new"))
}

/// Writes these mockups, as `(name, bytes)`, into the staging folder of `dir`, in place of any left there.
fn stage_mockups(dir: &std::path::Path, files: &[(String, Vec<u8>)]) -> Result<PathBuf, String> {
    let new = staging(dir);
    if new.exists() {
        std::fs::remove_dir_all(&new).map_err(|e| format!("couldn't clear {}: {e}", new.display()))?;
    }
    std::fs::create_dir_all(&new).map_err(|e| format!("couldn't make {}: {e}", new.display()))?;
    for (name, bytes) in files {
        std::fs::write(new.join(name), bytes).map_err(|e| format!("couldn't write {name}: {e}"))?;
    }
    Ok(new)
}

/// Puts the staged mockups in place of the folder's.
fn swap_mockups(dir: &std::path::Path, new: &std::path::Path) -> Result<(), String> {
    if dir.exists() {
        std::fs::remove_dir_all(dir).map_err(|e| format!("couldn't clear {}: {e}", dir.display()))?;
    }
    std::fs::rename(new, dir).map_err(|e| format!("couldn't move them into {}: {e}", dir.display()))
}

async fn attach(state: &AppState, me: &Agent, args: &Value) -> Result<String, String> {
    let s = ui_grill(state, me).ok_or("`attach_design` ends a UI grill, and you have none: the user starts one from the Lead's end-of-planning card, or with `/grill-ui`.")?;
    let Plan { d, shown: spec_shown, sections, mut tickets, merge } = match &s.spec {
        Some(spec) => spec_plan(state, spec, args)?,
        None => topic_plan(state, me, &s, args).await?,
    };
    // A plan kept in Loft has no repo; only a GitHub one takes a DESIGN.md.
    let on_github = !d.local;
    let dir = mockups_dir(state, &d.repo, d.spec);
    let taken = if merge { taken_mockups(d.design.as_ref(), &s.id) } else { vec![] };

    // The mockups, read and checked before anything is written.
    let mockups = match args["mockups"].as_array() {
        None => None,
        Some(paths) if paths.len() > MAX_MOCKUPS => return Err(format!("At most {MAX_MOCKUPS} mockups: keep the final ones. Nothing was written.")),
        Some(paths) => {
            let mut files: Vec<(String, Vec<u8>)> = vec![];
            for p in paths {
                let p = p.as_str().unwrap_or("");
                let (bytes, ext) = crate::uploads::read_image(state, &me.id, p).map_err(|e| format!("Mockup {e}. Nothing was written."))?;
                let name = mockup_name(p, ext);
                if files.iter().any(|(n, _)| *n == name) {
                    return Err(format!("Two mockups are named `{name}`: give each its own name. Nothing was written."));
                }
                files.push((name, bytes));
            }
            // One ticket's design joins its spec's: the spec's mockups stay, and a name they use is refused. Within the
            // same grill, a mockup it attached before is replaced by its namesake.
            if let Some(n) = files.iter().map(|(n, _)| n).find(|n| taken.contains(n)) {
                return Err(format!("`{n}` is already a mockup of {spec_shown}, and this grill can't replace it ({} are taken): give this ticket's mockup another name, and name it so in the section. Nothing was written.", taken.join(", ")));
            }
            if merge && let Some(g) = &d.design {
                let kept: Vec<(String, Vec<u8>)> = g.mockups.iter().filter(|m| !files.iter().any(|(n, _)| n == *m)).filter_map(|m| Some((m.clone(), std::fs::read(dir.join(m)).ok()?))).collect();
                files.splice(0..0, kept);
            }
            Some(files)
        }
    };
    if merge && let Some(g) = &d.design {
        let mut all: Vec<i64> = g.tickets.iter().copied().filter(|t| !tickets.contains(t)).collect();
        all.append(&mut tickets);
        tickets = all;
    }

    // The DESIGN.md, checked before anything is written. A plan kept in Loft has no repo to commit it to: the rest goes on without it.
    let given_md = args["design_md"].as_str().filter(|s| !s.trim().is_empty());
    let design_md = match given_md {
        Some(_) if on_github && !crate::project_settings::design_md_on(state, &d.project) => {
            return Err(format!(
                "DESIGN.md refused: {} turned DESIGN.md off in its Project settings, so Loft takes none. Call attach_design again without `design_md`: the UI sections and the mockups are still taken. Nothing was written.",
                d.project.trim()
            ));
        }
        Some(v) if on_github => {
            let text = crate::design_md::given(state, &me.id, v).and_then(|t| crate::design_md::check(&t).map(|_| t)).map_err(|e| format!("DESIGN.md refused: {e}. Nothing was written."))?;
            if d.branch.is_empty() {
                return Err(format!("Loft doesn't know {spec_shown}'s branch yet, so the DESIGN.md has nowhere to go. Nothing was written."));
            }
            Some(format!("{}\n", text.trim_end()))
        }
        _ => None,
    };

    // Each body with its section, all within what a Loft issue keeps, before any is written.
    let mut bodies = vec![];
    for (target, text, what) in sections {
        let body = with_section(&body_of(state, &target).await?, &text);
        let n = body.chars().count();
        if n > crate::mirror::MAX_BODY {
            return Err(format!("{what} would be {n} characters with its UI section, over the {} a Loft issue keeps: shorten the section. Nothing was written.", crate::mirror::MAX_BODY));
        }
        bodies.push((target, body, what));
    }

    // New mockups wait in a staging folder until every body is written, so a write that fails leaves the folder the
    // Delivery names, and the briefs, as they were.
    let staged = match &mockups {
        Some(files) => Some(stage_mockups(&dir, files).map_err(|e| format!("The mockups weren't kept: {e}. Nothing was written."))?),
        None => None,
    };
    let kept_names: Vec<String> = match &mockups {
        Some(files) => files.iter().map(|(n, _)| n.clone()).collect(),
        None => d.design.as_ref().map(|g| g.mockups.clone()).unwrap_or_default(),
    };
    // The DESIGN.md goes first: when GitHub won't take it, nothing else is written. A standalone ticket's branch is made
    // for it now (its Delivery makes it only when it starts, and builds on this one then).
    let committed = match &design_md {
        Some(text) => {
            let made = if d.standalone {
                crate::planning::make_branch(state, &d.repo, d.spec, &d.branch, "ticket", None).await.map(|_| ()).map_err(|e| format!("Couldn't make the ticket branch `{}` for the DESIGN.md: {e}. Nothing was written.", d.branch))
            } else {
                Ok(())
            };
            let done = match made {
                Ok(()) => crate::design_md::commit(state, &d.repo, &d.branch, &crate::delivery::subject(&d), text).await.map_err(|e| format!("Couldn't commit DESIGN.md to `{}`: {e}. Nothing was written.", d.branch)),
                Err(e) => Err(e),
            };
            match done {
                Ok(sha) => Some(sha),
                Err(e) => {
                    if let Some(new) = &staged {
                        let _ = std::fs::remove_dir_all(new);
                    }
                    return Err(e);
                }
            }
        }
        None => None,
    };
    let mut written: Vec<String> = vec![];
    for (target, body, what) in &bodies {
        if let Err(e) = write(state, target, body).await {
            if let Some(new) = &staged {
                let _ = std::fs::remove_dir_all(new);
            }
            let done = if written.is_empty() { String::new() } else { format!(" ({} got it)", written.join(", ")) };
            let mockups = if staged.is_some() { " The new mockups weren't kept." } else { "" };
            let md = if committed.is_some() { " The DESIGN.md is committed: the same text again makes no new commit." } else { "" };
            return Err(format!("Couldn't write {}'s UI section: {e}{done}.{mockups}{md} Call attach_design again: it replaces the sections, so none is doubled.", target.shown()));
        }
        written.push(what.clone());
    }
    if let Some(new) = &staged {
        swap_mockups(&dir, new).map_err(|e| format!("The UI sections were written, but the mockups weren't kept: {e}. Call attach_design again."))?;
    }
    let branch_made = (d.standalone && committed.is_some()) || d.design.as_ref().is_some_and(|g| g.branch_made);
    let design = Design { dir: dir.display().to_string(), mockups: kept_names.clone(), tickets, by: me.id.clone(), attached_at: crate::db::now(), grill: Some(s.id.clone()), before: taken, branch_made };
    let saved = crate::delivery::update(state, &d.repo, d.spec, |d| d.design = Some(design)).ok_or("The Delivery record couldn't be saved.")?;
    // It ended while the sections were written: `update` kept no design and took the mockups away.
    if saved.design.is_none() {
        return Err(format!("{} ended while the design was being attached, so it keeps no design and no mockups (the UI sections were written: {}).", spec_shown, written.join(", ")));
    }
    let kept = if kept_names.is_empty() { "No mockups are attached.".to_string() } else { format!("{} mockup(s) are in `{}`: {}.", kept_names.len(), dir.display(), kept_names.join(", ")) };
    let md = match (&committed, given_md) {
        (Some(Some(sha)), _) if d.standalone => format!(" DESIGN.md is committed at the root of the ticket branch `{}` ({}): the ticket's Delivery builds on it, and it goes in the ticket's PR.", d.branch, &sha[..sha.len().min(7)]),
        (Some(Some(sha)), _) => format!(" DESIGN.md is committed at the root of `{}` ({}), so it goes in the spec PR.", d.branch, &sha[..sha.len().min(7)]),
        (Some(None), _) => format!(" DESIGN.md is unchanged on `{}`: no new commit.", d.branch),
        (None, Some(_)) => " The DESIGN.md wasn't taken: a plan kept in Loft has no repo to commit it to, so the design goes on without it.".into(),
        (None, None) => String::new(),
    };
    Ok(format!(
        "Attached the design: the `## UI` section is on {}. {kept}{md} The Dev and the reviewers get them in their briefs. Now finish the grill with `mcp__loft__grill_end`.",
        written.join(", ")
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_section_is_replaced_in_place_or_goes_before_the_branch_or_at_the_end() {
        let body = "## What to build\n\nA screen.\n\n## Acceptance criteria\n\n- [ ] works\n\n## Branch\n\nCommit on `spec/1-x`.";
        let once = with_section(body, "### Home\n\nEmpty: “Nothing yet”.");
        assert_eq!(once, "## What to build\n\nA screen.\n\n## Acceptance criteria\n\n- [ ] works\n\n## UI\n\n### Home\n\nEmpty: “Nothing yet”.\n\n## Branch\n\nCommit on `spec/1-x`.");
        let twice = with_section(&once, "### Home\n\nEmpty: “No items”.");
        assert_eq!(twice, once.replace("Nothing yet", "No items"), "replaced, never doubled");
        assert_eq!(with_section("Intro.\n\n## Problem\n\nIt hurts.\n", "Two screens."), "Intro.\n\n## Problem\n\nIt hurts.\n\n## UI\n\nTwo screens.");
        assert_eq!(with_section("", "Two screens."), "## UI\n\nTwo screens.");
    }

    #[test]
    fn headings_in_fenced_code_blocks_are_text() {
        // A `## UI` quoted in a fence is neither replaced nor split on: the fence stays whole, and the section goes at the end.
        let body = "## Problem\n\nx\n\n```md\n## UI\nnot a heading\n```\n\n## More\n\ny";
        let once = with_section(body, "### Home");
        assert_eq!(once, format!("{body}\n\n## UI\n\n### Home"));
        assert_eq!(with_section(&once, "### List"), format!("{body}\n\n## UI\n\n### List"), "the real one is replaced");
        // A quoted `## Branch` isn't the Branch section; tildes, longer fences and indented fences count too.
        let body = "## What to build\n\n~~~\n## Branch\n~~~\n\n````\n```\n## UI\n````\n\n  ```\n## Branch\n  ```\n\n## Branch\n\nCommit.";
        let (before, after) = body.split_at(body.rfind("## Branch").unwrap());
        assert_eq!(with_section(body, "### Home"), format!("{before}## UI\n\n### Home\n\n{after}"));
        // Inline code of three backticks on one line opens no fence.
        let body = "## Notes\n\nRun ```x``` first.\n\n## Branch\n\nCommit.";
        assert_eq!(with_section(body, "### Home"), "## Notes\n\nRun ```x``` first.\n\n## UI\n\n### Home\n\n## Branch\n\nCommit.");
    }

    #[test]
    fn a_body_that_leaves_a_fence_open_still_has_its_section_replaced() {
        // The fence comes from the body the Lead or a person wrote. It's closed at the end, where GitHub ends it: the
        // `## Branch` after it was code already, and the section goes after the fence, replaced on the next run.
        let body = "## Problem\n\n```\nunclosed\n\n## Branch\n\nCommit.";
        let once = with_section(body, "### Home");
        assert_eq!(once, format!("{body}\n```\n\n## UI\n\n### Home"));
        assert_eq!(with_section(&once, "### List"), once.replace("### Home", "### List"), "replaced, never doubled");
        let body = "## Problem\n\n~~~~ md\nunclosed\n";
        let once = with_section(body, "### Home");
        assert_eq!(once, "## Problem\n\n~~~~ md\nunclosed\n~~~~\n\n## UI\n\n### Home");
        assert_eq!(with_section(&once, "### List"), once.replace("### Home", "### List"));
        // Closed fences still quote: a `## UI` in one and in the unclosed one stay text, through two runs.
        let body = "## Notes\n\nExample:\n\n```md\n## UI\n\n### Quoted example\n```\n\n## Problem\n\n```\nunclosed\n\n## Branch\n\nCommit.";
        let once = with_section(body, "### Home");
        assert_eq!(once, format!("{body}\n```\n\n## UI\n\n### Home"));
        assert_eq!(with_section(&once, "### List"), once.replace("### Home", "### List"));
        let body = "```\n## UI\nall fenced";
        let once = with_section(body, "### Home");
        assert_eq!(once, "```\n## UI\nall fenced\n```\n\n## UI\n\n### Home");
        assert_eq!(with_section(&once, "### List"), once.replace("### Home", "### List"));
    }

    #[test]
    fn sections_with_a_level_two_heading_or_nothing_are_refused() {
        assert_eq!(section_text(&json!("## UI\n\n### Home\nFull."), "The spec").unwrap(), "### Home\nFull.");
        assert!(section_text(&json!("### Home\n\n## States"), "The spec").unwrap_err().contains("`##` heading"));
        assert!(section_text(&json!("  "), "#42").unwrap_err().starts_with("#42's UI section is empty"));
        // In a fence, a `##` line is text; a fence left open would swallow what follows the section.
        assert_eq!(section_text(&json!("### Home\n```md\n## UI\n```"), "#42").unwrap(), "### Home\n```md\n## UI\n```");
        assert!(section_text(&json!("### Home\n```md\nopen"), "#42").unwrap_err().contains("leaves a code fence open"));
    }

    #[test]
    fn mockups_keep_their_names_with_the_extension_of_their_bytes() {
        assert_eq!(mockup_name("/tmp/x/home-empty.png", "png"), "home-empty.png");
        assert_eq!(mockup_name("shots/Home Full.jpeg", "jpg"), "Home-Full.jpg");
        assert_eq!(mockup_name("../..", "png"), "mockup.png");
        assert_eq!(mockup_name("shots/Início vazio.png", "png"), "Início-vazio.png");
        assert_eq!(mockup_name("shots/Ini\u{301}cio.png", "png"), "Ini\u{301}cio.png", "decomposed accents stay");
        assert_eq!(mockup_name("shots/日本\u{a0}語?.png", "png"), "日本-語.png");
        // Invisible and bidi format characters would hide what a name is.
        assert_eq!(mockup_name("a/\u{202e}gnp.exe.png", "png"), "gnp.exe.png");
        assert_eq!(mockup_name("..\u{200b}.png", "png"), "mockup.png");
        assert_eq!(mockup_name("x/\u{feff}home\u{200d}full.png", "png"), "home-full.png");
        assert_eq!(mockup_name("x/\u{3164}\u{115f}home\u{34f}full\u{fe0f}.png", "png"), "home-full.png");
    }
}
