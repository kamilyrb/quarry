// Open a saved query in a console (ADR-0022): pick the connection, fill in `:name` parameters, and the
// resulting SQL is typed into a new console tab. Nothing runs from here.
import { useMemo, useState } from "react";
import { ENVIRONMENTS, type SavedQuery } from "../../api";
import { Dialog } from "../../components/Dialog";
import { Icon } from "../../components/Icon";
import { t, type MessageKey } from "../../i18n";
import { envColor, groupPath } from "../../safety/environment";
import { useApp } from "../../state/store";
import { changesData } from "./kind";
import { paramNames, substitute } from "./params";

export function OpenSavedDialog({ query: q }: { query: SavedQuery }) {
  const { workspace, activeConnectionId, closeDialog, openConsole } = useApp();
  const connections = ENVIRONMENTS.flatMap((e) => workspace.connections.filter((c) => c.env === e));
  const initial = [q.connectionId, activeConnectionId].find((id) => id && workspace.connections.some((c) => c.id === id)) ?? "";
  const [connectionId, setConnectionId] = useState(initial);
  const names = useMemo(() => paramNames(q.sql), [q.sql]);
  const [values, setValues] = useState<Record<string, string>>({});
  const [nulls, setNulls] = useState<Record<string, boolean>>({});
  const filled = Object.fromEntries(names.map((n) => [n, nulls[n] ? null : values[n] ?? ""]));
  const sql = substitute(q.sql, filled);
  const c = workspace.connections.find((x) => x.id === connectionId);
  const prodChange = c?.env === "prod" && changesData(q.kind);

  const open = () => {
    if (!c) return;
    closeDialog();
    // With parameters the console holds filled-in values, not the template: saving it must not
    // overwrite the saved query, so the console is linked to it only when there is nothing to fill in.
    openConsole(c.id, { sql, savedId: names.length ? undefined : q.id, title: q.name });
  };

  return (
    <Dialog icon={<Icon name="bookmark" />} title={q.name} onClose={closeDialog} danger={prodChange}
      actions={<>
        <button className="btn" onClick={closeDialog}>{t("common.cancel")}</button>
        <button className="btn filled" disabled={!c} onClick={open}><Icon name="terminal" small />{t("saved.openInConsole")}</button>
      </>}>
      {q.description && <p>{q.description}</p>}
      <div className="tf"><label htmlFor="os-conn">{t("saved.connection")}</label>
        <select id="os-conn" value={connectionId} onChange={(e) => setConnectionId(e.target.value)}>
          <option value="" disabled>{t("saved.pickConnection")}</option>
          {connections.map((x) => (
            <option key={x.id} value={x.id}>{t(`env.${x.env}` as MessageKey)} · {x.name} ({groupPath(workspace.groups, x.group)})</option>
          ))}
        </select>
      </div>
      {c && (
        <div className="muted" style={{ fontSize: 12, display: "flex", gap: 8, alignItems: "center" }}>
          <span className="env-tag" style={{ color: envColor(c.env), borderColor: envColor(c.env) }}>{t(`env.${c.env}` as MessageKey)}</span>
          {c.host} · {c.database}
        </div>
      )}
      {names.map((n) => (
        <div key={n} className="param-field">
          <div className="tf"><label htmlFor={`os-p-${n}`} className="mono">:{n}</label>
            <input id={`os-p-${n}`} value={nulls[n] ? "" : values[n] ?? ""} placeholder={nulls[n] ? "NULL" : undefined} disabled={nulls[n]}
              onChange={(e) => setValues({ ...values, [n]: e.target.value })} />
          </div>
          <label className="null-toggle"><input type="checkbox" checked={!!nulls[n]} onChange={(e) => setNulls({ ...nulls, [n]: e.target.checked })} />NULL</label>
        </div>
      ))}
      {names.length > 0 && <div className="help" style={{ fontSize: 12 }}>{t("saved.paramsHelp")}</div>}
      <pre className="sq-preview">{sql}</pre>
      <div className="muted" style={{ fontSize: 12 }}>
        {q.kind && <span className={`kind-tag ${changesData(q.kind) ? "danger" : ""}`} style={{ marginRight: 8 }}>{q.kind.toUpperCase()}</span>}
        {t("saved.notRun")}
      </div>
      {prodChange && <div className="note-box warn"><Icon name="warning" /><div>{t("saved.prodWrite")}</div></div>}
    </Dialog>
  );
}
