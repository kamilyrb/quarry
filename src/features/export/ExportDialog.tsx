// Export the current result (ADR-0025): the rows the grid holds, as CSV / TSV / JSON / Markdown / SQL
// INSERT, copied or saved through the native save dialog. Nothing is queried again.
import { useMemo, useState } from "react";
import { api, type ApiError, type CellValue, type Column, type Connection } from "../../api";
import { copyText } from "../../components/clipboard";
import { Dialog } from "../../components/Dialog";
import { Icon } from "../../components/Icon";
import { t, type MessageKey } from "../../i18n";
import { envColor } from "../../safety/environment";
import { useApp } from "../../state/store";
import { EXTENSION, FORMATS, lossyColumns, render, type Format } from "./formats";

const PREVIEW_ROWS = 8;

interface Props {
  connection: Connection;
  columns: Column[];
  rows: CellValue[][];
  truncated: boolean;
  /** The statement the result came from, to suggest a table and file name. */
  sql: string;
  onClose(): void;
}

/** `FROM schema.table` of a simple query, or null. */
export function guessTable(sql: string): string | null {
  const m = /\bfrom\s+((?:"[^"]+"|[\w$]+)(?:\s*\.\s*(?:"[^"]+"|[\w$]+))?)/i.exec(sql);
  return m ? m[1].replace(/\s*\.\s*/, ".").replace(/"/g, "") : null;
}

export function ExportDialog({ connection: c, columns, rows, truncated, sql, onClose }: Props) {
  const showSnack = useApp((s) => s.showSnack);
  const [format, setFormat] = useState<Format>("csv");
  const [header, setHeader] = useState(true);
  const [table, setTable] = useState(() => guessTable(sql) ?? "export");
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const opts = { table, header };
  const preview = useMemo(() => render(format, columns, rows.slice(0, PREVIEW_ROWS), opts), [format, columns, rows, table, header]); // eslint-disable-line react-hooks/exhaustive-deps
  const lossy = useMemo(() => lossyColumns(columns, rows), [columns, rows]);
  const baseName = (guessTable(sql) ?? "export").split(".").pop()!;

  const copy = async () => {
    await copyText(render(format, columns, rows, opts));
    showSnack("content_copy", t("export.copied", { count: rows.length }));
    onClose();
  };
  const save = async () => {
    setBusy(true);
    setError(null);
    try {
      const path = await api.exportToFile(`${baseName}.${EXTENSION[format]}`, render(format, columns, rows, opts));
      if (path) {
        showSnack("download_done", t("export.saved", { count: rows.length, path }));
        onClose();
      } else {
        setBusy(false);
      }
    } catch (e) {
      setError((e as ApiError).message ?? String(e));
      setBusy(false);
    }
  };

  return (
    <Dialog icon={<Icon name="download" />} title={t("export.title")} onClose={onClose}
      actions={<>
        <button className="btn" onClick={onClose}>{t("common.cancel")}</button>
        <button className="btn tonal" onClick={() => void copy()}><Icon name="content_copy" small />{t("export.copy")}</button>
        <button className="btn filled" disabled={busy} onClick={() => void save()}><Icon name="save" small />{t("export.save")}</button>
      </>}>
      <p className="muted" style={{ display: "flex", gap: 8, alignItems: "center" }}>
        <span className="env-tag" style={{ color: envColor(c.env), borderColor: envColor(c.env) }}>{t(`env.${c.env}` as MessageKey)}</span>
        {t("export.summary", { rows: rows.length.toLocaleString("en-US"), columns: columns.length, name: c.name })}
      </p>
      <div className="seg" role="radiogroup" aria-label={t("export.format")}>
        {FORMATS.map((f) => (
          <button key={f} role="radio" aria-checked={format === f} className={format === f ? "on" : ""} onClick={() => setFormat(f)}>
            {t(`export.format.${f}` as MessageKey)}</button>
        ))}
      </div>
      {(format === "csv" || format === "tsv") && (
        <label className="muted" style={{ display: "flex", gap: 6, alignItems: "center", marginTop: 12, fontSize: 13 }}>
          <input type="checkbox" checked={header} onChange={(e) => setHeader(e.target.checked)} />{t("export.header")}</label>
      )}
      {format === "sql" && (
        <div className="tf"><label htmlFor="export-table">{t("export.table")}</label>
          <input id="export-table" value={table} onChange={(e) => setTable(e.target.value)} spellCheck={false} />
        </div>
      )}
      <pre className="sq-preview">{preview}{rows.length > PREVIEW_ROWS ? "…\n" : ""}</pre>
      {truncated && <div className="note-box warn"><Icon name="warning" /><div>{t("export.truncated", { count: rows.length.toLocaleString("en-US") })}</div></div>}
      {lossy.length > 0 && <div className="note-box warn"><Icon name="warning" /><div>{t("export.lossy", { columns: lossy.join(", ") })}</div></div>}
      {c.env === "prod" && <div className="note-box"><Icon name="info" /><div>{t("export.prodNote")}</div></div>}
      {error && <div className="note-box warn" role="alert"><Icon name="error" /><div>{error}</div></div>}
    </Dialog>
  );
}
