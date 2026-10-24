// Structure tab of one relation: columns, constraints, indexes, references, triggers and a generated
// DDL script (ADR-0019). Read-only: the DDL can be copied or put in a console, never run from here.
import { useEffect } from "react";
import type { Connection, RelationDetails } from "../../api";
import { copyText } from "../../components/clipboard";
import { Icon } from "../../components/Icon";
import { t, type MessageKey } from "../../i18n";
import { useApp } from "../../state/store";
import { quoteIdent } from "../explorer/SchemaTree";

interface Props {
  connection: Connection;
  relation: { oid: number; schema: string; name: string };
}

export function StructureView({ connection, relation }: Props) {
  const key = `${connection.id}:${relation.oid}`;
  const details = useApp((s) => s.details[key]);
  const loadDetails = useApp((s) => s.loadDetails);
  useEffect(() => { void loadDetails(connection.id, relation.oid); }, [connection.id, relation.oid, loadDetails]);

  // What the backend described, not what the tab was opened with (an oid can be reused after a drop).
  const shown = details?.status === "ready" ? details.data : relation;
  const title = `${quoteIdent(shown.schema)}.${quoteIdent(shown.name)}`;
  return (
    <div className="v-structure">
      <div className="toolbar">
        <Icon name="view_column" style={{ color: "var(--on-surface-var)" }} />
        <b className="mono">{title}</b>
        {details?.status === "ready" && <span className="muted">{t(`structure.kind.${details.data.kind}` as MessageKey)}</span>}
        <span className="sp" />
        <button className="icon-btn" title={t("structure.refresh")} aria-label={t("structure.refresh")}
          onClick={() => void loadDetails(connection.id, relation.oid, true)}><Icon name="refresh" /></button>
      </div>
      {!details || details.status === "loading"
        ? <div className="empty"><div><Icon name="progress_activity" /> {t("schema.loading")}</div></div>
        : details.status === "error"
          ? <div className="empty"><div><Icon name="error" style={{ color: "var(--error)" }} /><b>{t("structure.error")}</b><br /><span style={{ fontSize: 12 }}>{details.error.message}</span></div></div>
          : <Details connection={connection} d={details.data} />}
    </div>
  );
}

function Details({ connection, d }: { connection: Connection; d: RelationDetails }) {
  const { openConsole, showSnack } = useApp();
  const fkTarget = (column: string) => d.constraints.find((k) => k.kind === "foreign-key" && k.definition.startsWith(`FOREIGN KEY (${quoteIdent(column)})`));
  return (
    <div className="struct">
      {d.comment && <div className="hint" style={{ marginTop: 0 }}><Icon name="notes" small /><div>{d.comment}</div></div>}
      {d.columns.length > 0 && (
        <Card icon="view_column" title={t("structure.columns")} count={d.columns.length}>
          <table className="grid"><thead><tr>
            <th>{t("structure.col.name")}</th><th>{t("structure.col.type")}</th><th>{t("structure.col.nullable")}</th>
            <th>{t("structure.col.default")}</th><th>{t("structure.col.notes")}</th>
          </tr></thead><tbody>
            {d.columns.map((c) => {
              const fk = c.foreignKey ? fkTarget(c.name) : undefined;
              const notes = [
                c.identity && t(`structure.identity.${c.identity}` as MessageKey),
                c.generated && t("structure.generated", { how: c.generated }),
                c.collation && `COLLATE ${c.collation}`,
                fk && `→ ${fk.definition.replace(/^FOREIGN KEY \([^)]*\) REFERENCES /, "")}`,
                c.comment,
              ].filter(Boolean).join(" · ");
              return (
                <tr key={c.name}>
                  <td>{c.primaryKey && <Icon name="key" small className="pk" />}{!c.primaryKey && c.foreignKey && <Icon name="link" small />} <b>{c.name}</b></td>
                  <td style={{ color: "var(--syn-fn)" }}>{c.type}</td>
                  <td>{c.notNull ? "" : "✓"}</td>
                  <td className={c.default && !c.generated ? "" : "null"}>{c.default && !c.generated ? c.default : "-"}</td>
                  <td style={{ color: "var(--on-surface-var)", fontFamily: "var(--font)" }}>{notes}</td>
                </tr>
              );
            })}
          </tbody></table>
        </Card>
      )}
      <div className="struct-cols">
        {d.indexes.length > 0 && (
          <Card icon="bolt" title={t("structure.indexes")} count={d.indexes.length}>
            <table className="grid"><tbody>
              {d.indexes.map((i) => (
                <tr key={i.name} title={i.definition}>
                  <td><b>{i.name}</b></td>
                  <td>{i.method} {i.definition.replace(/^.* USING \w+ /, "")}</td>
                  <td>{i.primary ? <span className="enum">PRIMARY</span> : i.unique ? <span className="enum">UNIQUE</span> : ""}</td>
                </tr>
              ))}
            </tbody></table>
          </Card>
        )}
        {d.constraints.length > 0 && (
          <Card icon="rule" title={t("structure.constraints")} count={d.constraints.length}>
            <table className="grid"><tbody>
              {d.constraints.map((k) => (
                <tr key={k.name}><td><b>{k.name}</b></td><td className="wrap">{k.definition}</td></tr>
              ))}
            </tbody></table>
          </Card>
        )}
        {d.referencedBy.length > 0 && (
          <Card icon="link" title={t("structure.referencedBy")} count={d.referencedBy.length}>
            <table className="grid"><tbody>
              {d.referencedBy.map((r) => (
                <tr key={`${r.from}.${r.name}`}><td>← <b>{r.from}</b></td><td className="wrap">{r.definition}</td></tr>
              ))}
            </tbody></table>
          </Card>
        )}
        {d.triggers.length > 0 && (
          <Card icon="electric_bolt" title={t("structure.triggers")} count={d.triggers.length}>
            <table className="grid"><tbody>
              {d.triggers.map((x) => (
                <tr key={x.name}><td><b>{x.name}</b>{!x.enabled && <span className="muted"> ({t("structure.disabled")})</span>}</td><td className="wrap">{x.definition}</td></tr>
              ))}
            </tbody></table>
          </Card>
        )}
      </div>
      <Card icon="code" title="DDL" actions={<>
        <button className="btn tonal" onClick={() => { void copyText(d.ddl); showSnack("content_copy", t("structure.copied")); }}>
          <Icon name="content_copy" small />{t("structure.copy")}</button>
        <button className="btn tonal" onClick={() => openConsole(connection.id, { sql: d.ddl })}>
          <Icon name="terminal" small />{t("structure.toConsole")}</button>
      </>}>
        <pre className="ddl">{d.ddl}</pre>
        <div className="muted" style={{ padding: "0 16px 12px", fontSize: 12 }}>{t("structure.ddlNote")}</div>
      </Card>
    </div>
  );
}

function Card({ icon, title, count, actions, children }: { icon: string; title: string; count?: number; actions?: React.ReactNode; children: React.ReactNode }) {
  return (
    <div className="card">
      <h3><Icon name={icon} />{title}<span className="sp" />
        {count !== undefined && <span style={{ fontWeight: 400, color: "var(--on-surface-var)" }}>{count}</span>}
        {actions}
      </h3>
      {children}
    </div>
  );
}
