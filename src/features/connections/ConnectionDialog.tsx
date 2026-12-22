// New / edit connection (mockup: openNewConn). Safety rules: ADR-0004 (environment is required, prod
// is always read-only, prod-looking hosts suggest prod) and ADR-0011 (protected changes need the
// connection's name typed; remote hosts need TLS).
import { useRef, useState } from "react";
import { AI_ACCESS, api, ENVIRONMENTS, PROXY_NETWORKS, type AiAccess, type ApiError, type Connection, type Environment, type ProxyKind, type ProxyNetwork, type SessionInfo } from "../../api";
import { Dialog } from "../../components/Dialog";
import { Icon } from "../../components/Icon";
import { t, type MessageKey } from "../../i18n";
import { creationNeedsConfirmation, groupTree, isProxyInstance, opensReadOnly, protectedChanges, suggestedEnv, type ProtectedChange } from "../../safety/connection";
import { inheritedSsh } from "../../safety/environment";
import { envColor } from "../../safety/environment";
import { useApp } from "../../state/store";
import { DeleteConnection } from "./DeleteConnection";

const ENV_ORDER: Environment[] = [...ENVIRONMENTS].reverse(); // local → prod, as in the mockup
const READ_ONLY_ROLE_SQL = `CREATE ROLE quarry_ro LOGIN PASSWORD '...';
GRANT CONNECT ON DATABASE app_prod TO quarry_ro;
GRANT USAGE ON SCHEMA public TO quarry_ro;
GRANT SELECT ON ALL TABLES IN SCHEMA public TO quarry_ro;
ALTER DEFAULT PRIVILEGES IN SCHEMA public GRANT SELECT ON TABLES TO quarry_ro;
ALTER ROLE quarry_ro SET default_transaction_read_only = on;`;

interface Draft {
  name: string;
  group: string;
  env: Environment | null;
  host: string;
  port: string;
  database: string;
  user: string;
  readOnly: boolean;
  caCert: string;
  aiAccess: AiAccess;
  /** How the database is reached: directly (host and port), or through a proxy Quarry starts (ADR-0038). */
  route: "direct" | ProxyKind;
  instance: string;
  network: ProxyNetwork;
}

const INSTANCE_EXAMPLE: Record<ProxyKind, string> = {
  alloydb: "projects/my-project/locations/europe-west4/clusters/main/instances/primary",
  "cloud-sql": "my-project:europe-west4:main",
};

type TestState = { kind: "idle" } | { kind: "running" } | { kind: "ok"; info: SessionInfo } | { kind: "error"; message: string };

