// Virtualized result table (ADR-0013): TanStack Virtual for rows, our own <table> for everything else.
// Column widths are fixed (measured once from a sample), so they never jump while scrolling.
import { useVirtualizer } from "@tanstack/react-virtual";
import { copyText } from "../../components/clipboard";
import { useEffect, useMemo, useRef, useState } from "react";
import type { CellValue, Column } from "../../api";
import type { EditState } from "../edit/model";
import { t } from "../../i18n";
import { useApp } from "../../state/store";

const ROW_HEIGHT = 28;
const NUMERIC = new Set(["int2", "int4", "int8", "float4", "float8", "numeric", "money", "oid"]);
const MAX_CELL_CHARS = 300;
const CHAR_PX = 7.6; // JetBrains Mono at 12.5px
const MIN_WIDTH = 48;
const MAX_AUTO_WIDTH = 480;
const RN_WIDTH = 52;

export function display(v: CellValue): string {
  if (v === null) return "NULL";
  if (typeof v === "string") return v;
  return JSON.stringify(v);
}

function cellClass(v: CellValue, type: string): string {
  if (v === null) return "null";
  if (NUMERIC.has(type) || (typeof v === "number" && !type.startsWith("_"))) return "num";
  if (typeof v === "boolean") return "bool";
  return "";
}

/** Width that fits the header and the widest of the first rows, within sane bounds. */
export function autoWidth(column: Column, rows: CellValue[][], index: number, sample = 200): number {
  let chars = Math.max(column.name.length + 2, column.type.length);
  for (let i = 0; i < Math.min(rows.length, sample); i++) chars = Math.max(chars, Math.min(display(rows[i][index]).length, 60));
  return Math.round(Math.min(MAX_AUTO_WIDTH, Math.max(MIN_WIDTH, chars * CHAR_PX + 26)));
}

