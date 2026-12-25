import { useState } from "react";
import { Link } from "react-router";
import { Info, Palette, TriangleAlert } from "lucide-react";
import { cx } from "../../lib/format";
import { api, type Message } from "../../lib/api";
import { uiGrillRouteView, type UiGrillRoute } from "../../lib/uiGrill";
import { useAction } from "../../lib/useAction";
import { ActionButton } from "../../components/ActionButton";
import { ErrorLine } from "../../components/Callout";

/** The line `/grill-ui` left in this chat: where the UI grill went, why it didn't start, or why it runs here, with the
 *  button asking lofty for a Designer. */
export function UiGrillRouteLine({ m }: { m: Message }) {
  const route: UiGrillRoute = m.meta.ui_grill_route;
  const [sent, setSent] = useState(false);
  const sending = useAction();
  const v = uiGrillRouteView(route, sent);
  const Icon = v.warn ? TriangleAlert : Info;
  return (
    <div className="flex flex-col items-center gap-1.5 text-center">
      <div className={cx("whitespace-pre-wrap [overflow-wrap:anywhere] font-mono text-[11px]", v.warn ? "text-warn" : "text-fg-3")}>
        <Icon className="mr-1.5 inline size-3 align-[-2px]" />
        {m.content}
        {v.link && (
          <>
            {" "}
            <Link to={`/agents/${v.link.to}`} className="text-accent hover:underline">
              {v.link.label}
            </Link>
          </>
        )}
      </div>
      {v.offer && route.setup && (
        <ActionButton
          variant="secondary"
          className="text-[12.5px]"
          icon={<Palette className="size-3.5" />}
          pending={sending.busy}
          pendingLabel="Sending…"
          title={route.setup.message}
          onClick={() => sending.run(async () => {
            await api.sendTeamSetup(m.agent_id, m.id);
            setSent(true);
          })}
        >
          Ask lofty for a Designer
        </ActionButton>
      )}
      <ErrorLine error={sending.error} />
    </div>
  );
}
