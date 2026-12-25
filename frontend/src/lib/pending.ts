/** The permission card a `#perm-<id>` link points at, inside the chat's transcript only (the Inspector shows a copy of it). */
export function permCard(transcript: ParentNode | null, hash: string): Element | null {
  if (!transcript || !hash.startsWith("#perm-")) return null;
  return transcript.querySelector(`[id="${hash.slice(1).replace(/["\\]/g, "\\$&")}"]`);
}
