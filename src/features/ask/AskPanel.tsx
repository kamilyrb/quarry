// The Ask panel beside the console (ADR-0035): generate, explain or fix SQL with the chosen model.
// The backend runs the model and its read-only tools; nothing here runs SQL. An answer's SQL only
// reaches the editor when the user inserts it, and the database only when they run it.
import { useEffect, useState } from "react";
import { create } from "zustand";
import { api, type ApiError, type AskAction, type AskEvent, type AskSettings, type Connection } from "../../api";
import { copyText } from "../../components/clipboard";
import { Dialog } from "../../components/Dialog";
import { Icon } from "../../components/Icon";
import { t, type MessageKey } from "../../i18n";
import { opensReadOnly } from "../../safety/connection";
import { envColor } from "../../safety/environment";
import { useApp } from "../../state/store";
import { highlightSql } from "../console/SqlEditor";
import { AskSettingsDialog } from "./AskSettingsDialog";
import { blocks, inline, splitAnswer } from "./answer";

type Part = { kind: "text"; text: string } | { kind: "tool"; name: string; input: Record<string, unknown>; error: string | null };

interface Answer {
  /** The running request, for Stop. */
  requestId: string | null;
  action: AskAction;
  parts: Part[];
  error: ApiError | null;
}

interface AskState {
  settings: AskSettings | null;
  /** Per console tab; kept while the tab is in the background. */
  answers: Record<string, Answer>;
  loadSettings(): Promise<void>;
  setSettings(settings: AskSettings): void;
  patch(tabId: string, change: (a: Answer) => Answer): void;
}

const useAsk = create<AskState>((set, get) => ({
  settings: null,
  answers: {},
  loadSettings: async () => set({ settings: await api.getAskSettings() }),
  setSettings: (settings) => set({ settings }),
  patch: (tabId, change) => {
    const current = get().answers[tabId];
    if (current) set({ answers: { ...get().answers, [tabId]: change(current) } });
  },
}));

const append = (parts: Part[], e: AskEvent): Part[] => {
  if (e.type === "tool") return [...parts, { kind: "tool", name: e.name, input: e.input, error: e.error }];
  const last = parts[parts.length - 1];
  return last?.kind === "text" ? [...parts.slice(0, -1), { kind: "text", text: last.text + e.text }] : [...parts, { kind: "text", text: e.text }];
};

const WIDTH_KEY = "quarry.ask.width";
const MIN_WIDTH = 300;

interface Props {
  tabId: string;
  connection: Connection;
  /** The selection, or the statement under the cursor. */
  currentStatement(): Promise<string | null>;
  /** The last error of this tab and the statement it is about. */
  lastError: { message: string; statement: string } | null;
  /** Puts SQL into the editor. Never runs it. */
  onInsert(sql: string): void;
  onClose(): void;
}

