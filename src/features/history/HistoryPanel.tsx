// History rail: the local query history (ADR-0018) and a read-only view of the audit log (ADR-0016).
import { useCallback, useEffect, useState } from "react";
import { api, type ApiError, type AuditLine, type HistoryEntry } from "../../api";
import { Icon } from "../../components/Icon";
import { t, type MessageKey } from "../../i18n";
import { envColor } from "../../safety/environment";
import { useApp } from "../../state/store";
import { auditIcon, entryStatus, formatWhen } from "./format";

type View = "queries" | "audit";
const PAGE = 200;

export function HistoryPanel() {
  const [view, setView] = useState<View>("queries");
  return (
    <aside className="drawer">
      <div className="drawer-head">{t("history.title")}<span className="sp" />
        <div className="seg">
          <button className={view === "queries" ? "on" : ""} onClick={() => setView("queries")}><Icon name="history" />{t("history.queries")}</button>
          <button className={view === "audit" ? "on" : ""} onClick={() => setView("audit")}><Icon name="policy" />{t("history.audit")}</button>
        </div>
      </div>
      {view === "queries" ? <Queries /> : <Audit />}
    </aside>
  );
}

function Queries() {
  const { activeConnectionId, workspace, openConsole, showSnack } = useApp();
  // Every finished run changes `runs`; reload then so the newest statement shows up.
  const runs = useApp((s) => s.runs);
  const [search, setSearch] = useState("");
  const [onlyActive, setOnlyActive] = useState(false);
  const [entries, setEntries] = useState<HistoryEntry[] | null>(null);
  const [more, setMore] = useState(false);
  const [error, setError] = useState<ApiError | null>(null);
  const [confirmClear, setConfirmClear] = useState(false);
  const connectionId = onlyActive ? activeConnectionId ?? undefined : undefined;

  const load = useCallback(async (before?: number) => {
    try {
      const page = await api.listHistory({ search, connectionId, before, limit: PAGE });
      setEntries((prev) => (before && prev ? [...prev, ...page] : page));
      setMore(page.length === PAGE);
      setError(null);
    } catch (e) {
      setError(e as ApiError);
    }
  }, [search, connectionId]);

  useEffect(() => {
    const id = setTimeout(() => void load(), 150);
    return () => clearTimeout(id);
  }, [load, runs]);

  const open = (e: HistoryEntry) => {
    if (e.sql === null) return;
    if (!workspace.connections.some((c) => c.id === e.connectionId)) {
      showSnack("link_off", t("history.connectionGone"));
      return;
    }
    openConsole(e.connectionId, { sql: `${e.sql};` });
    if (e.masked) showSnack("visibility_off", t("history.openedMasked"));
  };

  const clear = async () => {
    setConfirmClear(false);
    try {
      await api.clearHistory();
      setEntries([]);
      setMore(false);
      showSnack("delete_sweep", t("history.cleared"));
    } catch (e) {
      showSnack("error", (e as ApiError).message);
    }
  };

  return (
    <>
      <div className="field"><Icon name="search" small />
        <input value={search} onChange={(e) => setSearch(e.target.value)} placeholder={t("history.search")} aria-label={t("history.search")} />
      </div>
      <div className="filters">
        <button className={`chip ${onlyActive ? "on" : ""}`} disabled={!activeConnectionId} onClick={() => setOnlyActive(!onlyActive)}>
          <Icon name="filter_list" />{t("history.onlyActive")}</button>
        <span style={{ flex: 1 }} />
        {confirmClear
          ? <>
              <button className="chip" onClick={() => setConfirmClear(false)}>{t("common.cancel")}</button>
              <button className="chip danger" onClick={() => void clear()}><Icon name="delete_sweep" />{t("history.clearConfirm")}</button>
            </>
          : <button className="chip" disabled={!entries?.length} onClick={() => setConfirmClear(true)}><Icon name="delete_sweep" />{t("history.clear")}</button>}
      </div>
      <div className="drawer-body">
        {error && <div className="empty" style={{ height: "auto" }}>{error.message}</div>}
        {entries?.length === 0 && !error && <div className="empty" style={{ height: "auto" }}>{t(search ? "history.noMatch" : "history.empty")}</div>}
        {entries?.map((e) => {
          const gone = !workspace.connections.some((c) => c.id === e.connectionId);
          const status = entryStatus(e);
          return (
            <div key={e.id} className={`li ${e.sql === null ? "withheld" : ""}`} role="button" tabIndex={0}
              title={e.error ?? (e.sql === null ? t("history.withheldHelp") : t("history.open"))}
              onClick={() => open(e)} onKeyDown={(k) => { if (k.key === "Enter") open(e); }}>
              <span className="env-dot" style={{ background: envColor(e.env), marginTop: 5 }} />
              <span className="t">{formatWhen(e.at)} · {e.connectionName}{gone ? ` (${t("history.deleted")})` : ""}
                {" "}<span className="env-tag" style={{ color: envColor(e.env), borderColor: envColor(e.env) }}>{t(`env.${e.env}` as MessageKey)}</span>
                {e.runs > 1 && <> · ×{e.runs}</>}
                {e.source === "mcp" && <> · <span className="env-tag" title={t("history.mcpHelp")}>{t("history.mcp")}</span></>}
                {e.source === "ask" && <> · <span className="env-tag" title={t("history.askHelp")}>{t("history.ask")}</span></>}
                {e.masked && <Icon name="visibility_off" small style={{ marginLeft: 4, verticalAlign: -3 }} />}</span>
              <span className={`r ${e.outcome === "ok" ? "" : "blocked"}`}>{status}</span>
              <code>{e.sql ?? t("history.withheld")}</code>
            </div>
          );
        })}
        {more && <div style={{ padding: 12, textAlign: "center" }}>
          <button className="chip" onClick={() => void load(entries?.[entries.length - 1]?.id)}>{t("history.more")}</button></div>}
        <div className="hint" style={{ margin: 12 }}><Icon name="info" small /><div>{t("history.maskNote")}</div></div>
      </div>
    </>
  );
}

