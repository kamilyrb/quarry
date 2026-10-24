// Virtualized result table (ADR-0013): TanStack Virtual for rows, our own <table> for everything else.
// Column widths are fixed (measured once from a sample), so they never jump while scrolling.
import { useVirtualizer } from "@tanstack/react-virtual";
import { useEffect, useMemo, useRef, useState } from "react";
import type { CellValue, Column } from "../../api";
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

async function copyText(text: string) {
  try {
    await navigator.clipboard.writeText(text);
  } catch {
    // Older webviews: fall back to a temporary textarea.
    const ta = document.createElement("textarea");
    ta.value = text;
    document.body.appendChild(ta);
    ta.select();
    document.execCommand("copy");
    ta.remove();
  }
}

/** `col === null` selects the whole row. */
type Selection = { row: number; col: number | null } | null;

export function ResultGrid({ columns, rows }: { columns: Column[]; rows: CellValue[][] }) {
  const scroller = useRef<HTMLDivElement>(null);
  const showSnack = useApp((s) => s.showSnack);
  const [selected, setSelected] = useState<Selection>(null);
  const initial = useMemo(() => columns.map((c, i) => autoWidth(c, rows, i)), [columns, rows]);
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
      <table className="grid fixed" style={{ width: RN_WIDTH + widths.reduce((a, b) => a + b, 0) }}>
        <colgroup>
          <col style={{ width: RN_WIDTH }} />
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
            const row = rows[item.index];
            const rowSelected = selected?.row === item.index && selected.col === null;
            return (
              <tr key={item.index} className={rowSelected ? "sel" : ""} aria-rowindex={item.index + 2} style={{ height: ROW_HEIGHT }}>
                <td className="rn" onClick={() => setSelected({ row: item.index, col: null })}>{item.index + 1}</td>
                {row.map((v, j) => {
                  const text = display(v);
                  const long = text.length > MAX_CELL_CHARS;
                  const on = selected?.row === item.index && selected.col === j;
                  return (
                    <td key={j} className={`${cellClass(v, columns[j]?.type ?? "")} ${on ? "cell-sel" : ""}`}
                      aria-selected={on || rowSelected} title={long ? text.slice(0, 4000) : undefined}
                      onClick={() => setSelected({ row: item.index, col: j })}>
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