export function AskPanel({ tabId, connection, currentStatement, lastError, onInsert, onClose }: Props) {
  const [width, setWidth] = useState(() => Number(localStorage.getItem(WIDTH_KEY)) || 380);
  const settings = useAsk((s) => s.settings);
  const answer = useAsk((s) => s.answers[tabId]);
  const [question, setQuestion] = useState("");
  const [editing, setEditing] = useState(false);
  const [note, setNote] = useState<string | null>(null);
  /** A request waiting for the connection's name (first use of a provider on a protected connection). */
  const [confirming, setConfirming] = useState<{ action: AskAction; text: string; error?: string } | null>(null);
  const [loadError, setLoadError] = useState<string | null>(null);
  useEffect(() => {
    useAsk.getState().loadSettings().catch((e: ApiError) => setLoadError(e.message));
  }, []);

  const level = connection.aiAccess ?? "off";
  const running = !!answer?.requestId;
  const ready = level !== "off" && !!settings?.hasKey;

  const send = async (action: AskAction, text: string, error?: string, confirmation?: string) => {
    const id = crypto.randomUUID();
    setNote(null);
    useAsk.setState({ answers: { ...useAsk.getState().answers, [tabId]: { requestId: id, action, parts: [], error: null } } });
    const mine = (a: Answer) => a.requestId === id;
    try {
      await api.ask({ id, connectionId: connection.id, action, text, error, confirmation },
        (e) => useAsk.getState().patch(tabId, (a) => (mine(a) ? { ...a, parts: append(a.parts, e) } : a)));
      useAsk.getState().patch(tabId, (a) => (mine(a) ? { ...a, requestId: null } : a));
    } catch (e) {
      const err = e as ApiError;
      if (err.code === "confirmation_required") {
        const { [tabId]: _, ...rest } = useAsk.getState().answers;
        useAsk.setState({ answers: rest });
        setConfirming({ action, text, error });
        return;
      }
      useAsk.getState().patch(tabId, (a) => (mine(a) ? { ...a, requestId: null, error: err } : a));
    }
  };

  const start = async (action: AskAction) => {
    if (running) return;
    if (action === "generate") {
      if (question.trim()) void send(action, question.trim());
    } else if (action === "explain") {
      const sql = await currentStatement();
      if (sql?.trim()) void send(action, sql);
      else setNote(t("ask.noStatement"));
    } else if (lastError) {
      const sql = lastError.statement.trim() || (await currentStatement()) || "";
      if (sql.trim()) void send(action, sql, lastError.message);
      else setNote(t("ask.noStatement"));
    }
  };

  const resize = (w: number) => {
    const next = Math.round(Math.min(Math.max(w, MIN_WIDTH), window.innerWidth * 0.7));
    setWidth(next);
    localStorage.setItem(WIDTH_KEY, String(next));
  };

  const stop = () => { if (answer?.requestId) void api.cancelAsk(answer.requestId).catch(() => {}); };

  return (
    <aside className="ask" aria-label={t("ask.title")} style={{ width }}>
      <div className="ask-resize" role="separator" aria-orientation="vertical" aria-label={t("ask.resize")} tabIndex={0}
        aria-valuenow={width} aria-valuemin={MIN_WIDTH}
        onPointerDown={(e) => { e.currentTarget.setPointerCapture(e.pointerId); e.preventDefault(); }}
        onPointerMove={(e) => { if (e.currentTarget.hasPointerCapture(e.pointerId)) resize(window.innerWidth - e.clientX); }}
        onKeyDown={(e) => { if (e.key === "ArrowLeft") resize(width + 24); else if (e.key === "ArrowRight") resize(width - 24); }} />
      <div className="ask-head">
        <Icon name="smart_toy" small /><b>{t("ask.title")}</b><span className="sp" />
        <button className="icon-btn" title={t("ask.settings")} aria-label={t("ask.settings")} onClick={() => setEditing(true)}><Icon name="settings" /></button>
        <button className="icon-btn" title={t("ask.close")} aria-label={t("ask.close")} onClick={onClose}><Icon name="close" /></button>
      </div>
      {/* Always visible: who receives the question, the schema and (at `read`) rows. */}
      <div className="ask-dest">
        <div><Icon name="cloud_upload" small />
          {settings
            ? <span>{t("ask.sendsTo")} <b>{t(`ask.provider.${settings.provider}` as MessageKey)}</b> · <code>{settings.model || t("ask.model.default")}</code>
                {settings.endpoint ? <> · <code>{settings.baseUrl}</code></> : null}</span>
            : <span>{loadError ?? t("ask.loading")}</span>}
        </div>
        <div><span className="env-tag" style={{ color: envColor(connection.env), borderColor: envColor(connection.env) }}>{t(`env.${connection.env}` as MessageKey)}</span>
          <span>{connection.name} · {t("ask.access")} <b>{t(`conn.ai.${level}` as MessageKey)}</b></span></div>
        {level !== "off" && <small>{t(`ask.level.${level}` as MessageKey)}</small>}
      </div>

      {level === "off" ? (
        <div className="ask-body"><div className="note-box"><Icon name="block" /><div>
          <b>{t("ask.off.title", { name: connection.name })}</b><br />{t("ask.off.body")}<br />
          <button className="linkish" onClick={() => useApp.getState().openDialog({ kind: "connection", id: connection.id, group: connection.group })}>{t("ask.off.open")}</button>
        </div></div></div>
      ) : settings && !settings.hasKey ? (
        <div className="ask-body"><div className="note-box"><Icon name="key" /><div>
          {t("ask.noKey")}<br /><button className="linkish" onClick={() => setEditing(true)}>{t("ask.settings")}</button>
        </div></div></div>
      ) : (
        <>
          <div className="ask-body" aria-live="polite">
            {!answer && <div className="muted ask-hint">{t("ask.hint")}</div>}
            {answer?.parts.map((p, i) => p.kind === "tool"
              ? <ToolLine key={i} part={p} />
              : <AnswerText key={i} text={p.text} onInsert={onInsert} />)}
            {running && <div className="muted ask-hint"><Icon name="progress_activity" small /> {t("ask.thinking")}</div>}
            {answer?.error && (answer.error.code === "cancelled"
              ? <div className="muted ask-hint">{t("ask.stopped")}</div>
              : <div className="note-box warn" role="alert"><Icon name="error" /><div>{answer.error.message}</div></div>)}
          </div>
          <div className="ask-form">
            <textarea value={question} onChange={(e) => setQuestion(e.target.value)} placeholder={t("ask.placeholder")} aria-label={t("ask.placeholder")}
              rows={3} disabled={!ready}
              onKeyDown={(e) => { if (e.key === "Enter" && (e.metaKey || e.ctrlKey)) { e.preventDefault(); void start("generate"); } }} />
            {note && <div className="muted" role="status">{note}</div>}
            <div className="ask-actions">
              {running
                ? <button className="btn outlined" onClick={stop}><Icon name="stop_circle" small />{t("ask.stop")}</button>
                : <>
                    <button className="btn filled" disabled={!ready || !question.trim()} onClick={() => void start("generate")}><Icon name="auto_awesome" small />{t("ask.generate")}</button>
                    <button className="btn tonal" disabled={!ready} onClick={() => void start("explain")} title={t("ask.explainHelp")}>{t("ask.explain")}</button>
                    <button className="btn tonal" disabled={!ready || !lastError} onClick={() => void start("fix")} title={t(lastError ? "ask.fixHelp" : "ask.fixNone")}>{t("ask.fix")}</button>
                  </>}
            </div>
          </div>
        </>
      )}
      {editing && settings && <AskSettingsDialog settings={settings} onSaved={(s) => useAsk.getState().setSettings(s)} onClose={() => setEditing(false)} />}
      {confirming && settings && (
        <ConfirmProvider connection={connection} settings={settings} onCancel={() => setConfirming(null)}
          onConfirm={(name) => { const c = confirming; setConfirming(null); void send(c.action, c.text, c.error, name); }} />
      )}
    </aside>
  );
}

