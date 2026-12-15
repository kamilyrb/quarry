// Insights rail: every connection; one opens its database health tab (ADR-0021).
import { ENVIRONMENTS } from "../../api";
import { Icon } from "../../components/Icon";
import { t, type MessageKey } from "../../i18n";
import { envColor, groupPath } from "../../safety/environment";
import { supports, useApp } from "../../state/store";

export function InsightsPanel() {
  const { workspace, openHealth, activeConnectionId, engines } = useApp();
  const ordered = ENVIRONMENTS.flatMap((e) => workspace.connections.filter((c) => c.env === e && supports(engines, c, "health")));
  return (
    <aside className="drawer">
      <div className="drawer-head">{t("health.panel.title")}</div>
      <div className="drawer-body">
        {!ordered.length && <div className="empty" style={{ height: "auto" }}>{t("diagram.noConnections")}</div>}
        {ordered.map((c) => {
          const color = envColor(c.env);
          return (
            <div key={c.id} className={`node ${activeConnectionId === c.id ? "sel" : ""}`} style={{ paddingLeft: 12 }} role="button" tabIndex={0}
              title={t("health.panel.open")} onClick={() => openHealth(c.id)} onKeyDown={(e) => { if (e.key === "Enter") openHealth(c.id); }}>
              <Icon name="monitor_heart" small className="gico" />
              <span className="env-dot" style={{ background: color }} />
              <span className="lbl"><b>{c.name}</b><span className="muted" style={{ fontWeight: 400 }}> {groupPath(workspace.groups, c.group)}</span></span>
              {c.env === "prod" && <Icon name="lock" small style={{ color: "var(--env-prod)" }} />}
              <span className="meta"><span className="env-tag" style={{ color, borderColor: color }}>{t(`env.${c.env}` as MessageKey)}</span></span>
            </div>
          );
        })}
        <div className="hint" style={{ margin: 12 }}><Icon name="info" small /><div>{t("health.panel.note")}</div></div>
      </div>
    </aside>
  );
}
