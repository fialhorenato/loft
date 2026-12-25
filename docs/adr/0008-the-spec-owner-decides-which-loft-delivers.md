# The spec's Owner on GitHub decides which Loft delivers it

Status: accepted (2026-12-08)

## Context
Several people on one team each run their own Loft on the same repo. Each Loft keeps its own Delivery record, so nothing tells one Loft that another is delivering a spec: spec #618, published from one Loft, was built by a teammate's agents by hand, and the first Loft still showed it "Not started 0/14" after its spec PR merged. Two Lofts starting the same spec would push to one spec branch and hand out the same tickets. GitHub is the only state every Loft on the team sees, and each Loft already knows its user's GitHub login and mirrors each issue's Owner.

## Decision
- **A spec's Owner (its GitHub assignee) is the person whose Loft delivers it.** Handing a spec to someone else is changing its Owner.
- **It is a lock, not a warning.** In a Loft whose user isn't the Owner, the spec shows who delivers it and its progress read from GitHub, and no Start delivery: a Take over button (with a confirmation) makes the Loft's user the Owner first.
- **A spec with no Owner is open to the team**: whoever starts its Delivery becomes its Owner before the first ticket goes out. Publishing still makes the publisher the Owner.
- **The open tickets follow the spec's Owner.** A Delivery running in a Loft whose user stops being the Owner, also when the spec is left with no Owner, is paused, and its open tickets lose `in-progress`, so the new Owner's Loft can hand them out.
- Rejected: **a warning only** (it wouldn't stop two Lofts building the same spec branch) and **a shared Delivery record** (a server or a file in the repo that every Loft would sync; much more to build for a team-sized problem).

## Consequences
- The local Delivery record stops being the source of truth on who delivers a spec; GitHub's assignee is.
- Every Start reads GitHub again first, and `in-progress` comes off a ticket when it closes, so the label works as a signal between Lofts.
- Two Lofts can still race on a spec with no Owner within a poll; the window is human-paced and accepted.
- What lives only in one Loft (spec mockups, the grill's chat) doesn't move with the spec; Take over warns about the mockups.
