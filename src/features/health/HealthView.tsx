// Database health tab (ADR-0021): wraparound, table maintenance, running vacuums and what holds back
// vacuum. Read-only statistics; refreshed by hand or, if chosen, at most every 30 seconds.
import { useEffect, useMemo, useState } from "react";
import type { Connection, Health, TableHealth } from "../../api";
import { Icon } from "../../components/Icon";
import { t, type MessageKey } from "../../i18n";
import { envColor } from "../../safety/environment";
import { useApp } from "../../state/store";
import { compactCount } from "../explorer/SchemaTree";
import { ago, bytes, databaseFindings, duration, holderLevel, latest, percent, tableFindings, worst, wraparound, type Finding, type Level } from "./assess";

const REFRESH = [0, 30, 60, 300] as const;
const MAX_ROWS = 300;
const ICON: Record<Level, string> = { ok: "check_circle", info: "info", warn: "warning", crit: "error" };

export function HealthView({ connection }: { connection: Connection }) {
  const state = useApp((s) => s.health[connection.id]);
  const loadHealth = useApp((s) => s.loadHealth);
  const [every, setEvery] = useState<(typeof REFRESH)[number]>(0);
  const [, tick] = useState(0);
  useEffect(() => { if (!state) void loadHealth(connection.id); }, [state, connection.id, loadHealth]);
  useEffect(() => {
    if (!every) return;
    const id = setInterval(() => void loadHealth(connection.id, { background: true }), every * 1000);
    return () => clearInterval(id);
  }, [every, connection.id, loadHealth]);
  // Keep "updated N min ago" current.
  useEffect(() => { const id = setInterval(() => tick((n) => n + 1), 30_000); return () => clearInterval(id); }, []);

  const color = envColor(connection.env);
  return (
    <div className="v-health">
      <div className="toolbar">
        <Icon name="monitor_heart" style={{ color: "var(--on-surface-var)" }} />
        <b>{t("health.title")}</b>
        <span className="env-tag" style={{ color, borderColor: color }}>{t(`env.${connection.env}` as MessageKey)}</span>
        <span>{connection.name}{state?.status === "ready" ? ` · ${state.data.database.name}` : ""}</span>
        <span className="sp" />
        {state?.at && <span className="muted" style={{ fontSize: 12 }}>{t("health.updated", { when: ago(state.at / 1000, Date.now() / 1000) })}</span>}
        <label className="muted" style={{ fontSize: 12, display: "flex", alignItems: "center", gap: 6 }}>{t("health.auto")}
          <select className="sel" value={every} onChange={(e) => setEvery(Number(e.target.value) as (typeof REFRESH)[number])}>
            {REFRESH.map((s) => <option key={s} value={s}>{s ? (s < 60 ? `${s} s` : `${s / 60} min`) : t("health.autoOff")}</option>)}
          </select>
        </label>
        <button className="icon-btn" title={t("health.refresh")} aria-label={t("health.refresh")} disabled={state?.status === "loading" || state?.refreshing}
          onClick={() => void loadHealth(connection.id)}><Icon name="refresh" /></button>
      </div>
      {!state || state.status === "loading"
        ? <div className="empty"><div><Icon name="progress_activity" /> {t("schema.loading")}</div></div>
        : state.status === "error"
          ? <div className="empty"><div><Icon name="error" style={{ color: "var(--error)" }} /><b>{t("health.error")}</b><br /><span style={{ fontSize: 12 }}>{state.error.message}</span></div></div>
          : <Report connection={connection} health={state.data} />}
    </div>
  );
}

function Badge({ level, children }: { level: Level; children: React.ReactNode }) {
  return <span className={`hbadge ${level}`}><Icon name={ICON[level]} small fill />{children}</span>;
}

const findingText = (f: Finding) => t(`health.finding.${f.key}` as MessageKey, f.vars);