export function ConnectionDialog({ id, group }: { id: string | null; group: string | null }) {
  const { workspace, setWorkspace, closeDialog, showSnack, revealGroup, selectConnection } = useApp();
  const existing = id ? workspace.connections.find((c) => c.id === id) ?? null : null;
  const [draft, setDraft] = useState<Draft>(() => existing
    ? { ...existing, port: String(existing.port), caCert: existing.caCert ?? "", aiAccess: existing.aiAccess ?? "off",
      route: existing.proxy?.kind ?? "direct", instance: existing.proxy?.instance ?? "", network: existing.proxy?.network ?? "public",
      // A proxied connection's host only repeats its instance.
      ...(existing.proxy ? { host: "", port: "5432" } : {}) }
    : { name: "", group: group ?? workspace.groups[0]?.id ?? "", env: null, host: "", port: "5432", database: "", user: "", readOnly: false, caCert: "", aiAccess: "off",
      route: "direct", instance: "", network: "public" });
  // Uncontrolled, so the password never appears as a DOM attribute; read through the ref.
  const passwordRef = useRef<HTMLInputElement>(null);
  const password = () => passwordRef.current?.value || null;
  const [connectionId] = useState(() => existing?.id ?? crypto.randomUUID());
  const [tab, setTab] = useState<"general" | "safety">("general");
  const [suggested, setSuggested] = useState(false);
  const [showRoleSql, setShowRoleSql] = useState(false);
  const [test, setTest] = useState<TestState>({ kind: "idle" });
  const [error, setError] = useState<string | null>(null);
  const [saving, setSaving] = useState(false);
  const [deleting, setDeleting] = useState(false);
  /** Set when the save needs the typed confirmation step. */
  const [confirm, setConfirm] = useState<{ conn: Connection; changes: ProtectedChange[]; password: string | null } | null>(null);

  const set = <K extends keyof Draft>(k: K, v: Draft[K]) => {
    setDraft((d) => ({ ...d, [k]: v }));
    setTest({ kind: "idle" }); // a test result only describes the settings it ran with
  };
  // Suggest once, when the address starts to look like prod, so a deliberate choice is not overridden.
  const onAddress = (key: "host" | "instance") => (value: string) => {
    const env = suggestedEnv(value);
    set(key, value);
    if (env && !suggestedEnv(draft[key]) && draft.env !== env) {
      set("env", env);
      setSuggested(true);
    }
  };
  const onHost = onAddress("host");
  const onInstance = onAddress("instance");

  const pickEnv = (env: Environment) => {
    // Leaving prod keeps the connection read-only by default; turning that off is a separate choice.
    if (draft.env === "prod" && env !== "prod") set("readOnly", true);
    set("env", env);
    setSuggested(false);
  };

  const port = Number(draft.port);
  const missing: MessageKey[] = [];
  if (!draft.name.trim()) missing.push("conn.name");
  if (!draft.group) missing.push("conn.group");
  const proxied = draft.route !== "direct";
  const instance = draft.instance.trim();
  if (proxied) {
    if (!isProxyInstance(draft.route as ProxyKind, instance)) missing.push("conn.proxy.instance");
  } else {
    if (!draft.host.trim()) missing.push("conn.host");
    if (!Number.isInteger(port) || port < 1 || port > 65535) missing.push("conn.port");
  }
  if (!draft.database.trim()) missing.push("conn.database");
  if (!draft.user.trim()) missing.push("conn.user");
  if (!draft.env) missing.push("conn.env");

  const toConnection = (): Connection => ({
    id: connectionId,
    name: draft.name.trim(),
    group: draft.group,
    // Fixed once created (ADR-0032); new connections are PostgreSQL until another engine exists.
    engine: existing?.engine ?? "postgres",
    env: draft.env!,
    // With a proxy the instance is the address: every place that names the host (confirmations,
    // the audit log) then says where the connection really goes. The backend checks they agree.
    host: proxied ? instance : draft.host.trim(),
    port: proxied ? 5432 : port,
    proxy: proxied ? { kind: draft.route as ProxyKind, instance, network: draft.network } : null,
    database: draft.database.trim(),
    user: draft.user.trim(),
    // Prod is always read-only; the stored flag only matters for other environments.
    readOnly: draft.env === "prod" ? false : draft.readOnly,
    caCert: draft.caCert.trim() || null,
    aiAccess: draft.aiAccess,
  });
  // A new connection has nothing to compare with: only giving a protected one AI access needs the name.
  const changesFor = (conn: Connection): ProtectedChange[] =>
    existing ? protectedChanges(existing, conn) : creationNeedsConfirmation(conn) ? ["ai-access"] : [];

  const persist = async (conn: Connection, confirmation: string | null, pw: string | null) => {
    setSaving(true);
    setError(null);
    try {
      const ws = confirmation === null
        ? await api.upsertConnection(conn, pw)
        : await api.confirmConnectionChange(conn, confirmation, pw);
      setWorkspace(ws);
      // The backend closed the session on save; the next run reconnects with the new settings.
      useApp.getState().setSession(conn.id, null);
      // Host or database may have changed: nothing cached about the old target applies any more.
      const st = useApp.getState();
      const other = <T,>(m: Record<string, T>) => Object.fromEntries(Object.entries(m).filter(([k]) => k !== conn.id && !k.startsWith(`${conn.id}:`)));
      useApp.setState({ schemas: other(st.schemas), columns: other(st.columns), details: other(st.details), graphs: other(st.graphs), health: other(st.health) });
      revealGroup(conn.group);
      selectConnection(conn.id);
      closeDialog();
      showSnack("check_circle", t(existing ? "conn.saved.updated" : "conn.saved.created"));
    } catch (e) {
      const err = e as ApiError;
      setSaving(false);
      // Part of the save may have happened (e.g. the connection was stored, the keychain was locked):
      // never keep showing settings that are no longer true.
      api.getWorkspace().then(setWorkspace, () => {});
      if (err.code === "confirmation_required" && confirmation === null) {
        // The backend is the authority; ask even if the local rule did not.
        // With no local reason it is AI access the keychain does not confirm (ADR-0034): say so.
        const changes = changesFor(conn);
        setConfirm({ conn, changes: !changes.length && (conn.aiAccess ?? "off") !== "off" ? ["ai-access"] : changes, password: pw });
      } else {
        setError(err.message ?? String(e));
      }
    }
  };

  const save = () => {
    const conn = toConnection();
    // Read now: the confirm step replaces this form (and its password field).
    const pw = password();
    const changes = changesFor(conn);
    if (changes.length) setConfirm({ conn, changes, password: pw });
    else void persist(conn, null, pw);
  };

  const runTest = async () => {
    setTest({ kind: "running" });
    try {
      setTest({ kind: "ok", info: await api.testConnection(toConnection(), password()) });
    } catch (e) {
      setTest({ kind: "error", message: (e as ApiError).message ?? String(e) });
    }
  };

  if (deleting && existing) return <DeleteConnection connection={existing} onCancel={() => setDeleting(false)} />;
  if (confirm) {
    return <ConfirmChange existing={existing ?? confirm.conn} changes={confirm.changes} saving={saving} error={error}
      onCancel={() => { setConfirm(null); setError(null); }} onConfirm={(typed) => persist(confirm.conn, typed, confirm.password)} />;
  }

  const prod = draft.env === "prod";
  return (
    <Dialog
      icon={<Icon name={existing ? "tune" : "add_link"} />}
      title={t(existing ? "conn.title.edit" : "conn.title.new")}
      onClose={closeDialog}
      actions={<>
        {existing && (
          <button className="btn" style={{ color: "var(--error)" }} onClick={() => setDeleting(true)}>
            <Icon name="delete" small />{t("delete.conn.button")}
          </button>
        )}
        <button className="btn outlined" style={{ marginRight: "auto" }} disabled={missing.length > 0 || test.kind === "running"} onClick={runTest}>
          <Icon name="network_check" small />{t(test.kind === "running" ? "conn.test.running" : "conn.test")}
        </button>
        <button className="btn" onClick={closeDialog}>{t("common.cancel")}</button>
        <button className="btn filled" disabled={missing.length > 0 || saving} onClick={save}
          title={missing.length ? t("conn.missing", { fields: missing.map((k) => t(k)).join(", ") }) : undefined}>
          {t("common.save")}
        </button>
      </>}
    >
      <p>PostgreSQL</p>
      <div className="dtabs" role="tablist">
        {(["general", "safety"] as const).map((k) => (
          <button key={k} role="tab" aria-selected={tab === k} className={`ptab ${tab === k ? "on" : ""}`} onClick={() => setTab(k)}>
            {t(`conn.tab.${k}`)}
          </button>
        ))}
      </div>

      {/* Panels stay mounted so the uncontrolled password field keeps its value across tabs. */}
      <div role="tabpanel" hidden={tab !== "general"}>
        <div className="grid2">
          <Field id="c-name" label="conn.name" value={draft.name} onChange={(v) => set("name", v)} placeholder="payments" />
          <div className="tf"><label htmlFor="c-group">{t("conn.group")}</label>
            <select id="c-group" value={draft.group} onChange={(e) => set("group", e.target.value)}>
              {groupTree(workspace.groups).map(({ group: g, depth }) => (
                <option key={g.id} value={g.id}>{" ".repeat(depth * 4)}{g.name}</option>
              ))}
            </select>
          </div>
        </div>
        <div className="tf"><label htmlFor="c-route">{t("conn.route")}</label>
          <select id="c-route" value={draft.route} onChange={(e) => {
            const route = e.target.value as Draft["route"];
            setDraft((d) => ({ ...d, route, network: route === "direct" ? d.network : PROXY_NETWORKS[route][0] }));
            setTest({ kind: "idle" });
          }}>
            {(["direct", "alloydb", "cloud-sql"] as const).map((r) => <option key={r} value={r}>{t(`conn.route.${r}` as MessageKey)}</option>)}
          </select>
        </div>
        {proxied ? (
          <>
            <div className="grid2">
              <Field id="c-instance" label="conn.proxy.instance" value={draft.instance} onChange={onInstance} placeholder={INSTANCE_EXAMPLE[draft.route as ProxyKind]} />
              <div className="tf"><label htmlFor="c-network">{t("conn.proxy.network")}</label>
                <select id="c-network" value={draft.network} onChange={(e) => set("network", e.target.value as ProxyNetwork)}>
                  {PROXY_NETWORKS[draft.route as ProxyKind].map((n) => <option key={n} value={n}>{t(`conn.proxy.network.${n}` as MessageKey)}</option>)}
                </select>
              </div>
            </div>
            <small className="muted">{t("conn.proxy.help")}</small>
            {inheritedSsh(workspace.groups, draft.group) && <div className="note-box"><Icon name="warning" /><div>{t("conn.proxy.ssh")}</div></div>}
          </>
        ) : (
          <div className="grid2">
            <Field id="c-host" label="conn.host" value={draft.host} onChange={onHost} placeholder="db.example.com" />
            <Field id="c-port" label="conn.port" value={draft.port} onChange={(v) => set("port", v.replace(/\D/g, ""))} inputMode="numeric" />
          </div>
        )}
        <div className="grid2">
          <Field id="c-db" label="conn.database" value={draft.database} onChange={(v) => set("database", v)} placeholder="app" />
          <Field id="c-user" label="conn.user" value={draft.user} onChange={(v) => set("user", v)} />
        </div>
        <div className="tf"><label htmlFor="c-pw">{t("conn.password")}</label>
          <input id="c-pw" ref={passwordRef} type="password" autoComplete="off" onInput={() => setTest({ kind: "idle" })}
            placeholder={existing ? t("conn.password.unchanged") : ""} />
          <div className="help"><Icon name="key" small /> {t("conn.password.help")}</div>
        </div>
        <div style={{ marginTop: 16, fontWeight: 600 }} id="env-label">
          {t("conn.env")} <span style={{ color: "var(--error)" }}>*</span>
        </div>
        <div className="envpick" role="radiogroup" aria-labelledby="env-label">
          {ENV_ORDER.map((e) => (
            <button key={e} role="radio" aria-checked={draft.env === e} className={draft.env === e ? "on" : ""}
              style={{ "--c": envColor(e) } as React.CSSProperties} onClick={() => pickEnv(e)}>
              <span className="env-dot" style={{ background: envColor(e) }} />{t(`env.${e}` as MessageKey)}
            </button>
          ))}
        </div>
        {!draft.env && <div className="help" style={{ margin: "6px 4px 0" }}>{t("conn.env.required")}</div>}
        {suggested && prod && <div className="note-box"><Icon name="travel_explore" /><div>{t("conn.env.suggested")}</div></div>}
        {prod && <div className="note-box warn"><Icon name="shield_lock" /><div>{t("conn.env.prodNote")}</div></div>}
      </div>

      <div role="tabpanel" hidden={tab !== "safety"}>
        <div className="set" style={{ padding: "12px 0" }}>
          <div className="row">{t("conn.readOnly")}<span className="sp" />
            <button className={`switch ${opensReadOnly({ env: draft.env ?? "local", readOnly: draft.readOnly }) ? "on" : ""}`}
              role="switch" aria-checked={prod || draft.readOnly} aria-label={t("conn.readOnly")} disabled={prod}
              title={prod ? t("conn.readOnly.prodLocked") : undefined} onClick={() => set("readOnly", !draft.readOnly)} />
          </div>
          <small>{t(prod ? "conn.readOnly.prodLocked" : "conn.readOnly.help")}</small>
        </div>
        <div className="note-box"><Icon name="lock" /><div>{t("conn.tls")}</div></div>
        <div className="tf ca-field"><label htmlFor="c-ca">{t("conn.ca")}</label>
          <input id="c-ca" value={draft.caCert} onChange={(e) => set("caCert", e.target.value)} placeholder={t("conn.ca.placeholder")} spellCheck={false} />
          <button className="btn tonal" type="button"
            onClick={() => void api.chooseCertificate().then((p) => { if (p) set("caCert", p); }, (e) => setError((e as ApiError).message))}>
            <Icon name="folder_open" small />{t("conn.ca.choose")}</button>
          <div className="help">{t("conn.ca.help")}</div>
        </div>
        <div className="note-box"><Icon name="verified_user" /><div>
          <b>{t("conn.role.title")}</b> {t("conn.role.body")}{" "}
          <button className="linkish" onClick={() => setShowRoleSql((v) => !v)}>{t(showRoleSql ? "conn.role.hide" : "conn.role.show")}</button>
        </div></div>
        {showRoleSql && <pre>{READ_ONLY_ROLE_SQL}</pre>}
        <div className="set" style={{ padding: "12px 0 4px" }}>
          <div className="row">{t("conn.ai")}<span className="sp" />
            <div className="seg" role="radiogroup" aria-label={t("conn.ai")}>
              {AI_ACCESS.map((a) => (
                <button key={a} role="radio" aria-checked={draft.aiAccess === a} className={draft.aiAccess === a ? "on" : ""}
                  onClick={() => set("aiAccess", a)}>{t(`conn.ai.${a}` as MessageKey)}</button>
              ))}
            </div>
          </div>
          <small>{t(`conn.ai.${draft.aiAccess}.help` as MessageKey)}</small>
        </div>
        {draft.aiAccess === "read" && <div className={`note-box ${prod ? "warn" : ""}`}><Icon name="smart_toy" /><div>{t(prod ? "conn.ai.prodNote" : "conn.ai.readNote")}</div></div>}
      </div>

      <TestResult state={test} />
      {error && <div className="note-box warn" role="alert"><Icon name="error" /><div>{error}</div></div>}
    </Dialog>
  );
}

