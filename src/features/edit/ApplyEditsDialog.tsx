// Review and apply grid edits (ADR-0026): the exact statements the backend will run (built there),
// the environment, and on production the database name. Applied in one transaction.
import { useEffect, useState } from "react";
import { api, type ApiError, type ApplyResult, type Connection, type EditBatch } from "../../api";
import { Dialog } from "../../components/Dialog";
import { Icon } from "../../components/Icon";
import { t, type MessageKey } from "../../i18n";
import { envColor } from "../../safety/environment";
import { useApp } from "../../state/store";

interface Props {
  connection: Connection;
  batch: EditBatch;
  /** Production with writes unlocked: the database name is required. */
  prod: boolean;
  /** Edited columns whose type cannot be compared: a concurrent change there is not detected. */
  unchecked: string[];
  onApplied(result: ApplyResult): void;
  onClose(): void;
}

export function ApplyEditsDialog({ connection: c, batch, prod, unchecked, onApplied, onClose }: Props) {
  const [statements, setStatements] = useState<string[] | null>(null);
  const [typed, setTyped] = useState("");
  const [error, setError] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  useEffect(() => {
    useApp.getState().withSession(c.id, () => api.previewEdits(c.id, batch))
      .then(setStatements, (e) => setError((e as ApiError).message));
  }, [c.id, batch]);
  const ready = !!statements && !busy && (!prod || typed === c.database);

  const apply = async () => {
    setBusy(true);
    setError(null);
    try {
      // What runs must be what was reviewed; the backend refuses if the table changed meanwhile.
      onApplied(await api.applyEdits(c.id, { ...batch, expected: statements ?? undefined }, prod ? typed : undefined));
    } catch (e) {
      setError((e as ApiError).message ?? String(e));
      setBusy(false);
    }
  };

  const color = envColor(c.env);
  return (
    <Dialog danger={prod || c.env === "staging"} icon={<Icon name="edit_note" style={prod ? { color: "var(--env-prod)" } : undefined} />}
      title={prod ? <span style={{ color: "var(--env-prod)" }}>{t("edit.apply.prodTitle")}</span> : t("edit.apply.title")} onClose={onClose}
      actions={<>
        <button className="btn" onClick={onClose}>{t("common.cancel")}</button>
        <button className="btn danger" disabled={!ready} onClick={() => void apply()}>
          <Icon name="done_all" small />{t("edit.apply.run", { count: batch.edits.length })}</button>
      </>}>
      <p><span className="env-tag" style={{ color, borderColor: color }}>{t(`env.${c.env}` as MessageKey)}</span> {c.name} · {c.database}</p>
      {!statements && !error && <div className="muted">{t("schema.loading")}</div>}
      {statements && <pre className="sq-preview" style={{ maxHeight: 260 }}>{statements.map((s) => `${s};`).join("\n")}</pre>}
      <div className="note-box"><Icon name="info" /><div>{t("edit.apply.note")}</div></div>
      {unchecked.length > 0 && <div className="note-box warn"><Icon name="warning" /><div>{t("edit.apply.unchecked", { columns: unchecked.join(", ") })}</div></div>}
      {prod && <>
        <div className="note-box"><Icon name="receipt_long" /><div>{t("edit.apply.audit")}</div></div>
        <div className="tf"><label htmlFor="edit-confirm">{t("unlock.type", { database: c.database })}</label>
          <input id="edit-confirm" value={typed} onChange={(e) => setTyped(e.target.value)} placeholder={c.database} autoComplete="off" spellCheck={false} />
        </div>
      </>}
      {error && <div className="note-box warn" role="alert"><Icon name="error" /><div>{error}</div></div>}
    </Dialog>
  );
}
