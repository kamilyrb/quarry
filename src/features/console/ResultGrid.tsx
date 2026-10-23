// Virtualized result table (ADR-0013): TanStack Virtual for rows, our own <table> for everything else.
import { useVirtualizer } from "@tanstack/react-virtual";
import { useRef, useState } from "react";
import type { CellValue, Column } from "../../api";

const ROW_HEIGHT = 28;
const NUMERIC = new Set(["int2", "int4", "int8", "float4", "float8", "numeric", "money", "oid"]);
const MAX_CELL_CHARS = 300;

function display(v: CellValue): string {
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

export function ResultGrid({ columns, rows }: { columns: Column[]; rows: CellValue[][] }) {
  const scroller = useRef<HTMLDivElement>(null);
  const [selected, setSelected] = useState<number | null>(null);
  const virtualizer = useVirtualizer({
    count: rows.length,
    getScrollElement: () => scroller.current,
    estimateSize: () => ROW_HEIGHT,
    overscan: 20,
  });
  const items = virtualizer.getVirtualItems();
  const top = items.length ? items[0].start : 0;
  const bottom = items.length ? virtualizer.getTotalSize() - items[items.length - 1].end : 0;

  return (
    <div className="grid-wrap" ref={scroller}>
      <table className="grid" aria-rowcount={rows.length + 1}>
        <thead>
          <tr>
            <th className="rn">#</th>
            {columns.map((c, i) => <th key={i}>{c.name}<span className="ty">{c.type}</span></th>)}
          </tr>
        </thead>
        <tbody>
          {top > 0 && <tr aria-hidden="true" style={{ height: top }} />}
          {items.map((item) => {
            const row = rows[item.index];
            return (
              <tr key={item.index} className={selected === item.index ? "sel" : ""} onClick={() => setSelected(item.index)}
                aria-rowindex={item.index + 2} style={{ height: ROW_HEIGHT }}>
                <td className="rn">{item.index + 1}</td>
                {row.map((v, j) => {
                  const text = display(v);
                  const long = text.length > MAX_CELL_CHARS;
                  return (
                    <td key={j} className={cellClass(v, columns[j]?.type ?? "")} title={long ? text.slice(0, 4000) : undefined}>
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
