// Diagram rail: every connection, and below an opened one its schemas; a schema opens its ER diagram
// (ADR-0020). Opening a connection here loads its schema list, like expanding it in the explorer.
import { useEffect, useState } from "react";
import { ENVIRONMENTS, type Connection } from "../../api";
import { Icon } from "../../components/Icon";
import { t, type MessageKey } from "../../i18n";
import { envColor, groupPath } from "../../safety/environment";
import { supports, useApp } from "../../state/store";

export function DiagramPanel() {
  const { workspace, activeConnectionId, engines } = useApp();
  const [open, setOpen] = useState<Record<string, boolean>>(() => (activeConnectionId ? { [activeConnectionId]: true } : {}));
  const ordered = ENVIRONMENTS.flatMap((e) => workspace.connections.filter((c) => c.env === e && supports(engines, c, "diagram")));
  return (
    <aside className="drawer">
      <div className="drawer-head">{t("diagram.title")}</div>
      <div className="drawer-body">
        {!ordered.length && <div className="empty" style={{ height: "auto" }}>{t("diagram.noConnections")}</div>}
        {ordered.map((c) => (
          <ConnectionSchemas key={c.id} conn={c} open={!!open[c.id]} toggle={() => setOpen({ ...open, [c.id]: !open[c.id] })} />
        ))}
        <div className="hint" style={{ margin: 12 }}><Icon name="info" small /><div>{t("diagram.panelNote")}</div></div>
      </div>
    </aside>
  );
}

function ConnectionSchemas({ conn: c, open, toggle }: { conn: Connection; open: boolean; toggle: () => void }) {
  const { workspace, loadSchema, openDiagram } = useApp();
  const schema = useApp((s) => s.schemas[c.id]);
  useEffect(() => { if (open) void loadSchema(c.id); }, [open, c.id, loadSchema]);
  const color = envColor(c.env);
  return (
    <>
      <div className="node" style={{ paddingLeft: 8 }} role="treeitem" aria-expanded={open} onClick={toggle}>
        <span className="tw ms">{open ? "expand_more" : "chevron_right"}</span>
        <span className="env-dot" style={{ background: color }} />
        <span className="lbl"><b>{c.name}</b><span className="muted" style={{ fontWeight: 400 }}> {groupPath(workspace.groups, c.group)}</span></span>
        {c.env === "prod" && <Icon name="lock" small style={{ color: "var(--env-prod)" }} />}
        <span className="meta"><span className="env-tag" style={{ color, borderColor: color }}>{t(`env.${c.env}` as MessageKey)}</span></span>
      </div>
      {open && (!schema || schema.status === "loading") && <div className="node muted-node" style={{ paddingLeft: 30 }}>{t("schema.loading")}</div>}
      {open && schema?.status === "error" && (
        <div className="node muted-node" style={{ paddingLeft: 30 }} title={schema.error.message}>
          <Icon name="error" small style={{ color: "var(--error)" }} /><span className="lbl">{t("schema.error")}</span>
          <button className="icon-btn" aria-label={t("schema.retry")} title={t("schema.retry")}
            onClick={() => void loadSchema(c.id, true)}><Icon name="refresh" small /></button>
        </div>
      )}
      {open && schema?.status === "ready" && schema.data.schemas.map((name) => {
        const tables = schema.data.relations.filter((r) => r.schema === name && r.kind !== "sequence").length;
        return (
          <div key={name} className="node env-gutter" role="button" tabIndex={0} title={t("diagram.open")}
            style={{ paddingLeft: 30, "--row-env": color } as React.CSSProperties}
            onClick={() => openDiagram(c.id, name)} onKeyDown={(e) => { if (e.key === "Enter") openDiagram(c.id, name); }}>
            <Icon name="account_tree" small className="gico" /><span className="lbl">{name}</span>
            <span className="meta">{tables}</span>
          </div>
        );
      })}
    </>
  );
}