function Field({ id, label, value, onChange, placeholder, inputMode }: {
  id: string; label: MessageKey; value: string; onChange(v: string): void; placeholder?: string; inputMode?: "numeric";
}) {
  return (
    <div className="tf"><label htmlFor={id}>{t(label)}</label>
      <input id={id} value={value} onChange={(e) => onChange(e.target.value)} placeholder={placeholder} inputMode={inputMode} spellCheck={false} />
    </div>
  );
}

function TestResult({ state }: { state: TestState }) {
  if (state.kind === "error") return <div className="note-box warn" role="alert"><Icon name="error" /><div>{state.message}</div></div>;
  if (state.kind !== "ok") return null;
  const { info } = state;
  return (
    <div className={`note-box ${info.warnings.length ? "warn" : ""}`} role="status">
      <Icon name={info.warnings.length ? "warning" : "check_circle"} />
      <div>
        {t("conn.test.ok", { version: info.serverVersion })} · {t(info.encrypted ? "conn.test.tls" : "conn.test.noTls")} ·{" "}
        {t(info.mode === "read-only" ? "mode.readOnly" : "mode.readWrite")}
        {info.warnings.length > 0 && <ul style={{ margin: "6px 0 0", paddingLeft: 18 }}>
          {info.warnings.map((w) => <li key={w}>{t(`warning.${w}` as MessageKey)}</li>)}
        </ul>}
      </div>
    </div>
  );
}

