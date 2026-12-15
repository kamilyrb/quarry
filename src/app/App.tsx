import { useEffect } from "react";
import { Icon } from "../components/Icon";
import { Explorer } from "../features/explorer/Explorer";
import { HistoryPanel } from "../features/history/HistoryPanel";
import { StructureView } from "../features/structure/StructureView";
import { DiagramView } from "../features/diagram/DiagramView";
import { DiagramPanel } from "../features/diagram/DiagramPanel";
import { HealthView } from "../features/health/HealthView";
import { InsightsPanel } from "../features/health/InsightsPanel";
import { SavedPanel } from "../features/saved/SavedPanel";
import { SaveQueryDialog } from "../features/saved/SaveQueryDialog";
import { OpenSavedDialog } from "../features/saved/OpenSavedDialog";
import { CommandPalette } from "../features/palette/CommandPalette";
import { t, type MessageKey } from "../i18n";
import { envColor, groupPath, inheritedSsh, isReadOnly, isUnlocked } from "../safety/environment";
import { useActiveConnection, useApp } from "../state/store";
import { Snackbar } from "../components/Snackbar";
import { ConnectionDialog } from "../features/connections/ConnectionDialog";
import { Console } from "../features/console/Console";
import { Tabs } from "../features/console/Tabs";
import { GroupDialog } from "../features/connections/GroupDialog";
import { UnlockDialog } from "../features/safety/UnlockDialog";
import { useNow } from "../components/useNow";
import { DangerStrip, NavRail, StatusBar, TopBar } from "./Chrome";

export default function App() {
  const load = useApp((s) => s.load);
  const c = useActiveConnection();
  const unlocks = useApp((s) => s.unlocks);
  const rail = useApp((s) => s.rail);
  // Re-render every second while any unlock runs, so the frame, badge and countdowns follow the clock.
  const now = useNow(Object.keys(unlocks).length > 0);
  useEffect(() => {
    // The backend is already read-only again at this point; drop the UI state and say so.
    const live = Object.entries(unlocks).filter(([, until]) => until > now);
    if (live.length === Object.keys(unlocks).length) return;
    useApp.setState({ unlocks: Object.fromEntries(live) });
    useApp.getState().showSnack("lock", t("unlock.expired"));
  }, [now, unlocks]);

  // A workspace that cannot be read (corrupt, or an engine this version does not know) must not look empty.
  useEffect(() => { load().catch((e: { message?: string }) => useApp.getState().showSnack("error", e.message ?? String(e))); }, [load]);
  const paletteOpen = useApp((s) => s.paletteOpen);
  useEffect(() => {
    // Capture phase, so the SQL editor does not see ⌘K first.
    const onKey = (e: KeyboardEvent) => {
      if ((e.metaKey || e.ctrlKey) && !e.altKey && !e.shiftKey && e.key.toLowerCase() === "k") {
        e.preventDefault();
        e.stopPropagation();
        const st = useApp.getState();
        if (!st.dialog) st.setPalette(!st.paletteOpen);
      }
    };
    window.addEventListener("keydown", onKey, true);
    return () => window.removeEventListener("keydown", onKey, true);
  }, []);
  useEffect(() => {
    document.documentElement.style.setProperty("--env", envColor(c?.env ?? "local"));
  }, [c?.env]);

  const cls = ["app", c ? `env-${c.env}` : "", c && isUnlocked(c, unlocks) ? "unlocked" : ""].join(" ");
  return (
    <div className={cls}>
      <TopBar />
      <DangerStrip />
      <div className="body" style={{ gridTemplateColumns: "72px 300px 1fr" }}>
        <NavRail />
        {rail === "history" ? <HistoryPanel /> : rail === "diagram" ? <DiagramPanel /> : rail === "insights" ? <InsightsPanel /> : rail === "saved" ? <SavedPanel /> : <Explorer />}
        <Main />
      </div>
      <StatusBar />
      <Dialogs />
      {paletteOpen && <CommandPalette />}
      <Snackbar />
    </div>
  );
}

