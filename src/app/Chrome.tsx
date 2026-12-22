// Window chrome: top bar, danger strip, navigation rail and status bar.
import { isTauri } from "../api";
import { formatRemaining } from "../components/useNow";
import { Icon } from "../components/Icon";
import { t, type MessageKey } from "../i18n";
import { groupPath, inheritedSsh, isReadOnly, isUnlocked } from "../safety/environment";
import { useActiveConnection, useApp, type Rail } from "../state/store";

export function TopBar() {
  const c = useActiveConnection();
  const { workspace, unlocks, theme, toggleTheme } = useApp();
  const ro = c ? isReadOnly(c, unlocks) : false;
  return (
    <header className="topbar">
      <div className="logo"><span className="mark"><Icon name="database" small /></span>{t("app.name")}</div>
      {c && (
        <button className="conn-chip">
          <span className="dot" />
          <span><span className="grp">{groupPath(workspace.groups, c.group)} /</span> {c.name} · {c.database}</span>
          <Icon name="expand_more" small />
        </button>
      )}
      <button className="search" onClick={() => useApp.getState().setPalette(true)}><Icon name="search" />{t("search.placeholder")}<kbd>⌘K</kbd></button>
      {c && (
        <span className="env-badge">
          {c.env === "prod" && <Icon name={ro ? "lock" : "lock_open"} small fill />}
          {t(`env.${c.env}` as MessageKey)}
          {c.env === "prod" && ` · ${t(ro ? "mode.readOnly" : "mode.unlocked")}`}
        </span>
      )}
      <button className="icon-btn" title={t("theme.toggle")} onClick={toggleTheme}>
        <Icon name={theme === "dark" ? "light_mode" : "dark_mode"} />
      </button>
    </header>
  );
}

export function DangerStrip() {
  const c = useActiveConnection();
  const { workspace, unlocks, lock, openDialog, showSnack } = useApp();
  if (!c || (c.env !== "prod" && c.env !== "staging")) return <div className="strip" />;
  const path = `${groupPath(workspace.groups, c.group)} / ${c.name}`;
  if (c.env === "staging") {
    return (
      <div className="strip">
        <Icon name="science" fill /><span><b>STAGING</b> · {path} · {t("strip.staging")}</span>
      </div>
    );
  }
  const unlocked = isUnlocked(c, unlocks);
  return (
    <div className="strip">
      <Icon name={unlocked ? "warning" : "shield_lock"} fill />
      <span><b>{t(unlocked ? "strip.prodUnlockedTitle" : "strip.prodTitle")}</b> · {path} · {t(unlocked ? "strip.prodUnlocked" : "strip.prod")}</span>
      <span className="sp" />
      {unlocked && <span className="countdown" aria-live="off">{formatRemaining((unlocks[c.id] ?? 0) - Date.now())}</span>}
      {unlocked
        ? <button onClick={() => { void lock(c.id).then(() => showSnack("lock", t("unlock.locked")), (e) => showSnack("error", e.message)); }}>
            <Icon name="lock" small /> {t("strip.lock")}</button>
        : <button onClick={() => openDialog({ kind: "unlock", connectionId: c.id })}><Icon name="lock_open" small /> {t("strip.unlock")}</button>}
    </div>
  );
}

const RAIL: { id: Rail; icon: string; label: MessageKey; planned?: boolean }[] = [
  { id: "explorer", icon: "account_tree", label: "rail.explorer" },
  { id: "saved", icon: "bookmark", label: "rail.saved" },
  { id: "history", icon: "history", label: "rail.history" },
  { id: "diagram", icon: "schema", label: "rail.diagram" },
  { id: "dashboards", icon: "dashboard", label: "rail.dashboards", planned: true },
  { id: "insights", icon: "monitoring", label: "rail.insights" },
];

export function NavRail() {
  const { rail, setRail } = useApp();
  const item = (r: (typeof RAIL)[number] | { id: Rail; icon: string; label: MessageKey; planned?: boolean }) => (
    <button key={r.id} className={`rail-item ${rail === r.id ? "on" : ""}`} onClick={() => setRail(r.id)}
      title={r.planned ? t("rail.planned") : undefined} style={r.planned ? { opacity: 0.55 } : undefined}>
      <span className="pill"><Icon name={r.icon} /></span>{t(r.label)}
    </button>
  );
  return (
    <nav className="rail">
      {RAIL.map(item)}
      <span className="grow" />
      {item({ id: "settings", icon: "settings", label: "rail.settings", planned: true })}
    </nav>
  );
}

export function StatusBar() {
  const c = useActiveConnection();
  const { workspace, unlocks, sessions } = useApp();
  const backend = t(isTauri() ? "status.backend.tauri" : "status.backend.mock");
  if (!c) return <footer className="status"><span>{backend}</span></footer>;
  const ro = isReadOnly(c, unlocks);
  const ssh = inheritedSsh(workspace.groups, c.group);
  // Only what the open session really uses: the group setting applies from the next connect.
  const tunnel = sessions[c.id]?.tunnel ?? null;
  return (
    <footer className="status">
      <span className="envs">{t(`env.${c.env}` as MessageKey)}</span>
      <span><Icon name={ro ? "lock" : isUnlocked(c, unlocks) ? "lock_open" : "edit"} />
        {ro ? t("status.readOnly") : isUnlocked(c, unlocks) ? t("status.unlocked") : t("mode.readWrite")}</span>
      <span><Icon name="folder" />{groupPath(workspace.groups, c.group)}</span>
      <span title={tunnel ? t("status.tunnelHelp", { bastion: tunnel }) : undefined}><Icon name="dns" />{c.proxy ? c.host : `${c.host}:${c.port}`}
        {c.proxy ? ` · ${t(`status.viaProxy.${c.proxy.kind}` as MessageKey)}` : tunnel ? ` · ${t("status.viaTunnel", { bastion: tunnel })}` : ssh ? ` · ${t("status.tunnelNext", { bastion: ssh })}` : ""}</span>
      <span><Icon name="person" />{c.user}</span>
      <span className="sp" />
      <span><Icon name="key" />{t("status.keychain")}</span>
      <span>{backend}</span>
    </footer>
  );
}