function ConfirmChange({ existing, changes, saving, error, onCancel, onConfirm }: {
  existing: Connection; changes: ProtectedChange[]; saving: boolean; error: string | null;
  onCancel(): void; onConfirm(typed: string): void;
}) {
  const [typed, setTyped] = useState("");
  const lowers = changes.includes("leaves-prod") || changes.includes("read-only-off");
  return (
    <Dialog danger icon={<Icon name="gpp_maybe" fill style={{ color: "var(--env-prod)" }} />} title={t("confirm.title")} onClose={onCancel}
      actions={<>
        <button className="btn" onClick={onCancel}>{t("common.back")}</button>
        <button className="btn danger" disabled={typed !== existing.name || saving} onClick={() => onConfirm(typed)}>{t("confirm.save")}</button>
      </>}
    >
      <p><span className="env-tag" style={{ color: envColor(existing.env), borderColor: envColor(existing.env) }}>{t(`env.${existing.env}` as MessageKey)}</span>{" "}
        <b>{existing.name}</b> · {existing.host}</p>
      <ul style={{ margin: "10px 0", paddingLeft: 20 }}>
        {changes.map((c) => <li key={c}>{t(`confirm.change.${c}` as MessageKey)}</li>)}
        {changes.length === 0 && <li>{t("confirm.change.other")}</li>}
      </ul>
      {lowers && <div className="note-box warn"><Icon name="warning" /><div>{t("confirm.lowers")}</div></div>}
      <div className="tf"><label htmlFor="confirm-name">{t("confirm.type", { name: existing.name })}</label>
        <input id="confirm-name" value={typed} onChange={(e) => setTyped(e.target.value)} placeholder={existing.name} autoComplete="off" spellCheck={false} />
      </div>
      {error && <div className="note-box warn" role="alert"><Icon name="error" /><div>{error}</div></div>}
    </Dialog>
  );
}
