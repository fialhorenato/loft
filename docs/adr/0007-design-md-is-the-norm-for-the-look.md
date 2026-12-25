# DESIGN.md is the norm for a project's look

Status: accepted (2026-12-02)

## Context
A project's look lives in its code as design tokens: named values such as a colour or a corner radius (in Loft, the `@theme` block of the web's stylesheet and the Swift themes that copy it by hand). Nothing recorded the rules for using them, the Designer re-read the whole UI at every UI grill, and copies drifted with nobody noticing (the Mac's third text colour no longer matches the web's). A project can now keep a DESIGN.md at its repo root, in Google's DESIGN.md format: the tokens as YAML and the rules as prose. The same values then exist in two places, and one of them has to win.

## Decision
DESIGN.md is the norm. The code follows its values, and code that differs is a finding in the Designer's review of a UI ticket, not a reason to change the file. Only a decision of the user changes it: an answer in a UI grill round, or a UI ticket the user asked for. No agent changes it on its own.

Rejected: the code as the source of truth, with DESIGN.md only describing it. The file would go stale silently, and a decision about the look would have nowhere to be made before the code exists.

## Consequences
- A change to the look ships as one pull request with the DESIGN.md change and the code that applies it.
- The Designer reviews UI tickets against written rules, beyond comparing screenshots with mockups.
- The values are kept in two places, and keeping them equal is review work: Loft generates no code from the tokens.
- A project can turn DESIGN.md off in its Project settings; a file already in its repo is still read.
