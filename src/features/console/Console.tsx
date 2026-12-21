// SQL console (ADR-0013). Runs exactly one statement (the one under the cursor, or the selection).
// The backend enforces every safety rule; this view blocks early, asks for confirmations and explains.
import { useEffect, useMemo, useRef, useState } from "react";
import { api, ROW_LIMITS, type ApiError, type Connection, type EditTarget, type Estimate, type SessionInfo, type Statement } from "../../api";
import { ApplyEditsDialog } from "../edit/ApplyEditsDialog";
import { applyResult, buildBatch, editability, emptyEdits, pendingCount, sourceTable } from "../edit/model";
import { Dialog } from "../../components/Dialog";
import { Icon } from "../../components/Icon";
import { t, type MessageKey } from "../../i18n";
import { opensReadOnly } from "../../safety/connection";
import { envColor, isUnlocked } from "../../safety/environment";
import { formatRemaining } from "../../components/useNow";
import { emptyRun, supports, useApp, useSupports, type ConsoleTab } from "../../state/store";
import { ResultGrid } from "./ResultGrid";
import { ExportDialog } from "../export/ExportDialog";
import { AskPanel } from "../ask/AskPanel";
import { suggest } from "./complete";
import { SqlEditor, type SqlEditorHandle } from "./SqlEditor";
import {
  blockReason, byteToUtf16, confirmReasons, errorOffset, statementAt, toEditor, type ConfirmReason, type EditorStatement,
} from "./statements";

interface Pending {
  statement: Statement;
  text: string;
  range: { from: number; to: number };
  reasons: ConfirmReason[];
  limit: number;
  /** Unlocked production write: the database name must be typed (ADR-0016). */
  prodWrite: boolean;
}

