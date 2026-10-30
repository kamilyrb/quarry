// Export the current result (ADR-0025): the rows the grid holds, as CSV / TSV / JSON / Markdown / SQL
// INSERT / XLSX (ADR-0030), copied or saved through the native save dialog. Nothing is queried again
// unless All rows is chosen (ADR-0027).
import { useMemo, useState } from "react";
import { api, type ApiError, type CellValue, type Column, type Connection } from "../../api";
import { copyText } from "../../components/clipboard";
import { Dialog } from "../../components/Dialog";
import { Icon } from "../../components/Icon";
import { t, type MessageKey } from "../../i18n";
import { envColor } from "../../safety/environment";
import { useApp } from "../../state/store";
import { ALL_ROWS_FORMATS, EXTENSION, FORMATS, lossyColumns, render, type Format } from "./formats";

const PREVIEW_ROWS = 8;

interface Props {
  connection: Connection;
  columns: Column[];
  rows: CellValue[][];
  truncated: boolean;
  /** The statement the result came from, to suggest a table and file name. */
  sql: string;
  /** A SELECT the backend can run again: every row can be exported (ADR-0027). */
  pageable: boolean;
  /** First row of the loaded page. */
  offset: number;
  onClose(): void;
}

/** `FROM schema.table` of a simple query, or null. */
export function guessTable(sql: string): string | null {
  const m = /\bfrom\s+((?:"[^"]+"|[\w$]+)(?:\s*\.\s*(?:"[^"]+"|[\w$]+))?)/i.exec(sql);
  return m ? m[1].replace(/\s*\.\s*/, ".").replace(/"/g, "") : null;
}

export function ExportDialog({ connection: c, columns, rows, truncated, sql, pageable, offset, onClose }: Props) {
  const showSnack = useApp((s) => s.showSnack);
  const [format, setFormat] = useState<Format>("csv");
  const [header, setHeader] = useState(true);
  const [table, setTable] = useState(() => guessTable(sql) ?? "export");
  const [busy, setBusy] = useState(false);
  const partial = truncated || offset > 0;
  const [scope, setScope] = useState<"loaded" | "all">(pageable && partial ? "all" : "loaded");
  // All rows are streamed by the backend: CSV, TSV, JSON and XLSX only.
  const allPossible = pageable && ALL_ROWS_FORMATS.includes(format);
  const all = scope === "all" && allPossible;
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
    if (all) {
      try {
        const done = await useApp.getState().withSession(c.id, () =>
          api.exportQuery(c.id, sql, format as "csv" | "tsv" | "json" | "xlsx", header, `${baseName}.${EXTENSION[format]}`));
        if (done) {
          showSnack("download_done", done.rows !== null
            ? t("export.saved", { count: done.rows.toLocaleString("en-US"), path: done.path })
            : t("export.savedAll", { size: (done.bytes / 1024 / 1024).toFixed(1), path: done.path }));
          onClose();
        } else {
          setBusy(false);
        }
      } catch (e) {
        setError((e as ApiError).message ?? String(e));
        setBusy(false);
      }
      return;
    }
    try {
      const fileName = `${baseName}.${EXTENSION[format]}`;
      const path = format === "xlsx"
        ? await api.exportXlsx(fileName, columns, rows)
        : await api.exportToFile(fileName, render(format, columns, rows, opts));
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
        {busy && all
          ? <button className="btn" onClick={() => void api.cancelQuery(c.id).catch(() => {})}>{t("export.stop")}</button>
          : <button className="btn" onClick={onClose}>{t("common.cancel")}</button>}
        <button className="btn tonal" disabled={all || busy || format === "xlsx"} onClick={() => void copy()}><Icon name="content_copy" small />{t("export.copy")}</button>
        <button className="btn filled" disabled={busy} onClick={() => void save()}>
          <Icon name={busy ? "progress_activity" : "save"} small />{t(busy && all ? "export.exporting" : "export.save")}</button>
      </>}>
      <p className="muted" style={{ display: "flex", gap: 8, alignItems: "center" }}>
        <span className="env-tag" style={{ color: envColor(c.env), borderColor: envColor(c.env) }}>{t(`env.${c.env}` as MessageKey)}</span>
        {all ? t("export.summaryAll", { columns: columns.length, name: c.name })
          : t("export.summary", { rows: rows.length.toLocaleString("en-US"), columns: columns.length, name: c.name })}
      </p>
      <div className="seg" role="radiogroup" aria-label={t("export.format")}>
        {FORMATS.map((f) => (
          <button key={f} role="radio" aria-checked={format === f} className={format === f ? "on" : ""} onClick={() => setFormat(f)}>
            {t(`export.format.${f}` as MessageKey)}</button>
        ))}
      </div>
      {pageable && partial && (
        <div className="seg" role="radiogroup" aria-label={t("export.scope")} style={{ marginTop: 12, marginLeft: 8 }}>
          <button role="radio" aria-checked={!all} className={!all ? "on" : ""} onClick={() => setScope("loaded")}>
            {t("export.scope.loaded", { count: rows.length.toLocaleString("en-US") })}</button>
          <button role="radio" aria-checked={all} className={all ? "on" : ""} disabled={!allPossible} onClick={() => setScope("all")}
            title={allPossible ? undefined : t("export.scope.allFormats")}>{t("export.scope.all")}</button>
        </div>
      )}
      {(format === "csv" || format === "tsv") && (
        <label className="muted" style={{ display: "flex", gap: 6, alignItems: "center", marginTop: 12, fontSize: 13 }}>
          <input type="checkbox" checked={header} onChange={(e) => setHeader(e.target.checked)} />{t("export.header")}</label>
      )}
      {format === "sql" && (
        <div className="tf"><label htmlFor="export-table">{t("export.table")}</label>
          <input id="export-table" value={table} onChange={(e) => setTable(e.target.value)} spellCheck={false} />
        </div>
      )}
      {format === "xlsx" && <div className="note-box"><Icon name="info" /><div>{t("export.xlsxNote")}</div></div>}
      <pre className="sq-preview">{preview}{rows.length > PREVIEW_ROWS ? "…\n" : ""}</pre>
      {all && <div className="note-box"><Icon name="info" /><div>{t(c.env === "prod" ? "export.allProd" : "export.allNote")}</div></div>}
      {partial && !all && <div className="note-box warn"><Icon name="warning" /><div>{t(pageable ? "export.loadedOnly" : "export.truncated", { count: rows.length.toLocaleString("en-US") })}</div></div>}
      {lossy.length > 0 && !all && <div className="note-box warn"><Icon name="warning" /><div>{t("export.lossy", { columns: lossy.join(", ") })}</div></div>}
      {c.env === "prod" && <div className="note-box"><Icon name="info" /><div>{t("export.prodNote")}</div></div>}
      {error && <div className="note-box warn" role="alert"><Icon name="error" /><div>{error}</div></div>}
    </Dialog>
  );
}
