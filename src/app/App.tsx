import { useEffect } from "react";
import { Icon } from "../components/Icon";
import { Explorer } from "../features/explorer/Explorer";
import { t, type MessageKey } from "../i18n";
import { envColor, groupPath, inheritedSsh, isReadOnly, isUnlocked } from "../safety/environment";
import { useActiveConnection, useApp } from "../state/store";
import { DangerStrip, NavRail, StatusBar, TopBar } from "./Chrome";

export default function App() {
  const load = useApp((s) => s.load);
  const c = useActiveConnection();
  const unlocks = useApp((s) => s.unlocks);

  useEffect(() => { void load(); }, [load]);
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
        <Explorer />
        <main className="main" style={{ gridTemplateRows: "1fr" }}>
          <ConnectionOverview />
        </main>
      </div>
      <StatusBar />
    </div>
  );
}

function ConnectionOverview() {
  const c = useActiveConnection();
  const { workspace, unlocks } = useApp();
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
          <span className="sp" /><span className="env-badge">{t(`env.${c.env}` as MessageKey)}</span></h3>
        <table className="grid"><tbody>
          {rows.map(([k, v]) => <tr key={k}><td style={{ fontFamily: "var(--font)", color: "var(--on-surface-var)" }}>{t(k)}</td><td>{v}</td></tr>)}
        </tbody></table>
      </div>
      <div className="hint" style={{ maxWidth: 640 }}><Icon name="construction" /><div>{t("main.conn.next")}</div></div>
    </div>
  );
}
