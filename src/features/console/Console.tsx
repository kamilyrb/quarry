// SQL console (ADR-0013). Runs exactly one statement (the one under the cursor, or the selection).
// The backend enforces every safety rule; this view blocks early, asks for confirmations and explains.
import { useRef, useState } from "react";
import { api, type ApiError, type Connection, type SessionInfo, type Statement } from "../../api";
import { Dialog } from "../../components/Dialog";
import { Icon } from "../../components/Icon";
import { t, type MessageKey } from "../../i18n";
import { opensReadOnly } from "../../safety/connection";
import { envColor } from "../../safety/environment";
import { emptyRun, useApp, type ConsoleTab } from "../../state/store";
import { ResultGrid } from "./ResultGrid";
import { SqlEditor, type SqlEditorHandle } from "./SqlEditor";
import {
  blockReason, byteToUtf16, confirmReasons, errorOffset, statementAt, toEditor, type ConfirmReason, type EditorStatement,
} from "./statements";

interface Pending {
  statement: EditorStatement;
  text: string;
  range: { from: number; to: number };
  reasons: ConfirmReason[];
}

export function Console({ tab, connection }: { tab: ConsoleTab; connection: Connection }) {
  const { setTabSql, updateRun, openDialog } = useApp();
  const run = useApp((s) => s.runs[tab.id]) ?? emptyRun;
  const session = useApp((s) => s.sessions[connection.id]) as SessionInfo | undefined;
  const editor = useRef<SqlEditorHandle>(null);
  const [panel, setPanel] = useState<"results" | "messages">("results");
  const [pending, setPending] = useState<Pending | null>(null);
  /** Guards against a second ⌘↵ while the first is still being classified. */
  const preparing = useRef(false);
  const mode = session?.mode ?? (opensReadOnly(connection) ? "read-only" : "read-write");

  const mark = (range: { from: number; to: number } | null) => {
    editor.current?.mark(range);
    updateRun(tab.id, { mark: range });
  };

  const start = async () => {
    const view = editor.current?.view();
    if (!view || preparing.current || pending || useApp.getState().runs[tab.id]?.running) return;
    preparing.current = true;
    try {
      await prepare(view);
    } finally {
      preparing.current = false;
    }
  };

  const prepare = async (view: NonNullable<ReturnType<SqlEditorHandle["view"]>>) => {
    const doc = view.state.doc.toString();
    const sel = view.state.selection.main;
    const [text, offset] = sel.empty ? [doc, 0] : [doc.slice(sel.from, sel.to), sel.from];
    let stmts: EditorStatement[];
    try {
      stmts = toEditor(text, await api.classifySql(text));
    } catch (e) {
      fail(e as ApiError, null, "");
      return;
    }
    // What gets confirmed and sent is cut from `text`, the exact string that was classified. If the
    // editor changed meanwhile, the offsets may no longer match what the user sees: start over.
    if (view.state.doc.toString() !== doc) {
      fail({ code: "invalid", message: t("console.changed") }, null, "");
      return;
    }
    const target = sel.empty ? statementAt(text, stmts, sel.head) : stmts.length === 1 ? stmts[0] : null;
    if (!target) {
      const error: ApiError = !sel.empty && stmts.length > 1
        ? { code: "multiple_statements", message: t("console.multiple") }
        : stmts.length
          ? { code: "empty_query", message: t("console.noStatementAtCursor") }
          : { code: "empty_query", message: t("console.empty") };
      fail(error, null, "");
      return;
    }
    const range = { from: offset + target.from, to: offset + target.to };
    const stmtText = text.slice(target.from, target.to);

    if (blockReason(target, mode)) {
      mark(range);
      setPanel("results");
      updateRun(tab.id, { result: null, error: null, blocked: { kind: target.kind } },
        { level: "err", text: `BLOCKED [${connection.name}] ${stmtText.slice(0, 80)}` });
      return;
    }
    const reasons = confirmReasons(target, connection.env);
    if (reasons.length) setPending({ statement: target, text: stmtText, range, reasons });
    else void execute(stmtText, range);
  };

  const ensureSession = async (fresh: boolean) => {
    const current = useApp.getState().sessions[connection.id];
    if (current && !fresh) return current;
    const info = await api.connect(connection.id);
    useApp.getState().setSession(connection.id, info);
    return info;
  };

  const execute = async (stmtText: string, range: { from: number; to: number }) => {
    mark(null);
    setPanel("results");
    updateRun(tab.id, { running: true, error: null, blocked: null });
    try {
      await ensureSession(false);
      let result;
      try {
        result = await api.executeQuery(connection.id, stmtText);
      } catch (e) {
        // The session was closed (e.g. the connection was edited); the statement did not run.
        if ((e as ApiError).code !== "not_connected") throw e;
        await ensureSession(true);
        result = await api.executeQuery(connection.id, stmtText);
      }
      const what = result.columns.length
        ? t("console.rows", { count: result.rows.length, more: result.truncated ? "+" : "" })
        : t("console.affected", { count: result.rowsAffected ?? 0 });
      updateRun(tab.id, { running: false, result, error: null }, { level: "ok", text: `${what} · ${result.durationMs} ms` });
    } catch (e) {
      fail(e as ApiError, range, stmtText);
    }
  };

  /** Shows an error and marks where it happened, when the backend says. */
  const fail = (error: ApiError, range: { from: number; to: number } | null, stmtText: string) => {
    setPanel("results");
    updateRun(tab.id, { running: false, result: null, error, blocked: null },
      { level: "err", text: `${error.sqlstate ? `[${error.sqlstate}] ` : ""}${error.message}` });
    if (!range) return;
    if (error.position) {
      const at = range.from + errorOffset(stmtText, error.position);
      mark({ from: at, to: at + 1 });
    } else if (error.code === "read_only_violation" && error.start !== undefined && error.end !== undefined) {
      mark({ from: range.from + byteToUtf16(stmtText, error.start), to: range.from + byteToUtf16(stmtText, error.end) });
    } else {
      mark(range);
    }
  };

  const cancel = () => { void api.cancelQuery(connection.id).catch(() => {}); };

  const info = run.result
    ? `${run.result.columns.length ? t("console.rows", { count: run.result.rows.length, more: run.result.truncated ? "+" : "" }) : t("console.affected", { count: run.result.rowsAffected ?? 0 })} · ${run.result.durationMs} ms`
    : "";

  return (
    <section className="view v-console on">
      <header>
      <div className="toolbar">
        <button className="btn filled" onClick={start} disabled={run.running} title="⌘↵">
          <Icon name="play_arrow" fill small />{t("console.run")}
        </button>
        <button className="icon-btn" onClick={cancel} disabled={!run.running} title={t("console.cancel")} aria-label={t("console.cancel")}
          style={run.running ? undefined : { opacity: 0.4 }}>
          <Icon name="stop_circle" />
        </button>
        <span className="div" />
        <button className="icon-btn" title={t("common.edit")} aria-label={t("common.edit")}
          onClick={() => openDialog({ kind: "connection", id: connection.id, group: connection.group })}>
          <Icon name="tune" />
        </button>
        <span className="sp" />
        {session && <span className="lbl">PostgreSQL {session.serverVersion}{session.encrypted ? " · TLS" : ""}</span>}
        <span className="chip" title={t(mode === "read-only" ? "console.mode.roHelp" : "console.mode.rwHelp")}>
          <Icon name={mode === "read-only" ? "lock" : "edit"} />{t(mode === "read-only" ? "mode.readOnly" : "mode.readWrite")}
        </span>
      </div>
      {session && session.warnings.length > 0 && (
        <div className="session-warn" role="status">
          <Icon name="warning" small />
          <span>{session.warnings.map((w) => t(`warning.${w}` as MessageKey)).join(" ")}</span>
        </div>
      )}
      </header>
      <div className="code cm-code">
        <SqlEditor ref={editor} tabId={tab.id} initial={tab.sql} placeholderText={t("console.placeholder")}
          onChange={(sql) => setTabSql(tab.id, sql)} onRun={start} />
      </div>
      <div className="splitter" />
      <div className="panel">
        <div className="ptabs" role="tablist">
          <button role="tab" aria-selected={panel === "results"} className={`ptab ${panel === "results" ? "on" : ""}`} onClick={() => setPanel("results")}>
            <Icon name="table_rows" small />{t("console.results")}
          </button>
          <button role="tab" aria-selected={panel === "messages"} className={`ptab ${panel === "messages" ? "on" : ""}`} onClick={() => setPanel("messages")}>
            <Icon name="terminal" small />{t("console.messages")}
          </button>
          <span className="sp" />
          <span className="lbl">{run.running ? t("console.running") : info}</span>
        </div>
        <div className="pbody">
          {panel === "results" ? renderResults() : (
            <div className="msgs on">
              {run.log.map((l, i) => <div key={i}><span className="tm">{l.at}</span><span className={l.level}>{l.text}</span></div>)}
            </div>
          )}
        </div>
      </div>
      {pending && (
        <RiskConfirm connection={connection} statement={pending.statement} text={pending.text} reasons={pending.reasons}
          onCancel={() => setPending(null)}
          onRun={() => { const p = pending; setPending(null); void execute(p.text, p.range); }} />
      )}
    </section>
  );

  function renderResults() {
    const c = connection;
    if (run.running) return <div className="empty on"><div><Icon name="hourglass_top" />{t("console.running")}</div></div>;
    if (run.blocked) {
      return (
        <div className="on"><div className="banner block"><Icon name="shield_lock" fill /><div>
          <b className="t">{t("console.blocked.title", { name: c.name })}</b>
          {t("console.blocked.body", { kind: run.blocked.kind })}
          {(run.blocked.kind === "session" || run.blocked.kind === "tx-control") && <><br />{t("console.blocked.session")}</>}
        </div></div></div>
      );
    }
    if (run.error) {
      return (
        <div className="on"><div className="banner block"><Icon name="error" fill /><div>
          <b className="t">{t(`console.error.${run.error.code}` as MessageKey)}</b>
          {run.error.message}{run.error.sqlstate && <> · <code>{run.error.sqlstate}</code></>}
        </div></div></div>
      );
    }
    const r = run.result;
    if (!r) return <div className="empty on"><div><Icon name="play_circle" />{t("console.hint")}</div></div>;
    if (!r.columns.length) {
      return (
        <div className="on"><div className="banner ok"><Icon name="check_circle" fill style={{ color: "var(--success)" }} /><div>
          <b className="t">{t("console.done", { kind: r.statement.kind, count: r.rowsAffected ?? 0, ms: r.durationMs })}</b>
          {t(mode === "read-only" ? "console.done.rolledBack" : "console.done.autocommit")}
        </div></div></div>
      );
    }
    return (
      <div className="on result">
        {r.truncated && <div className="session-warn"><Icon name="info" small /><span>{t("console.truncated", { count: r.rows.length })}</span></div>}
        <ResultGrid columns={r.columns} rows={r.rows} />
      </div>
    );
  }
}

