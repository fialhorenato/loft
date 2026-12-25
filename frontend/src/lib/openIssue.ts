import { createContext, useContext, type MouseEvent } from "react";

/** Opens a Loft issue in a modal over the page (the chat's, #886). None: issue links go to the Issues page. */
export const OpenIssue = createContext<((id: string) => void) | null>(null);

/** A plain left click: Cmd/Ctrl, Shift or Alt keep the link's own behaviour (a new tab, a new window). Middle-click
 *  never reaches `onClick`. */
export function plainClick(e: Pick<MouseEvent, "button" | "metaKey" | "ctrlKey" | "shiftKey" | "altKey">): boolean {
  return e.button === 0 && !e.metaKey && !e.ctrlKey && !e.shiftKey && !e.altKey;
}

/** An issue link's `onClick`: a plain click opens the issue in the modal, when there is one. */
export function useIssueClick(id: string) {
  const open = useContext(OpenIssue);
  return open
    ? (e: MouseEvent) => {
        if (!plainClick(e)) return;
        e.preventDefault();
        open(id);
      }
    : undefined;
}