export function Console({ tab, connection }: { tab: ConsoleTab; connection: Connection }) {
  const { setTabSql, setTabLimit, updateRun, openDialog } = useApp();
  const run = useApp((s) => s.runs[tab.id]) ?? emptyRun;
  const session = useApp((s) => s.sessions[connection.id]) as SessionInfo | undefined;
  const unlocks = useApp((s) => s.unlocks);
  const unlocked = isUnlocked(connection, unlocks);
  const editor = useRef<SqlEditorHandle>(null);
  const [panel, setPanel] = useState<"results" | "messages">("results");
  const [pending, setPending] = useState<Pending | null>(null);
  const [exporting, setExporting] = useState(false);
  const [applying, setApplying] = useState(false);
  const [asking, setAsking] = useState(false);
  const edits = useApp((s) => s.edits[tab.id]) ?? emptyEdits;
  const setEdits = useApp((s) => s.setEdits);
  // Grid editing (ADR-0026): only reads of one table with its primary key, on a writable session.
  const engines = useApp((s) => s.engines);
  const canEdit = supports(engines, connection, "grid-edit");
  const src = useMemo(() => (run.result && run.last?.statement.kind === "read" ? sourceTable(run.result.columns) : null), [run.result, run.last]);
  const [target, setTarget] = useState<EditTarget | null>(null);
  useEffect(() => {
    setTarget(null);
    if (!src?.table || !canEdit) return;
    let live = true;
    useApp.getState().withSession(connection.id, () => api.editTarget(connection.id, src.table!))
      .then((x) => live && setTarget(x), () => {});
    return () => { live = false; };
  }, [src, connection.id, canEdit]);
  /** Guards against a second ⌘↵ while the first is still being classified. */
  const preparing = useRef(false);
  const mode = session?.mode ?? (opensReadOnly(connection) ? "read-only" : "read-write");
  const access = mode === "read-write" ? "read-write" : unlocked ? "unlocked" : connection.env === "prod" ? "locked" : "read-only";
  const ed = run.result && target ? editability(run.result.columns, run.result.rows, target, access) : null;

  const mark = (range: { from: number; to: number } | null) => {
    editor.current?.mark(range);
    updateRun(tab.id, { mark: range });
  };

  const start = async () => {
    const view = editor.current?.view();
    if (!view || preparing.current || pending || useApp.getState().runs[tab.id]?.running) return;
    if (pendingCount(useApp.getState().edits[tab.id] ?? emptyEdits) > 0) {
      useApp.getState().showSnack("edit_note", t("edit.pendingBlocksRun"));
      return;
    }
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
      stmts = toEditor(text, await api.classifySql(text, connection.engine));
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

    if (blockReason(target, mode, unlocked)) {
      mark(range);
      setPanel("results");
      updateRun(tab.id, { result: null, error: null, blocked: { kind: target.kind } },
        { level: "err", text: `BLOCKED [${connection.name}] ${stmtText.slice(0, 80)}` });
      return;
    }
    const reasons = confirmReasons(target, connection.env);
    const prodWrite = unlocked && (target.kind === "write" || target.kind === "ddl");
    if (reasons.length || prodWrite) setPending({ statement: target, text: stmtText, range, reasons, limit: tab.rowLimit, prodWrite });
    else if (!useApp.getState().runs[tab.id]?.running) void execute(stmtText, range, target, tab.rowLimit);
  };

  const execute = async (stmtText: string, range: { from: number; to: number }, statement: Statement, limit: number, confirmation?: string) => {
    mark(null);
    setPanel("results");
    if (limit !== tab.rowLimit) setTabLimit(tab.id, limit);
    updateRun(tab.id, { running: true, error: null, blocked: null });
    try {
      // On `not_connected` the statement did not run; withSession reconnects once and retries.
      const result = await useApp.getState().withSession(connection.id, () => api.executeQuery(connection.id, stmtText, limit, confirmation));
      const what = result.columns.length
        ? t("console.rows", { count: result.rows.length, more: result.truncated ? "+" : "" })
        : t("console.affected", { count: result.rowsAffected ?? 0 });
      const ranIn = useApp.getState().sessions[connection.id]?.mode ?? mode;
      updateRun(tab.id, { running: false, result, error: null, offset: 0, last: { text: stmtText, range, statement, mode: ranIn } },
        { level: "ok", text: `${what} · ${result.durationMs} ms` });
    } catch (e) {
      fail(e as ApiError, range, stmtText);
    }
  };

  /** Shows an error and marks where it happened, when the backend says. */
  const fail = (error: ApiError, range: { from: number; to: number } | null, stmtText: string) => {
    setPanel("results");
    updateRun(tab.id, { running: false, result: null, error, errorText: stmtText, blocked: null },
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

  /**
   * Next larger limit to offer when a read was cut off. Only for reads that ran read-only, on a session
   * that is still read-only: there the backend also checked for volatile functions, so running it again
   * cannot repeat a side effect. On read-write sessions the user raises the limit and presses Run.
   */
  const fetchMore = (() => {
    const r = run.result;
    if (!r?.truncated || run.last?.statement.kind !== "read" || run.last.mode !== "read-only" || mode !== "read-only") return null;
    return ROW_LIMITS.find((n) => n > r.rows.length) ?? null;
  })();

  /** Re-runs the last statement with a higher limit, through the same confirmation rules. */
  const rerun = (limit: number) => {
    const last = run.last;
    if (!last || last.statement.kind !== "read" || last.mode !== "read-only" || mode !== "read-only") return;
    if (preparing.current || pending || run.running) return;
    const reasons = confirmReasons(last.statement, connection.env);
    if (reasons.length) setPending({ text: last.text, range: last.range, statement: last.statement, reasons, limit, prodWrite: false });
    else void execute(last.text, last.range, last.statement, limit);
  };

  /**
   * Another page of the last SELECT (ADR-0027): the backend runs it again as a subquery with
   * OFFSET / LIMIT in a read-only transaction, so a hidden side effect fails instead of repeating.
   */
  const rerunnable = !!run.last && run.last.statement.kind === "read" && isSelect(run.last.text);
  const pageable = rerunnable && supports(engines, connection, "paging");
  const goToPage = async (offset: number) => {
    const last = run.last;
    if (!last || run.running) return;
    if (pendingCount(useApp.getState().edits[tab.id] ?? emptyEdits) > 0) {
      useApp.getState().showSnack("edit_note", t("edit.pendingBlocksRun"));
      return;
    }
    updateRun(tab.id, { running: true });
    try {
      const result = await useApp.getState().withSession(connection.id, () => api.fetchPage(connection.id, last.text, offset, tab.rowLimit));
      updateRun(tab.id, { running: false, result, offset },
        { level: "ok", text: t("page.rows", { from: (offset + 1).toLocaleString("en-US"), to: (offset + result.rows.length).toLocaleString("en-US") }) });
    } catch (e) {
      updateRun(tab.id, { running: false }, { level: "err", text: (e as ApiError).message });
      useApp.getState().showSnack("error", t("page.failed", { message: (e as ApiError).message }));
    }
  };

  const cancel = () => { void api.cancelQuery(connection.id).catch(() => {}); };

  /** For the Ask panel: the selection, or the statement under the cursor (all the text if it cannot be parsed). */
  const currentStatement = async (): Promise<string | null> => {
    const view = editor.current?.view();
    if (!view) return null;
    const doc = view.state.doc.toString();
    const sel = view.state.selection.main;
    if (!sel.empty) return doc.slice(sel.from, sel.to);
    try {
      const stmts = toEditor(doc, await api.classifySql(doc, connection.engine));
      const at = statementAt(doc, stmts, sel.head) ?? (stmts.length === 1 ? stmts[0] : null);
      return at ? doc.slice(at.from, at.to) : null;
    } catch {
      return null; // never the whole editor by accident: the user selects what to send
    }
  };

  /**
   * Schema completion. The first completion in a console loads the connection's schema, the same
   * way expanding it in the explorer does (and with the same read-only rules). A schema that failed
   * to load is only tried again when the list is asked for (Ctrl-Space), not on every keystroke.
   */
  const complete = async (doc: string, pos: number, explicit: boolean) => {
    const app = useApp.getState;
    const state = app().schemas[connection.id]?.status;
    if (!state || (explicit && state === "error")) await app().loadSchema(connection.id);
    const tree = app().schemas[connection.id];
    if (tree?.status !== "ready") return null;
    const columnsOf = (r: { oid: number }) => {
      const c = app().columns[`${connection.id}:${r.oid}`];
      return c?.status === "ready" ? c.data : undefined;
    };
    const first = suggest(doc, pos, tree.data, columnsOf, explicit);
    if (!first?.need.length) return first;
    await Promise.all(first.need.slice(0, 8).map((r) => app().loadColumns(connection.id, r.oid)));
    return suggest(doc, pos, tree.data, columnsOf, explicit);
  };

  /** Puts SQL from an answer into the editor and never runs it (ADR-0035). */
  const insert = (sql: string) => {
    const view = editor.current?.view();
    if (!view) return;
    const sel = view.state.selection.main;
    const end = view.state.doc.length;
    // Over the selection if there is one; otherwise on its own lines at the end.
    const [from, to, text] = sel.empty ? [end, end, `${end && !/\n\s*$/.test(view.state.doc.toString()) ? "\n\n" : ""}${sql}\n`] : [sel.from, sel.to, sql];
    const start = from + text.indexOf(sql);
    view.dispatch({ changes: { from, to, insert: text }, selection: { anchor: start + sql.length }, scrollIntoView: true });
    // Focus stays in the panel: there ⌘↵ asks again, in the editor it would run the model's SQL.
    useApp.getState().showSnack("input", t("ask.inserted"));
  };

  /** Saves the selection, or the whole editor (ADR-0022); a console opened from a saved query updates it. */
  const save = () => {
    const view = editor.current?.view();
    if (!view) return;
    const sel = view.state.selection.main;
    const text = (sel.empty ? view.state.doc.toString() : view.state.sliceDoc(sel.from, sel.to)).trim();
    if (!text) return;
    openDialog({ kind: "save-query", sql: text, connectionId: connection.id, id: tab.savedId ?? null, tabId: tab.id });
  };

  const info = run.result
    ? `${run.result.columns.length ? t("console.rows", { count: run.result.rows.length, more: run.result.truncated ? "+" : "" }) : t("console.affected", { count: run.result.rowsAffected ?? 0 })} · ${run.result.durationMs} ms`
    : "";

  return (
    <div className={`console-wrap ${asking ? "with-ask" : ""}`}>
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
        <button className="icon-btn" title={`${t(tab.savedId ? "saved.saveChanges" : "saved.save")} (⌘S)`} aria-label={t("saved.save")} onClick={save}>
          <Icon name={tab.savedId ? "bookmark" : "bookmark_add"} />
        </button>
        <button className="icon-btn" title={t("common.edit")} aria-label={t("common.edit")}
          onClick={() => openDialog({ kind: "connection", id: connection.id, group: connection.group })}>
          <Icon name="tune" />
        </button>
        <label className="lbl" htmlFor={`limit-${tab.id}`}>{t("console.limit")}</label>
        <select id={`limit-${tab.id}`} className="sel" value={tab.rowLimit} onChange={(e) => setTabLimit(tab.id, Number(e.target.value))}>
          {ROW_LIMITS.map((n) => <option key={n} value={n}>{n.toLocaleString("en-US")}</option>)}
        </select>
        <span className="div" />
        <button className={`chip ${asking ? "on" : ""}`} aria-pressed={asking} title={t("ask.toggle")} onClick={() => setAsking(!asking)}>
          <Icon name="smart_toy" />{t("ask.title")}
        </button>
        <span className="sp" />
        {session && <span className="lbl">PostgreSQL {session.serverVersion}{session.encrypted ? " · TLS" : ""}</span>}
        {unlocked
          ? <span className="chip unlocked-chip" title={t("console.mode.unlockedHelp")}>
              <Icon name="lock_open" />{t("mode.unlocked")} · {formatRemaining((unlocks[connection.id] ?? 0) - Date.now())}
            </span>
          : <span className="chip" title={t(mode === "read-only" ? "console.mode.roHelp" : "console.mode.rwHelp")}>
              <Icon name={mode === "read-only" ? "lock" : "edit"} />{t(mode === "read-only" ? "mode.readOnly" : "mode.readWrite")}
            </span>}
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
          onChange={(sql) => setTabSql(tab.id, sql)} onRun={start} onSave={save} onComplete={complete} />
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
          {!run.running && run.result && run.result.columns.length > 0 && (
            <button className="icon-btn" title={t("export.title")} aria-label={t("export.title")} onClick={() => setExporting(true)}>
              <Icon name="download" /></button>
          )}
        </div>
        <div className="pbody">
          {panel === "results" ? renderResults() : (
            <div className="msgs on">
              {run.log.map((l, i) => <div key={i}><span className="tm">{l.at}</span><span className={l.level}>{l.text}</span></div>)}
            </div>
          )}
        </div>
      </div>
      {applying && run.result && target && (
        <ApplyEditsDialog connection={connection} batch={buildBatch(run.result.columns, run.result.rows, target, edits)} prod={access === "unlocked"}
          unchecked={[...new Set(Object.values(edits.changes).flatMap((row) => Object.keys(row).map(Number)))]
            .map((i) => target.columns.find((c) => c.id === run.result!.columns[i].columnId))
            .filter((c) => c && c.comparable === null).map((c) => c!.name)}
          onClose={() => setApplying(false)}
          onApplied={(res) => {
            const result = run.result!;
            updateRun(tab.id, { result: { ...result, rows: applyResult(result.rows, edits, res.rows) } },
              { level: "ok", text: t("edit.applied", { count: res.statements.length }) });
            setEdits(tab.id, null);
            setApplying(false);
            useApp.getState().showSnack("done_all", t("edit.applied", { count: res.statements.length }));
          }} />
      )}
      {exporting && run.result && (
        <ExportDialog connection={connection} columns={run.result.columns} rows={run.result.rows} truncated={run.result.truncated}
          sql={run.last?.text ?? ""} pageable={rerunnable && supports(engines, connection, "full-export")} offset={run.offset ?? 0} onClose={() => setExporting(false)} />
      )}
      {pending && (
        <RiskConfirm connection={connection} statement={pending.statement} text={pending.text} reasons={pending.reasons}
          prodWrite={pending.prodWrite} onCancel={() => setPending(null)}
          onRun={(confirmation) => { const p = pending; setPending(null); void execute(p.text, p.range, p.statement, p.limit, confirmation); }} />
      )}
    </section>
    {asking && (
      <AskPanel tabId={tab.id} connection={connection} currentStatement={currentStatement} onInsert={insert} onClose={() => setAsking(false)}
        lastError={run.error ? { message: `${run.error.sqlstate ? `[${run.error.sqlstate}] ` : ""}${run.error.message}`, statement: run.errorText ?? "" } : null} />
    )}
    </div>
  );

  function renderEditStrip() {
    if (!ed || !target || !src?.table) return null;
    const name = `${target.schema}.${target.name}`;
    if (ed.reason) {
      return <div className="edit-strip muted"><Icon name="lock" small />{t(`edit.no.${ed.reason}` as MessageKey, { name })}</div>;
    }
    const n = pendingCount(edits);
    return (
      <div className={`edit-strip ${n ? "has-changes" : ""}`}>
        <Icon name="edit" small /><span>{n ? t("edit.pending", { count: n, name }) : t("edit.editable", { name })}</span>
        <span className="sp" />
        <button className="chip" onClick={() => setEdits(tab.id, { ...edits, inserted: [...edits.inserted, { id: crypto.randomUUID(), values: {} }] })}>
          <Icon name="add" />{t("edit.addRow")}</button>
        {n > 0 && <>
          <button className="chip" onClick={() => setEdits(tab.id, null)}><Icon name="undo" />{t("edit.discard")}</button>
          <button className="btn filled" onClick={() => setApplying(true)}><Icon name="done_all" small />{t("edit.review")}</button>
        </>}
      </div>
    );
  }

  function renderResults() {
    const c = connection;
    if (run.running) return <div className="empty on"><div><Icon name="hourglass_top" />{t("console.running")}</div></div>;
    if (run.blocked) {
      return (
        <div className="on"><div className="banner block"><Icon name="shield_lock" fill /><div>
          <b className="t">{t("console.blocked.title", { name: c.name })}</b>
          {t("console.blocked.body", { kind: run.blocked.kind })}
          {(run.blocked.kind === "session" || run.blocked.kind === "tx-control") && <><br />{t("console.blocked.session")}</>}
          {c.env === "prod" && !unlocked && (run.blocked.kind === "write" || run.blocked.kind === "ddl") && <><br />{t("console.blocked.unlockHint")}</>}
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
          {t(r.statement.kind !== "read" && run.last?.mode === "read-only"
            ? "console.done.prodCommitted"
            : run.last?.mode === "read-only" ? "console.done.rolledBack" : "console.done.autocommit")}
        </div></div></div>
      );
    }
    return (
      <div className="on result">
        {pageable && (r.truncated || (run.offset ?? 0) > 0)
          ? <div className="session-warn pager" title={t("page.orderNote")}><Icon name="info" small />
              <span>{t(r.truncated ? "page.showingMore" : "page.showing", {
                from: ((run.offset ?? 0) + 1).toLocaleString("en-US"), to: ((run.offset ?? 0) + r.rows.length).toLocaleString("en-US") })}</span>
              <span className="sp" />
              <button className="chip" disabled={!(run.offset ?? 0)} onClick={() => void goToPage(0)} title={t("page.first")} aria-label={t("page.first")}><Icon name="first_page" /></button>
              <button className="chip" disabled={!(run.offset ?? 0)} onClick={() => void goToPage(Math.max(0, (run.offset ?? 0) - tab.rowLimit))}>
                <Icon name="chevron_left" />{t("page.previous")}</button>
              <button className="chip" disabled={!r.truncated} onClick={() => void goToPage((run.offset ?? 0) + r.rows.length)}>
                {t("page.next")}<Icon name="chevron_right" /></button>
            </div>
          : r.truncated && <div className="session-warn"><Icon name="info" small />
              <span>{t("console.truncated", { count: r.rows.length.toLocaleString("en-US") })}</span>
              {fetchMore !== null
                ? <button className="linkish" onClick={() => rerun(fetchMore)}>{t("console.fetchMore", { count: fetchMore.toLocaleString("en-US") })}</button>
                : <span className="muted">{t("console.raiseLimit")}</span>}
            </div>}
        {renderEditStrip()}
        <ResultGrid columns={r.columns} rows={r.rows} firstRow={run.offset ?? 0}
          edit={ed && !ed.reason ? { columns: ed.columns, state: edits, set: (e) => setEdits(tab.id, e) } : undefined} />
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

function RiskConfirm({ connection, statement, text, reasons, prodWrite, onCancel, onRun }: {
  connection: Connection; statement: Statement; text: string; reasons: ConfirmReason[]; prodWrite: boolean;
  onCancel(): void; onRun(confirmation?: string): void;
}) {
  const color = envColor(connection.env);
  const [typed, setTyped] = useState("");
  const ok = !prodWrite || typed === connection.database;
  return (
    <Dialog danger={prodWrite} icon={<Icon name="warning" fill style={{ color: prodWrite ? "var(--env-prod)" : "var(--env-staging)" }} />}
      title={prodWrite ? <span style={{ color: "var(--env-prod)" }}>{t("risk.prodTitle")}</span> : t("risk.title")} onClose={onCancel}
      actions={<>
        <button className="btn" onClick={onCancel}>{t("common.cancel")}</button>
        <button className="btn danger" disabled={!ok} onClick={() => onRun(prodWrite ? typed : undefined)}>
          <Icon name="play_arrow" small />{t("console.run")}</button>
      </>}
    >
      <p><span className="env-tag" style={{ color, borderColor: color }}>{t(`env.${connection.env}` as MessageKey)}</span>{" "}
        {connection.name} · {connection.database} · <code>{statement.kind}</code></p>
      <pre>{text}</pre>
      {statement.kind === "write" && <RowEstimate connection={connection} text={text} />}
      {reasons.map((r) => <div key={r} className="note-box warn"><Icon name="error" /><div>{t(REASON_KEYS[r])}</div></div>)}
      {prodWrite && <>
        <div className="note-box"><Icon name="receipt_long" /><div>{t("risk.prodAudit")}</div></div>
        <div className="tf"><label htmlFor="write-confirm">{t("unlock.type", { database: connection.database })}</label>
          <input id="write-confirm" value={typed} onChange={(e) => setTyped(e.target.value)} placeholder={connection.database}
            autoComplete="off" spellCheck={false} />
        </div>
      </>}
    </Dialog>
  );
}

/** Above this, the estimate is shown as a warning. */
const MANY_ROWS = 1000;

/**
 * The planner's estimate of the rows the write would touch (ADR-0024). Planned in a rolled-back
 * read-only transaction, never executed; shown as an estimate, never as a count.
 */
function RowEstimate({ connection, text }: { connection: Connection; text: string }) {
  const can = useSupports(connection.id, "estimate");
  const [estimate, setEstimate] = useState<Estimate | "loading" | null>("loading");
  useEffect(() => {
    if (!can) return setEstimate(null);
    let live = true;
    // The first statement of a console may come before the session exists; running it would connect too.
    useApp.getState().withSession(connection.id, () => api.estimateRows(connection.id, text))
      .then((e) => live && setEstimate(e), () => live && setEstimate(null));
    return () => { live = false; };
  }, [connection.id, text, can]);
  if (estimate === null || (estimate !== "loading" && estimate.reason === "not-a-dml")) return null;
  if (estimate === "loading") return <div className="note-box"><Icon name="progress_activity" /><div>{t("estimate.loading")}</div></div>;
  if (estimate.rows === null) {
    return <div className="note-box"><Icon name="help" /><div>{t(estimate.reason === "open-transaction" ? "estimate.openTransaction" : "estimate.unavailable")}
      {estimate.detail && <span className="muted"> ({estimate.detail})</span>}</div></div>;
  }
  const rows = Math.round(estimate.rows);
  return (
    <div className={`note-box ${rows >= MANY_ROWS ? "warn" : ""}`}><Icon name="functions" />
      <div><b>{t("estimate.rows", { count: rows.toLocaleString("en-US") })}</b> {t("estimate.note")}</div></div>
  );
}

/** A statement the backend can page or export in full (it checks again). */
export function isSelect(text: string): boolean {
  const body = text.replace(/^(\s|--[^\n]*\n?|\/\*[\s\S]*?\*\/)*/, "");
  return /^(\(|select\b|with\b|values\b|table\b)/i.test(body);
}