function Report({ connection, health }: { connection: Connection; health: Health }) {
  const { database: db } = health;
  const now = Date.now() / 1000;
  const assessed = useMemo(() => health.tables.map((tb) => {
    const findings = tableFindings(tb);
    return { tb, findings, level: worst(findings.map((f) => f.level)) };
  }), [health.tables]);
  const attention = assessed.filter((a) => a.level === "warn" || a.level === "crit");
  const dbFindings = databaseFindings(db);
  const xid = wraparound(db.xidAge, db.freezeMaxAge);
  const mxid = wraparound(db.mxidAge, db.multixactFreezeMaxAge);
  const disabled = health.tables.filter((x) => !x.autovacuumEnabled).length;
  // The oldest relation may be a system catalog, which pg_stat_user_tables does not list.
  const oldestListed = Math.max(0, ...health.tables.map((x) => x.xidAge));
  const unexplained = xid !== "ok" && oldestListed < db.xidAge * 0.9;

  return (
    <div className="struct">
      {!db.fullVisibility && <div className="hint" style={{ marginTop: 0 }}><Icon name="visibility_off" small /><div>{t("health.limited")}</div></div>}
      {db.inRecovery && <div className="hint" style={{ marginTop: 0 }}><Icon name="dns" small /><div>{t("health.replica")}</div></div>}
      <div className="hcards">
        <div className={`hcard ${xid}`}>
          <div className="hcard-t">{t("health.card.wraparound")}</div>
          <div className="hcard-v">{percent(db.xidAge)}%</div>
          <div className="hbar"><span style={{ width: `${Math.min(100, percent(db.xidAge))}%` }} /></div>
          <div className="hcard-s">{t("health.card.xidAge", { age: compactCount(db.xidAge), freeze: compactCount(db.freezeMaxAge) })}</div>
          {unexplained && <div className="hcard-s">{t("health.card.catalog")}</div>}
        </div>
        <div className={`hcard ${mxid}`}>
          <div className="hcard-t">{t("health.card.multixact")}</div>
          <div className="hcard-v">{percent(db.mxidAge)}%</div>
          <div className="hbar"><span style={{ width: `${Math.min(100, percent(db.mxidAge))}%` }} /></div>
          <div className="hcard-s">{t("health.card.mxidAge", { age: compactCount(db.mxidAge) })}</div>
        </div>
        <div className={`hcard ${!db.autovacuum ? "crit" : disabled ? "warn" : "ok"}`}>
          <div className="hcard-t">{t("health.card.autovacuum")}</div>
          <div className="hcard-v">{db.autovacuum ? t("health.on") : t("health.off")}</div>
          <div className="hcard-s">{disabled ? t("health.card.disabledTables", { count: disabled }) : t("health.card.allEnabled")}</div>
        </div>
        <div className={`hcard ${worst(attention.map((a) => a.level))}`}>
          <div className="hcard-t">{t("health.card.tables")}</div>
          <div className="hcard-v">{attention.length}<span className="muted" style={{ fontSize: 14 }}> / {health.tables.length}</span></div>
          <div className="hcard-s">{t("health.card.needAttention")}</div>
        </div>
        <div className="hcard info">
          <div className="hcard-t">{t("health.card.stats")}</div>
          <div className="hcard-v" style={{ fontSize: 18 }}>{ago(db.statsReset ?? db.serverStarted, now)}</div>
          <div className="hcard-s">{t("health.card.statsNote")}</div>
        </div>
      </div>
      {dbFindings.length > 0 && (
        <div className="hint" style={{ marginTop: 0 }}><Icon name="warning" small />
          <div>{dbFindings.map((f) => <div key={f.key}>{findingText(f)}</div>)}</div></div>
      )}

      {health.vacuums.length > 0 && (
        <div className="card"><h3><Icon name="cleaning_services" />{t("health.vacuums")}<span className="sp" /><span className="muted" style={{ fontWeight: 400 }}>{health.vacuums.length}</span></h3>
          <table className="grid"><thead><tr><th>{t("health.col.table")}</th><th>{t("health.col.phase")}</th><th>{t("health.col.progress")}</th><th>{t("health.col.kind")}</th><th>{t("health.col.running")}</th></tr></thead><tbody>
            {health.vacuums.map((v) => {
              const pct = v.heapBlocksTotal ? Math.round((v.heapBlocksScanned / v.heapBlocksTotal) * 100) : 0;
              return (
                <tr key={v.pid}><td><b>{v.table ?? "?"}</b></td><td>{v.phase}{v.indexPasses ? ` · ${t("health.indexPasses", { count: v.indexPasses })}` : ""}</td>
                  <td><div className="hbar inline"><span style={{ width: `${pct}%` }} /></div> {pct}%</td>
                  <td>{v.autovacuum ? "autovacuum" : "VACUUM"}</td><td>{duration(v.runningSeconds)}</td></tr>
              );
            })}
          </tbody></table></div>
      )}

      {health.xminHolders.length > 0 && (
        <div className="card"><h3><Icon name="hourglass_top" />{t("health.holders")}<span className="sp" /><span className="muted" style={{ fontWeight: 400, fontSize: 12 }}>{t("health.holdersNote")}</span></h3>
          <table className="grid"><thead><tr><th /><th>{t("health.col.what")}</th><th>{t("health.col.state")}</th><th>{t("health.col.who")}</th><th>{t("health.col.since")}</th><th>{t("health.col.xidAge")}</th></tr></thead><tbody>
            {health.xminHolders.map((h) => (
              <tr key={`${h.kind}:${h.id}`}>
                <td><Badge level={holderLevel(h, now, db.freezeMaxAge)}>{t(`health.holder.${h.kind}` as MessageKey)}</Badge></td>
                <td><b>{h.kind === "session" ? `pid ${h.id}` : h.id}</b></td><td>{h.state ?? "-"}</td>
                <td>{[h.user, h.application].filter(Boolean).join(" · ") || "-"}</td>
                <td>{h.since ? ago(h.since, now) : "-"}</td><td>{compactCount(h.age)}</td>
              </tr>
            ))}
          </tbody></table></div>
      )}

      <Tables connection={connection} rows={assessed} attentionCount={attention.length} now={now} />
    </div>
  );
}

type Sort = "status" | "name" | "rows" | "dead" | "mods" | "vacuum" | "analyze" | "xid";
type Row = { tb: TableHealth; findings: Finding[]; level: Level };