function ToolLine({ part }: { part: Extract<Part, { kind: "tool" }> }) {
  const detail = part.name === "run_query" ? String(part.input.sql ?? "")
    : part.name === "describe_table" ? `${String(part.input.schema ?? "")}.${String(part.input.table ?? "")}`
      : String(part.input.text ?? "");
  return (
    <div className={`ask-tool ${part.error ? "failed" : ""}`} title={part.error ?? undefined}>
      <Icon name={part.error ? "error" : part.name === "run_query" ? "play_circle" : "search"} small />
      <span>{t(`ask.tool.${part.name}` as MessageKey)}</span><code>{detail}</code>
      {part.error && <small>{part.error}</small>}
    </div>
  );
}

const marked = (text: string) => inline(text).map((s, i) => s.mark === "b" ? <strong key={i}>{s.text}</strong> : s.mark === "code" ? <code key={i}>{s.text}</code> : s.text);

/** Answer prose as formatted elements. Built as React nodes, never as HTML: the text comes from a model. */
function Prose({ text }: { text: string }) {
  return (
    <div className="ask-prose">
      {blocks(text).map((b, i) => b.kind === "h" ? <h4 key={i}>{marked(b.text)}</h4>
        : b.kind === "p" ? <p key={i}>{marked(b.text)}</p>
        : b.kind === "ul" ? <ul key={i}>{b.items.map((x, j) => <li key={j}>{marked(x)}</li>)}</ul>
        : b.kind === "ol" ? <ol key={i}>{b.items.map((x, j) => <li key={j}>{marked(x)}</li>)}</ol>
        : (
          <div key={i} className="ask-table"><table>
            <thead><tr>{b.head.map((h, j) => <th key={j}>{marked(h)}</th>)}</tr></thead>
            <tbody>{b.rows.map((r, j) => <tr key={j}>{r.map((c, k) => <td key={k}>{marked(c)}</td>)}</tr>)}</tbody>
          </table></div>
        ))}
    </div>
  );
}

