import { useSyncExternalStore } from "react";
import { api } from "./api";
import { onServerEvent } from "./events";

/** Hosted, in an org: who this loft belongs to, and the org around it. `on` is false everywhere else. */
export type Member = { id: string; email: string; name: string; role: "owner" | "member" };
export type Handoff = {
  id: string;
  agent_id: string;
  direction: "in" | "out";
  member: string;
  text: string;
  risk: "low" | "medium" | "high" | null;
  reason: string;
  status: string;
  reply: string | null;
  created_at: string;
};
export type Org = { on: false } | { on: true; me: string; owner: boolean; members: Member[]; auto_approve: RiskLimit; handoffs: Handoff[] };
export type RiskLimit = "none" | "low" | "medium" | "high";

let org: Org = { on: false };
let started = false;
const subs = new Set<() => void>();

function load() {
  api
    .org()
    .then((o) => {
      org = o;
      subs.forEach((f) => f());
    })
    .catch(() => {});
}

function start() {
  if (started) return;
  started = true;
  load();
  onServerEvent((e) => {
    if (e.type === "handoffs" || e.type === "resync") load();
  });
}

export function refreshOrg() {
  load();
}

/** The org this loft is part of, kept fresh by the event stream. */
export function useOrg(): Org {
  start();
  return useSyncExternalStore(
    (f) => (subs.add(f), () => subs.delete(f)),
    () => org,
  );
}

/** What the chat calls a member: their name, else the part of their email before the @. */
export function memberLabel(o: Org, id: string): string {
  const m = o.on ? o.members.find((x) => x.id === id) : undefined;
  if (!m) return "A teammate";
  return m.name?.trim() || m.email.split("@")[0];
}

/** Whether this member may change a shared agent's setup: whoever shared it, or an owner. */
export function canEditShared(o: Org, sharedBy: string | null | undefined): boolean {
  if (!sharedBy || !o.on) return true;
  return sharedBy === o.me || o.owner;
}
