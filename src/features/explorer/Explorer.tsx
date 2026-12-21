import { useVirtualizer } from "@tanstack/react-virtual";
import { useEffect, useMemo, useRef, useState } from "react";
import { ENVIRONMENTS } from "../../api";
import { Icon } from "../../components/Icon";
import { t, type MessageKey } from "../../i18n";
import { envColor, groupPath } from "../../safety/environment";
import { useApp } from "../../state/store";
import { ago, MCP_LIVE_MS, useAiActivity, useAiActivityPolling } from "../ask/activity";
import { useNow } from "../../components/useNow";
import { buildRows, type Row } from "./rows";
import { CategoryRow, ColumnRow, FunctionRow, pad, RelationRow, SchemaRow, StatusRow } from "./SchemaTree";

/** Row heights in px; groups and environment headers carry a 4–6px top margin. */
const HEIGHT: Partial<Record<Row["kind"], number>> = { group: 36, envhead: 36 };
const ROW = 28;

export function Explorer() {
  const { workspace, treeMode, setTreeMode, envFilter, setEnvFilter, openDialog, activeConnectionId, loadSchema, loadColumns, expanded, schemas, columns } = useApp();
  const [query, setQuery] = useState("");
  useAiActivityPolling();
  const rows = useMemo(
    () => buildRows({ workspace, treeMode, envFilter, expanded, query, schemas, columns }),
    [workspace, treeMode, envFilter, expanded, query, schemas, columns],
  );
  // Open branches load what they show; both loaders skip work already done or in flight.
  useEffect(() => {
    for (const r of rows) {
      if (r.kind !== "status" || r.status !== "loading") continue;
      if (r.relation === undefined) void loadSchema(r.connectionId);
      else void loadColumns(r.connectionId, r.relation);
    }
  }, [rows, loadSchema, loadColumns]);

  const scroller = useRef<HTMLDivElement>(null);
  const virtualizer = useVirtualizer({
    count: rows.length,
    getScrollElement: () => scroller.current,
    estimateSize: (i) => HEIGHT[rows[i].kind] ?? ROW,
    getItemKey: (i) => rows[i].key,
    overscan: 12,
  });
  const searchesObjects = query.trim() !== "" && Object.values(schemas).some((s) => s.status === "ready");

  return (
    <aside className="drawer">
      <div className="drawer-head">{t("explorer.title")}<span className="sp" />
        <button className="icon-btn" title={t("explorer.newGroup")} aria-label={t("explorer.newGroup")}
          onClick={() => openDialog({ kind: "group", id: null, parent: null })}><Icon name="create_new_folder" /></button>
        <button className="icon-btn" title={t("explorer.newConnection")} aria-label={t("explorer.newConnection")}
          onClick={() => openDialog({ kind: "connection", id: null, group: null })}><Icon name="add_link" /></button>
        <button className="icon-btn" title={t("schema.refresh")} aria-label={t("schema.refresh")} disabled={!activeConnectionId}
          onClick={() => activeConnectionId && void loadSchema(activeConnectionId, true)}><Icon name="refresh" /></button>
      </div>
      <div className="field" title={t("explorer.searchNote")}><Icon name="search" small />
        <input value={query} onChange={(e) => setQuery(e.target.value)} placeholder={t("explorer.search")} aria-label={t("explorer.search")} />
        {query && <button className="icon-btn" style={{ width: 24, height: 24 }} aria-label={t("common.clear")} title={t("common.clear")}
          onClick={() => setQuery("")}><Icon name="close" small /></button>}
      </div>
      <div className="filters">
        <div className="seg">
          <button className={treeMode === "groups" ? "on" : ""} onClick={() => setTreeMode("groups")}><Icon name="folder" />{t("explorer.mode.groups")}</button>
          <button className={treeMode === "env" ? "on" : ""} onClick={() => setTreeMode("env")}><Icon name="layers" />{t("explorer.mode.env")}</button>
        </div>
      </div>
      <div className="filters">
        <button className={`chip ${envFilter === "all" ? "on" : ""}`} onClick={() => setEnvFilter("all")}>{t("explorer.filter.all")}</button>
        {ENVIRONMENTS.map((e) => (
          <button key={e} className={`chip ${envFilter === e ? "on" : ""}`} onClick={() => setEnvFilter(e)}>
            <span className="env-dot" style={{ background: envColor(e) }} />{e}
          </button>
        ))}
      </div>
      <div className="drawer-body" ref={scroller} role="tree">
        {rows.length === 0 && <div className="empty" style={{ height: "auto" }}>{t("explorer.empty")}</div>}
        {query.trim() && !searchesObjects && rows.length > 0 && <div className="muted" style={{ padding: "0 16px 6px", fontSize: 11 }}>{t("explorer.searchNote")}</div>}
        <div style={{ height: virtualizer.getTotalSize(), position: "relative" }}>
          {virtualizer.getVirtualItems().map((v) => (
            <div key={v.key} className={rows[v.index].env ? "env-gutter" : undefined}
              style={{ position: "absolute", top: 0, left: 0, right: 0, height: v.size, transform: `translateY(${v.start}px)`,
                "--row-env": rows[v.index].env ? envColor(rows[v.index].env!) : undefined } as React.CSSProperties}>
              <TreeRow row={rows[v.index]} />
            </div>
          ))}
        </div>
      </div>
    </aside>
  );
}