function Main() {
  const { tabs, activeTabId, workspace } = useApp();
  const tab = tabs.find((x) => x.id === activeTabId);
  const connection = tab && workspace.connections.find((c) => c.id === tab.connectionId);
  if (!tab || !connection) {
    return <main className="main" style={{ gridTemplateRows: "1fr" }}><ConnectionOverview /></main>;
  }
  return (
    <main className="main">
      <Tabs />
      <div style={{ display: "grid", minHeight: 0, minWidth: 0 }}>
        {tab.kind === "structure" && tab.relation
          ? <StructureView key={tab.id} connection={connection} relation={tab.relation} />
          : tab.kind === "diagram" && tab.schema
            ? <DiagramView key={tab.id} connection={connection} schema={tab.schema} />
            : tab.kind === "health"
              ? <HealthView key={tab.id} connection={connection} />
            : <Console key={tab.id} tab={tab} connection={connection} />}
      </div>
    </main>
  );
}

function Dialogs() {
  const dialog = useApp((s) => s.dialog);
  const workspace = useApp((s) => s.workspace);
  if (dialog?.kind === "group") return <GroupDialog key={dialog.id ?? "new"} id={dialog.id} parent={dialog.parent} />;
  if (dialog?.kind === "connection") return <ConnectionDialog key={dialog.id ?? "new"} id={dialog.id} group={dialog.group} />;
  if (dialog?.kind === "save-query") return <SaveQueryDialog key={dialog.id ?? "new"} sql={dialog.sql} connectionId={dialog.connectionId} id={dialog.id} tabId={dialog.tabId} />;
  if (dialog?.kind === "open-saved") return <OpenSaved id={dialog.id} />;
  if (dialog?.kind === "unlock") {
    const c = workspace.connections.find((x) => x.id === dialog.connectionId);
    return c ? <UnlockDialog connection={c} /> : null;
  }
  return null;
}

function OpenSaved({ id }: { id: string }) {
  const saved = useApp((s) => s.saved);
  const q = saved?.status === "ready" ? saved.data.find((x) => x.id === id) : undefined;
  return q ? <OpenSavedDialog query={q} /> : null;
}

function ConnectionOverview() {
  const c = useActiveConnection();
  const { workspace, unlocks, openDialog } = useApp();
  if (!c) {
    return (
      <div className="empty">
        <div><Icon name="lan" /><b>{t("main.empty.title")}</b><br /><span style={{ fontSize: 12 }}>{t("main.empty.body")}</span></div>
      </div>
    );
  }
  const ro = isReadOnly(c, unlocks);
  const rows: [MessageKey, string][] = [
    ["main.conn.group", groupPath(workspace.groups, c.group)],
    ["main.conn.host", `${c.host}:${c.port}`],
    ["main.conn.database", c.database],
    ["main.conn.user", c.user],
    ["main.conn.mode", ro ? t("mode.readOnly") : t("mode.readWrite")],
    ["main.conn.ssh", inheritedSsh(workspace.groups, c.group) ?? "-"],
  ];
  return (
    <div className="struct">
      <div className="card" style={{ maxWidth: 640 }}>
        <h3><span className="env-dot" style={{ background: envColor(c.env), width: 12, height: 12 }} />{c.name}
          <span className="sp" /><span className="env-badge">{t(`env.${c.env}` as MessageKey)}</span>
          <button className="icon-btn" title={t("common.edit")} aria-label={t("common.edit")} onClick={() => openDialog({ kind: "connection", id: c.id, group: c.group })}><Icon name="tune" /></button></h3>
        <table className="grid"><tbody>
          {rows.map(([k, v]) => <tr key={k}><td style={{ fontFamily: "var(--font)", color: "var(--on-surface-var)" }}>{t(k)}</td><td>{v}</td></tr>)}
        </tbody></table>
      </div>
      <div className="hint" style={{ maxWidth: 640 }}><Icon name="construction" /><div>{t("main.conn.next")}</div></div>
    </div>
  );
}