function Tables({ connection, rows, attentionCount, now }: { connection: Connection; rows: Row[]; attentionCount: number; now: number }) {
  const openStructure = useApp((s) => s.openStructure);
  const [onlyAttention, setOnlyAttention] = useState(attentionCount > 0);
  const [search, setSearch] = useState("");
  const [sort, setSort] = useState<{ by: Sort; desc: boolean }>({ by: "status", desc: true });
  const q = search.trim().toLowerCase();
  const key = (r: Row): number | string => {
    const tb = r.tb;
    switch (sort.by) {
      case "status": return ["ok", "info", "warn", "crit"].indexOf(r.level) * 1e12 + tb.deadRows;
      case "name": return `${tb.schema}.${tb.name}`;
      case "rows": return tb.estimatedRows;
      case "dead": return tb.deadRows;
      case "mods": return tb.modifiedSinceAnalyze;
      case "vacuum": return latest(tb.lastVacuum, tb.lastAutovacuum) ?? -1;
      case "analyze": return latest(tb.lastAnalyze, tb.lastAutoanalyze) ?? -1;
      case "xid": return tb.xidAge;
    }
  };
  const shown = rows
    .filter((r) => (!onlyAttention || r.level === "warn" || r.level === "crit") && (!q || `${r.tb.schema}.${r.tb.name}`.toLowerCase().includes(q)))
    .sort((a, b) => {
      const x = key(a), y = key(b);
      const c = typeof x === "string" ? x.localeCompare(y as string) : x - (y as number);
      return sort.desc ? -c : c;
    });
  const th = (by: Sort, label: MessageKey) => (
    <th onClick={() => setSort({ by, desc: sort.by === by ? !sort.desc : by !== "name" })}>
      {t(label)}{sort.by === by && <Icon name={sort.desc ? "arrow_downward" : "arrow_upward"} small />}
    </th>
  );
  return (
    <div className="card">
      <h3><Icon name="table" />{t("health.tables")}<span className="sp" />
        <button className={`chip ${onlyAttention ? "on" : ""}`} onClick={() => setOnlyAttention(true)}>{t("health.filter.attention", { count: attentionCount })}</button>
        <button className={`chip ${!onlyAttention ? "on" : ""}`} onClick={() => setOnlyAttention(false)}>{t("health.filter.all", { count: rows.length })}</button>
        <div className="field" style={{ margin: 0, height: 28, width: 180 }}><Icon name="search" small />
          <input value={search} onChange={(e) => setSearch(e.target.value)} placeholder={t("health.search")} aria-label={t("health.search")} /></div>
      </h3>
      {shown.length === 0
        ? <div className="muted" style={{ padding: 16 }}>{onlyAttention ? t("health.allGood") : t("health.noTables")}</div>
        : <table className="grid"><thead><tr>
            {th("status", "health.col.status")}{th("name", "health.col.table")}{th("rows", "health.col.rows")}{th("dead", "health.col.dead")}
            {th("mods", "health.col.mods")}{th("vacuum", "health.col.vacuum")}{th("analyze", "health.col.analyze")}{th("xid", "health.col.xidAge")}
          </tr></thead><tbody>
            {shown.slice(0, MAX_ROWS).map(({ tb, findings, level }) => {
              const total = tb.liveRows + tb.deadRows;
              return (
                <tr key={tb.oid} onDoubleClick={() => openStructure(connection.id, { oid: tb.oid, schema: tb.schema, name: tb.name })} title={t("health.rowHint")}>
                  <td className="wrap" style={{ minWidth: 160 }}>
                    {findings.length ? findings.map((f) => <Badge key={f.key} level={f.level}>{findingText(f)}</Badge>) : <Badge level="ok">{t("health.ok")}</Badge>}
                  </td>
                  <td><b>{tb.schema}.{tb.name}</b>{!tb.autovacuumEnabled && <span className="muted"> · {t("health.avOff")}</span>}</td>
                  <td className="num" title={bytes(tb.estimatedBytes)}>~{compactCount(Math.round(tb.estimatedRows))}</td>
                  <td className={`num ${level === "ok" ? "" : ""}`}>{compactCount(tb.deadRows)}{total ? ` (${Math.round((tb.deadRows / total) * 100)}%)` : ""}</td>
                  <td className="num">{compactCount(tb.modifiedSinceAnalyze)}</td>
                  <td title={t("health.counts", { manual: tb.vacuumCount, auto: tb.autovacuumCount })}>{ago(latest(tb.lastVacuum, tb.lastAutovacuum), now)}</td>
                  <td title={t("health.counts", { manual: tb.analyzeCount, auto: tb.autoanalyzeCount })}>{ago(latest(tb.lastAnalyze, tb.lastAutoanalyze), now)}</td>
                  <td className="num">{compactCount(tb.xidAge)}</td>
                </tr>
              );
            })}
          </tbody></table>}
      {shown.length > MAX_ROWS && <div className="muted" style={{ padding: "8px 16px", fontSize: 12 }}>{t("health.moreRows", { count: shown.length - MAX_ROWS })}</div>}
    </div>
  );
}