/** Tab-separated, quoting values that contain tabs, newlines or quotes (what spreadsheets expect). */
export function toTsv(values: CellValue[]): string {
  return values.map((v) => {
    const s = display(v);
    return /[\t\n\r"]/.test(s) ? `"${s.replace(/"/g, '""')}"` : s;
  }).join("\t");
}

/** `col === null` selects the whole row. */
type Selection = { row: number; col: number | null } | null;

/** Grid editing (ADR-0026): which columns can change, the pending changes and how to update them. */
export interface GridEdit {
  columns: boolean[];
  state: EditState;
  set(state: EditState): void;
}

type Editing = { row: number; col: number; text: string } | null;

export function ResultGrid({ columns, rows: loaded, edit, firstRow = 0 }: { columns: Column[]; rows: CellValue[][]; edit?: GridEdit; firstRow?: number }) {
  const scroller = useRef<HTMLDivElement>(null);
  const [editing, setEditing] = useState<Editing>(null);
  // New rows follow the loaded ones; their untouched cells are shown as DEFAULT.
  const inserted = edit?.state.inserted ?? [];
  const rows = useMemo(() => [...loaded, ...inserted.map(() => columns.map(() => null as CellValue))], [loaded, inserted, columns]);
  const isNew = (r: number) => r >= loaded.length;
  // Row numbers grow with the page offset (ADR-0027); the number column grows with them.
  const rnWidth = Math.max(RN_WIDTH, String(firstRow + rows.length).length * 8 + 24);
  const changed = (r: number, c: number): string | null | undefined => {
    if (!edit) return undefined;
    if (isNew(r)) {
      const v = inserted[r - loaded.length].values;
      return c in v ? v[c] : undefined;
    }
    const ch = edit.state.changes[r];
    return ch && c in ch ? ch[c] : undefined;
  };
  const canEdit = (r: number, c: number) => !!edit?.columns[c] && !edit.state.deleted.includes(r);
  const commit = (r: number, c: number, value: string | null) => {
    if (!edit) return;
    const s = edit.state;
    if (isNew(r)) {
      const k = r - loaded.length;
      edit.set({ ...s, inserted: s.inserted.map((x, i) => (i === k ? { ...x, values: { ...x.values, [c]: value } } : x)) });
      return;
    }
    // Setting a cell back to what was loaded drops the change.
    const original = loaded[r][c];
    const same = value === (original === null ? null : typeof original === "string" ? original : JSON.stringify(original));
    const row = { ...(s.changes[r] ?? {}) };
    if (same) delete row[c]; else row[c] = value;
    const changes = { ...s.changes, [r]: row };
    if (!Object.keys(row).length) delete changes[r];
    edit.set({ ...s, changes });
  };
  const toggleDelete = (r: number) => {
    if (!edit) return;
    const s = edit.state;
    if (isNew(r)) {
      edit.set({ ...s, inserted: s.inserted.filter((_, i) => i !== r - loaded.length) });
      return;
    }
    edit.set({ ...s, deleted: s.deleted.includes(r) ? s.deleted.filter((x) => x !== r) : [...s.deleted, r] });
  };
  const startEdit = (r: number, c: number) => {
    if (!canEdit(r, c)) return;
    const v = changed(r, c);
    const base = v !== undefined ? v : isNew(r) ? "" : loaded[r][c] === null ? "" : display(loaded[r][c]);
    setEditing({ row: r, col: c, text: base ?? "" });
  };
  const showSnack = useApp((s) => s.showSnack);
  const [selected, setSelected] = useState<Selection>(null);
  // From the loaded rows only: adding a new row must not reset widths or the selection.
  const initial = useMemo(() => columns.map((c, i) => autoWidth(c, loaded, i)), [columns, loaded]);
  const [widths, setWidths] = useState(initial);
  // A new result starts with fresh widths and no selection.
  useEffect(() => {
    setWidths(initial);
    setSelected(null);
  }, [initial]);
  const virtualizer = useVirtualizer({
    count: rows.length,
    getScrollElement: () => scroller.current,
    estimateSize: () => ROW_HEIGHT,
    overscan: 20,
  });
  // A row just added with "+ Row" is scrolled into view, with its first editable cell open.
  const insertedCount = useRef(inserted.length);
  useEffect(() => {
    const added = inserted.length > insertedCount.current;
    insertedCount.current = inserted.length;
    if (!added) return;
    const r = rows.length - 1;
    virtualizer.scrollToIndex(r, { align: "end" });
    const c = edit?.columns.findIndex(Boolean) ?? -1;
    setSelected({ row: r, col: c >= 0 ? c : null });
    if (c >= 0) startEdit(r, c);
  }, [inserted.length]); // eslint-disable-line react-hooks/exhaustive-deps
  const items = virtualizer.getVirtualItems();
  const top = items.length ? items[0].start : 0;
  const bottom = items.length ? virtualizer.getTotalSize() - items[items.length - 1].end : 0;

  const startResize = (index: number, e: React.PointerEvent) => {
    e.preventDefault();
    e.stopPropagation();
    const startX = e.clientX;
    const startWidth = widths[index];
    const move = (ev: PointerEvent) => {
      const w = Math.max(MIN_WIDTH, startWidth + ev.clientX - startX);
      setWidths((ws) => ws.map((x, i) => (i === index ? w : x)));
    };
    const up = () => { window.removeEventListener("pointermove", move); window.removeEventListener("pointerup", up); };
    window.addEventListener("pointermove", move);
    window.addEventListener("pointerup", up);
  };
  const fit = (index: number) => {
    const w = autoWidth(columns[index], rows, index, rows.length);
    setWidths((ws) => ws.map((x, i) => (i === index ? w : x)));
  };

  const copySelection = () => {
    if (!selected) return;
    const row = rows[selected.row];
    void copyText(selected.col === null ? toTsv(row) : display(row[selected.col]));
    showSnack("content_copy", t(selected.col === null ? "grid.copied.row" : "grid.copied.cell"));
  };

  const onKeyDown = (e: React.KeyboardEvent) => {
    if ((e.metaKey || e.ctrlKey) && e.key.toLowerCase() === "c") {
      e.preventDefault();
      copySelection();
      return;
    }
    if (!selected) return;
    if (edit && e.key === "Enter" && selected.col !== null) {
      e.preventDefault();
      startEdit(selected.row, selected.col);
      return;
    }
    if (edit && (e.key === "Delete" || e.key === "Backspace") && selected.col === null && edit.columns.some(Boolean)) {
      e.preventDefault();
      toggleDelete(selected.row);
      return;
    }
    const move: Record<string, [number, number]> = { ArrowUp: [-1, 0], ArrowDown: [1, 0], ArrowLeft: [0, -1], ArrowRight: [0, 1] };
    const d = move[e.key];
    if (!d) return;
    e.preventDefault();
    const row = Math.min(rows.length - 1, Math.max(0, selected.row + d[0]));
    const col = selected.col === null ? (d[1] > 0 ? 0 : null) : Math.min(columns.length - 1, Math.max(0, selected.col + d[1]));
    setSelected({ row, col: d[1] < 0 && selected.col === 0 ? null : col });
    virtualizer.scrollToIndex(row);
  };

  return (
    <div className="grid-wrap" ref={scroller} tabIndex={0} onKeyDown={onKeyDown} role="grid"
      aria-rowcount={rows.length + 1} aria-colcount={columns.length + 1}>
      <table className="grid fixed" style={{ width: rnWidth + widths.reduce((a, b) => a + b, 0) }}>
        <colgroup>
          <col style={{ width: rnWidth }} />
          {widths.map((w, i) => <col key={i} style={{ width: w }} />)}
        </colgroup>
        <thead>
          <tr>
            <th className="rn">#</th>
            {columns.map((c, i) => (
              <th key={i} title={`${c.name} · ${c.type}`}>
                <span className="th-name">{c.name}</span><span className="ty">{c.type}</span>
                <span className="resize" role="separator" aria-orientation="vertical" aria-label={t("grid.resize")}
                  onPointerDown={(e) => startResize(i, e)} onDoubleClick={() => fit(i)} />
              </th>
            ))}
          </tr>
        </thead>
        <tbody>
          {top > 0 && <tr aria-hidden="true" style={{ height: top }} />}
          {items.map((item) => {
            const r = item.index;
            const row = rows[r];
            const rowSelected = selected?.row === r && selected.col === null;
            const deleted = !!edit?.state.deleted.includes(r);
            return (
              <tr key={r} className={[rowSelected ? "sel" : "", deleted ? "deleted" : "", isNew(r) ? "inserted" : ""].join(" ")}
                aria-rowindex={r + 2} style={{ height: ROW_HEIGHT }}>
                <td className="rn" onClick={() => setSelected({ row: r, col: null })}>{isNew(r) ? "+" : firstRow + r + 1}</td>
                {row.map((loadedValue, j) => {
                  const pending = changed(r, j);
                  const v: CellValue = pending !== undefined ? pending : loadedValue;
                  const text = isNew(r) && pending === undefined ? "DEFAULT" : display(v);
                  const long = text.length > MAX_CELL_CHARS;
                  const on = selected?.row === r && selected.col === j;
                  if (editing && editing.row === r && editing.col === j) {
                    const finish = (value: string | null) => {
                      // A new row's cell left empty stays DEFAULT rather than becoming ''.
                      if (!(isNew(r) && pending === undefined && value === "")) commit(r, j, value);
                      setEditing(null);
                      scroller.current?.focus();
                    };
                    return (
                      <td key={j} className="cell-edit">
                        <input autoFocus value={editing.text} aria-label={columns[j].name} onFocus={(e) => e.target.select()}
                          onChange={(e) => setEditing({ ...editing, text: e.target.value })}
                          onBlur={() => finish(editing.text)}
                          onKeyDown={(e) => {
                            e.stopPropagation();
                            if (e.key === "Enter") { e.preventDefault(); finish(editing.text); }
                            else if (e.key === "Escape") { e.preventDefault(); setEditing(null); scroller.current?.focus(); }
                            else if (e.key === "Backspace" && (e.metaKey || e.ctrlKey)) { e.preventDefault(); finish(null); }
                          }} />
                      </td>
                    );
                  }
                  return (
                    <td key={j} className={`${v === null && !(isNew(r) && pending === undefined) ? "null" : cellClass(v, columns[j]?.type ?? "")} ${on ? "cell-sel" : ""} ${pending !== undefined ? "dirty" : ""} ${isNew(r) && pending === undefined ? "default" : ""}`}
                      aria-selected={on || rowSelected} title={long ? text.slice(0, 4000) : undefined}
                      onClick={() => setSelected({ row: r, col: j })} onDoubleClick={() => startEdit(r, j)}>
                      {long ? `${text.slice(0, MAX_CELL_CHARS)}…` : text}
                    </td>
                  );
                })}
              </tr>
            );
          })}
          {bottom > 0 && <tr aria-hidden="true" style={{ height: bottom }} />}
        </tbody>
      </table>
    </div>
  );
}