function Audit() {
  const runs = useApp((s) => s.runs);
  const unlocks = useApp((s) => s.unlocks);
  const [lines, setLines] = useState<AuditLine[] | null>(null);
  const [error, setError] = useState<ApiError | null>(null);
  useEffect(() => {
    api.readAuditLog().then((l) => { setLines(l); setError(null); }, (e) => setError(e as ApiError));
  }, [runs, unlocks]);

  return (
    <div className="drawer-body">
      <div className="hint" style={{ margin: "4px 12px 8px" }}><Icon name="policy" small /><div>{t("audit.note")}</div></div>
      {error && <div className="empty" style={{ height: "auto" }}>{error.message}</div>}
      {lines?.length === 0 && <div className="empty" style={{ height: "auto" }}>{t("audit.empty")}</div>}
      {lines?.map((l, i) => {
        if (l.event === "unreadable") {
          return <div key={i} className="li audit"><Icon name="error" small /><span className="t">{t("audit.unreadable")}</span></div>;
        }
        let detail: string | null = null;
        let bad = false;
        if (l.event === "unlock") detail = `${t("audit.minutes", { minutes: l.minutes })} · ${l.reason}`;
        if (l.event === "write") detail = l.statement + (l.redacted ? ` (${t("audit.redacted")})` : "") + (l.truncated ? " …" : "");
        if (l.event === "ai-access") detail = `${l.from} → ${l.to}`;
        if (l.event === "ai-provider") detail = `${l.from ?? t("audit.noProvider")} → ${l.to}`;
        if (l.event === "ai-provider-confirmed") detail = l.provider;
        if (l.event === "write-result") {
          bad = l.outcome !== "committed";
          detail = l.outcome === "committed"
            ? t("audit.committed", { count: l.rows_affected ?? 0 })
            : `${t(`audit.outcome.${l.outcome}` as MessageKey)}${l.error ? `: ${l.error}` : ""}`;
        }
        return (
          <div key={i} className="li audit" title={`${l.user}@${l.host}:${l.port}/${l.database}`}>
            <Icon name={auditIcon[l.event]} small style={{ color: bad ? "var(--error)" : envColor(l.env) }} />
            <span className="t">{formatWhen(l.at)} · {l.connection} · <b>{t(`audit.event.${l.event}` as MessageKey)}</b></span>
            <span className="r">{l.database}</span>
            {detail && <code className={bad ? "blocked" : ""} style={{ whiteSpace: l.event === "write" ? "pre-wrap" : undefined }}>{detail}</code>}
          </div>
        );
      })}
    </div>
  );
}