const REASON_KEYS: Record<ConfirmReason, MessageKey> = {
  "update-without-where": "risk.update-without-where",
  "delete-without-where": "risk.delete-without-where",
  drop: "risk.drop",
  truncate: "risk.truncate",
  "side-effect-function": "risk.side-effect-function",
  "staging-write": "risk.staging-write",
};

function RiskConfirm({ connection, statement, text, reasons, onCancel, onRun }: {
  connection: Connection; statement: Statement; text: string; reasons: ConfirmReason[]; onCancel(): void; onRun(): void;
}) {
  const color = envColor(connection.env);
  return (
    <Dialog icon={<Icon name="warning" fill style={{ color: "var(--env-staging)" }} />} title={t("risk.title")} onClose={onCancel}
      actions={<>
        <button className="btn" onClick={onCancel}>{t("common.cancel")}</button>
        <button className="btn danger" onClick={onRun}><Icon name="play_arrow" small />{t("console.run")}</button>
      </>}
    >
      <p><span className="env-tag" style={{ color, borderColor: color }}>{t(`env.${connection.env}` as MessageKey)}</span>{" "}
        {connection.name} · {connection.database} · <code>{statement.kind}</code></p>
      <pre>{text}</pre>
      {reasons.map((r) => <div key={r} className="note-box warn"><Icon name="error" /><div>{t(REASON_KEYS[r])}</div></div>)}
    </Dialog>
  );
}