function TreeRow({ row }: { row: Row }) {
  switch (row.kind) {
    case "group": return <GroupRow row={row} />;
    case "envhead": return <EnvRow row={row} />;
    case "connection": return <ConnectionRow row={row} />;
    case "status": return <StatusRow row={row} />;
    case "schema": return <SchemaRow row={row} />;
    case "category": return <CategoryRow row={row} />;
    case "relation": return <RelationRow row={row} />;
    case "column": return <ColumnRow column={row.column} depth={row.depth} />;
    case "function": return <FunctionRow fn={row.fn} depth={row.depth} />;
  }
}

function GroupRow({ row }: { row: Extract<Row, { kind: "group" }> }) {
  const { toggleExpanded, openDialog } = useApp();
  const { group } = row;
  return (
    <div className="node group" style={pad(row.depth)} onClick={() => toggleExpanded(row.key)} role="treeitem" aria-expanded={row.open}>
      <span className="tw ms">{row.open ? "expand_more" : "chevron_right"}</span>
      <Icon name={row.open ? "folder_open" : group.icon} fill className="gico" />
      <span className="lbl">{group.name}</span>
      <span className="meta hide-hover">{row.envs.map((e) => <span key={e} className="env-dot" style={{ background: envColor(e) }} />)}<span style={{ marginLeft: 4 }}>{row.count}</span></span>
      <span className="acts" onClick={(e) => e.stopPropagation()}>
        <button className="icon-btn" title={t("explorer.group.addConnection")} aria-label={t("explorer.group.addConnection")}
          onClick={() => openDialog({ kind: "connection", id: null, group: group.id })}><Icon name="add_link" /></button>
        <button className="icon-btn" title={t("explorer.group.settings")} aria-label={t("explorer.group.settings")}
          onClick={() => openDialog({ kind: "group", id: group.id, parent: group.parent })}><Icon name="tune" /></button>
      </span>
    </div>
  );
}

function EnvRow({ row }: { row: Extract<Row, { kind: "envhead" }> }) {
  const toggleExpanded = useApp((s) => s.toggleExpanded);
  return (
    <div className="node envhead" style={pad(row.depth)} onClick={() => toggleExpanded(row.key)} role="treeitem" aria-expanded={row.open}>
      <span className="tw ms">{row.open ? "expand_more" : "chevron_right"}</span>
      <span className="env-dot" style={{ background: envColor(row.env) }} />
      <span className="lbl" style={{ color: envColor(row.env) }}>{t(`env.${row.env}` as MessageKey)}</span>
      <span className="meta">{row.count}</span>
    </div>
  );
}

function ConnectionRow({ row }: { row: Extract<Row, { kind: "connection" }> }) {
  const { workspace, activeConnectionId, selectConnection, toggleExpanded } = useApp();
  const { conn } = row;
  const color = envColor(conn.env);
  const level = conn.aiAccess ?? "off";
  const activity = useAiActivity((s) => s.byId[conn.id]);
  const now = useNow(level !== "off" && !!activity?.lastMcp);
  // With AI access off nothing is shown, whatever History says about earlier days.
  const mcp = level !== "off" && activity?.lastMcp ? ago(activity.lastMcp, now) : null;
  const asking = level !== "off" && !!activity?.asking;
  const live = asking || (!!mcp && now - new Date(activity!.lastMcp!).getTime() < MCP_LIVE_MS);
  const aiTitle = [
    t("explorer.ai.level", { level: t(`conn.ai.${level}` as MessageKey) }),
    asking ? t("explorer.ai.asking") : null,
    mcp ? t("explorer.ai.mcp", { when: mcp }) : null,
  ].filter(Boolean).join(" · ");
  return (
    <div className={`node ${activeConnectionId === conn.id ? "sel" : ""}`} style={pad(row.depth)} onClick={() => selectConnection(conn.id)}
      role="treeitem" aria-expanded={row.open}>
      <button className="tw ms twisty" aria-label={t(row.open ? "schema.collapse" : "schema.expand")}
        onClick={(e) => { e.stopPropagation(); toggleExpanded(row.key); }}>{row.open ? "expand_more" : "chevron_right"}</button>
      <span className="env-dot" style={{ background: color }} />
      <span className="lbl"><b>{conn.name}</b>{row.showPath && <span style={{ color: "var(--on-surface-var)", fontWeight: 400 }}> {groupPath(workspace.groups, conn.group)}</span>}</span>
      {conn.env === "prod" && <Icon name="lock" small style={{ color: "var(--env-prod)" }} />}
      {level !== "off" && <span className={`ai-mark ${live ? "live" : ""}`} title={aiTitle} aria-label={aiTitle} role="img">
        <Icon name="smart_toy" small />{asking ? t("explorer.ai.tag.ask") : live ? t("explorer.ai.tag.mcp") : null}</span>}
      <span className="meta"><span className="env-tag" style={{ color, borderColor: color }}>{t(`env.${conn.env}` as MessageKey)}</span></span>
    </div>
  );
}
