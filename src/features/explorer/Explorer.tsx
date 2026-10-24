import { useState } from "react";
import { ENVIRONMENTS, type Connection, type Group } from "../../api";
import { Icon } from "../../components/Icon";
import { t, type MessageKey } from "../../i18n";
import { connectionsInGroup, envColor, groupPath } from "../../safety/environment";
import { useApp } from "../../state/store";
import { SchemaBranch } from "./SchemaTree";

const pad = (depth: number) => ({ paddingLeft: 8 + depth * 14 });

export function Explorer() {
  const { workspace, treeMode, setTreeMode, envFilter, setEnvFilter, openDialog, activeConnectionId, loadSchema } = useApp();
  const [query, setQuery] = useState("");
  const q = query.trim().toLowerCase();
  const visible = (c: Connection) =>
    (envFilter === "all" || c.env === envFilter) && (!q || c.name.toLowerCase().includes(q) || c.host.toLowerCase().includes(q));
  const anyVisible = workspace.connections.some(visible);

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
      <div className="field"><Icon name="search" small />
        <input value={query} onChange={(e) => setQuery(e.target.value)} placeholder={t("explorer.search")} />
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
      <div className="drawer-body">
        {!anyVisible && <div className="empty" style={{ height: "auto" }}>{t("explorer.empty")}</div>}
        {treeMode === "groups"
          ? workspace.groups.filter((g) => !g.parent).map((g) => <GroupNode key={g.id} group={g} depth={0} visible={visible} forceOpen={!!q} />)
          : <EnvTree visible={visible} />}
      </div>
    </aside>
  );
}

function GroupNode({ group, depth, visible, forceOpen }: { group: Group; depth: number; visible: (c: Connection) => boolean; forceOpen: boolean }) {
  const { workspace, expanded, toggleExpanded, openDialog, envFilter } = useApp();
  const all = connectionsInGroup(workspace.groups, workspace.connections, group.id);
  // Empty groups stay visible (so a new group can be filled) unless a filter or search is active.
  const filtering = forceOpen || envFilter !== "all";
  if (!all.some(visible) && (all.length > 0 || filtering)) return null;
  const key = `g:${group.id}`;
  const open = forceOpen || expanded[key];
  const envs = ENVIRONMENTS.filter((e) => all.some((c) => c.env === e));
  return (
    <>
      <div className="node group" style={pad(depth)} onClick={() => toggleExpanded(key)}>
        <span className="tw ms">{open ? "expand_more" : "chevron_right"}</span>
        <Icon name={open ? "folder_open" : group.icon} fill className="gico" />
        <span className="lbl">{group.name}</span>
        <span className="meta hide-hover">{envs.map((e) => <span key={e} className="env-dot" style={{ background: envColor(e) }} />)}<span style={{ marginLeft: 4 }}>{all.length}</span></span>
        <span className="acts" onClick={(e) => e.stopPropagation()}>
          <button className="icon-btn" title={t("explorer.group.addConnection")} aria-label={t("explorer.group.addConnection")}
            onClick={() => openDialog({ kind: "connection", id: null, group: group.id })}><Icon name="add_link" /></button>
          <button className="icon-btn" title={t("explorer.group.settings")} aria-label={t("explorer.group.settings")}
            onClick={() => openDialog({ kind: "group", id: group.id, parent: group.parent })}><Icon name="tune" /></button>
        </span>
      </div>
      {open && (
        <>
          {workspace.groups.filter((s) => s.parent === group.id).map((s) => <GroupNode key={s.id} group={s} depth={depth + 1} visible={visible} forceOpen={forceOpen} />)}
          {workspace.connections.filter((c) => c.group === group.id && visible(c)).map((c) => <ConnectionNode key={c.id} conn={c} depth={depth + 1} />)}
        </>
      )}
    </>
  );
}

function EnvTree({ visible }: { visible: (c: Connection) => boolean }) {
  const { workspace, expanded, toggleExpanded } = useApp();
  return (
    <>
      {ENVIRONMENTS.map((e) => {
        const list = workspace.connections.filter((c) => c.env === e && visible(c));
        if (!list.length) return null;
        // Environment sections start open, so the stored flag tracks "collapsed".
        const key = `e-collapsed:${e}`, open = !expanded[key];
        return (
          <div key={e}>
            <div className="node envhead" style={pad(0)} onClick={() => toggleExpanded(key)}>
              <span className="tw ms">{open ? "expand_more" : "chevron_right"}</span>
              <span className="env-dot" style={{ background: envColor(e) }} />
              <span className="lbl" style={{ color: envColor(e) }}>{t(`env.${e}` as MessageKey)}</span>
              <span className="meta">{list.length}</span>
            </div>
            {open && list.map((c) => <ConnectionNode key={c.id} conn={c} depth={1} showPath />)}
          </div>
        );
      })}
    </>
  );
}

function ConnectionNode({ conn, depth, showPath }: { conn: Connection; depth: number; showPath?: boolean }) {
  const { workspace, activeConnectionId, selectConnection, expanded, toggleExpanded } = useApp();
  const color = envColor(conn.env);
  const key = `c:${conn.id}`;
  const open = !!expanded[key];
  return (
    <>
    <div className={`node ${activeConnectionId === conn.id ? "sel" : ""}`} style={pad(depth)} onClick={() => selectConnection(conn.id)}
      role="treeitem" aria-expanded={open}>
      <button className="tw ms twisty" aria-label={t(open ? "schema.collapse" : "schema.expand")}
        onClick={(e) => { e.stopPropagation(); toggleExpanded(key); }}>{open ? "expand_more" : "chevron_right"}</button>
      <span className="env-dot" style={{ background: color }} />
      <span className="lbl"><b>{conn.name}</b>{showPath && <span style={{ color: "var(--on-surface-var)", fontWeight: 400 }}> {groupPath(workspace.groups, conn.group)}</span>}</span>
      {conn.env === "prod" && <Icon name="lock" small style={{ color: "var(--env-prod)" }} />}
      <span className="meta"><span className="env-tag" style={{ color, borderColor: color }}>{t(`env.${conn.env}` as MessageKey)}</span></span>
    </div>
    {open && <SchemaBranch connectionId={conn.id} depth={depth + 1} />}
    </>
  );
}