/** Answer text with its SQL blocks; each block can be copied or inserted, never run from here. */
function AnswerText({ text, onInsert }: { text: string; onInsert(sql: string): void }) {
  return (
    <>
      {splitAnswer(text).map((seg, i) => seg.sql === null
        ? <Prose key={i} text={seg.text} />
        : (
          <div key={i} className="ask-sql">
            <pre>{highlightSql(seg.sql)}</pre>
            <div>
              <button className="chip" onClick={() => onInsert(seg.sql!)}><Icon name="input" />{t("ask.insert")}</button>
              <button className="chip" onClick={() => void copyText(seg.sql!).then(() => useApp.getState().showSnack("content_copy", t("ask.copied")))}>
                <Icon name="content_copy" />{t("ask.copy")}</button>
            </div>
          </div>
        ))}
    </>
  );
}

/** First use of a provider on a protected connection: the connection's name, typed (ADR-0035). */
function ConfirmProvider({ connection: c, settings, onCancel, onConfirm }: {
  connection: Connection; settings: AskSettings; onCancel(): void; onConfirm(name: string): void;
}) {
  const [typed, setTyped] = useState("");
  const prod = c.env === "prod";
  const level = c.aiAccess ?? "off";
  return (
    <Dialog danger={prod} icon={<Icon name="cloud_upload" fill style={{ color: envColor(c.env) }} />}
      title={t("ask.confirm.title")} onClose={onCancel}
      actions={<>
        <button className="btn" onClick={onCancel}>{t("common.cancel")}</button>
        <button className={`btn ${prod ? "danger" : "filled"}`} disabled={typed !== c.name} onClick={() => onConfirm(typed)}>{t("ask.confirm.submit")}</button>
      </>}
    >
      <p><span className="env-tag" style={{ color: envColor(c.env), borderColor: envColor(c.env) }}>{t(`env.${c.env}` as MessageKey)}</span>{" "}
        <b>{c.name}</b> · {c.database}{opensReadOnly(c) ? ` · ${t("mode.readOnly")}` : ""}</p>
      <div className="note-box warn"><Icon name="cloud_upload" /><div>
        {t(settings.provider === "claude-code" ? "ask.confirm.bodyCli" : "ask.confirm.body", { provider: t(`ask.provider.${settings.provider}` as MessageKey), url: settings.baseUrl, model: settings.model || t("ask.model.default") })}{" "}
        {t(level === "read" ? "ask.confirm.read" : "ask.confirm.schema")}
      </div></div>
      <div className="note-box"><Icon name="receipt_long" /><div>{t("ask.confirm.audit")}</div></div>
      <div className="tf"><label htmlFor="ask-confirm">{t("ask.confirm.type", { name: c.name })}</label>
        <input id="ask-confirm" value={typed} onChange={(e) => setTyped(e.target.value)} placeholder={c.name} autoComplete="off" spellCheck={false} />
      </div>
    </Dialog>
  );
}
