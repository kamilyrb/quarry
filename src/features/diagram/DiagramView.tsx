// ER diagram of one schema (ADR-0020): tables as boxes, foreign keys as arrows, placed by ELK.
// Read-only: it only shows the catalog; nothing here runs SQL against the user's data.
import { useEffect, useMemo, useRef, useState } from "react";
import type { Connection, SchemaGraph } from "../../api";
import { Icon } from "../../components/Icon";
import { t } from "../../i18n";
import { useApp } from "../../state/store";
import { buildDiagram, HEADER, MAX_TABLES, nameRoom, ROW, selectTables, shortType, type ColumnMode } from "./graph";

const clip = (s: string, room: number) => (s.length > room ? `${s.slice(0, room - 1)}…` : s);
import { layout, type Placed } from "./layout";

interface View { x: number; y: number; k: number }

export function DiagramView({ connection, schema }: { connection: Connection; schema: string }) {
  const key = `${connection.id}:${schema}`;
  const graph = useApp((s) => s.graphs[key]);
  const loadGraph = useApp((s) => s.loadGraph);
  useEffect(() => { void loadGraph(connection.id, schema); }, [connection.id, schema, loadGraph]);

  return (
    <div className="v-diagram">
      {!graph || graph.status === "loading"
        ? <><Toolbar schema={schema} onRefresh={() => {}} /><div className="empty"><div><Icon name="progress_activity" /> {t("schema.loading")}</div></div></>
        : graph.status === "error"
          ? <><Toolbar schema={schema} onRefresh={() => void loadGraph(connection.id, schema, true)} />
              <div className="empty"><div><Icon name="error" style={{ color: "var(--error)" }} /><b>{t("diagram.error")}</b><br /><span style={{ fontSize: 12 }}>{graph.error.message}</span></div></div></>
          : <Diagram connection={connection} graph={graph.data} onRefresh={() => void loadGraph(connection.id, schema, true)} />}
    </div>
  );
}

function Toolbar({ schema, onRefresh, children }: { schema: string; onRefresh: () => void; children?: React.ReactNode }) {
  return (
    <div className="toolbar">
      <Icon name="schema" style={{ color: "var(--on-surface-var)" }} /><b>{schema}</b>
      {children}
      <span className="sp" />
      <button className="icon-btn" title={t("diagram.refresh")} aria-label={t("diagram.refresh")} onClick={onRefresh}><Icon name="refresh" /></button>
    </div>
  );
}

function Diagram({ connection, graph, onRefresh }: { connection: Connection; graph: SchemaGraph; onRefresh: () => void }) {
  const openStructure = useApp((s) => s.openStructure);
  const [focus, setFocus] = useState<string | null>(null);
  const [focusText, setFocusText] = useState("");
  const [depth, setDepth] = useState(1);
  const [mode, setMode] = useState<ColumnMode>("all");
  const [selected, setSelected] = useState<string | null>(null);
  const [placed, setPlaced] = useState<Placed | null>(null);
  const [view, setView] = useState<View>({ x: 0, y: 0, k: 1 });
  const box = useRef<HTMLDivElement>(null);
  const drag = useRef<{ x: number; y: number; vx: number; vy: number } | null>(null);

  const selection = useMemo(() => selectTables(graph, focus, depth), [graph, focus, depth]);
  const diagram = useMemo(() => buildDiagram(graph, selection.tables, mode), [graph, selection, mode]);

  useEffect(() => {
    let live = true;
    if (!diagram.nodes.length) { setPlaced(null); return; }
    void layout(diagram.nodes, diagram.edges).then((p) => {
      if (!live) return;
      setPlaced(p);
      setView(fit(p, box.current));
    });
    return () => { live = false; };
  }, [diagram]);

  const pickFocus = (name: string) => {
    const match = graph.tables.find((x) => x.name === name.trim());
    setFocus(match ? match.name : null);
    setFocusText(match ? match.name : name);
    setSelected(match ? `${graph.schema}.${match.name}` : null);
  };
  const zoom = (factor: number, cx?: number, cy?: number) => setView((v) => {
    const rect = box.current?.getBoundingClientRect();
    const px = cx ?? (rect ? rect.width / 2 : 0), py = cy ?? (rect ? rect.height / 2 : 0);
    const k = Math.min(3, Math.max(0.1, v.k * factor));
    return { k, x: px - ((px - v.x) * k) / v.k, y: py - ((py - v.y) * k) / v.k };
  });
  const near = (id: string) => !selected || id === selected
    || diagram.edges.some((e) => (e.source === selected && e.target === id) || (e.target === selected && e.source === id));
  const selectedTable = selected ? graph.tables.find((x) => `${graph.schema}.${x.name}` === selected) : undefined;

  return (
    <>
      <Toolbar schema={graph.schema} onRefresh={onRefresh}>
        <span className="muted" style={{ fontSize: 12 }}>
          {t("diagram.count", { shown: selection.tables.length, total: graph.tables.length, fks: diagram.edges.length })}</span>
        <span className="div" />
        <div className="field" style={{ margin: 0, height: 30, width: 200 }}><Icon name="center_focus_strong" small />
          <input list={`diagram-tables-${graph.schema}`} value={focusText} placeholder={t("diagram.focus")} aria-label={t("diagram.focus")}
            onChange={(e) => { setFocusText(e.target.value); if (graph.tables.some((x) => x.name === e.target.value)) pickFocus(e.target.value); }}
            onKeyDown={(e) => { if (e.key === "Enter") pickFocus(focusText); }} />
          {focus && <button className="icon-btn" style={{ width: 22, height: 22 }} aria-label={t("common.clear")} title={t("common.clear")}
            onClick={() => { setFocus(null); setFocusText(""); setSelected(null); }}><Icon name="close" small /></button>}
          <datalist id={`diagram-tables-${graph.schema}`}>{graph.tables.map((x) => <option key={x.oid} value={x.name} />)}</datalist>
        </div>
        {focus && (
          <div className="seg" title={t("diagram.depth")}>
            {[1, 2, 3].map((d) => <button key={d} className={depth === d ? "on" : ""} onClick={() => setDepth(d)}>{d}</button>)}
          </div>
        )}
        <div className="seg">
          <button className={mode === "all" ? "on" : ""} onClick={() => setMode("all")}>{t("diagram.columns.all")}</button>
          <button className={mode === "keys" ? "on" : ""} onClick={() => setMode("keys")}>{t("diagram.columns.keys")}</button>
        </div>
        {selectedTable && <>
          <span className="div" />
          {focus !== selectedTable.name && <button className="btn tonal" onClick={() => pickFocus(selectedTable.name)}><Icon name="center_focus_strong" small />{t("diagram.focusHere")}</button>}
          <button className="btn tonal" onClick={() => openStructure(connection.id, { oid: selectedTable.oid, schema: graph.schema, name: selectedTable.name })}>
            <Icon name="view_column" small />{t("structure.open")}</button>
        </>}
        <span className="div" />
        <button className="icon-btn" title={t("diagram.zoomOut")} aria-label={t("diagram.zoomOut")} onClick={() => zoom(1 / 1.25)}><Icon name="zoom_out" /></button>
        <button className="icon-btn" title={t("diagram.zoomIn")} aria-label={t("diagram.zoomIn")} onClick={() => zoom(1.25)}><Icon name="zoom_in" /></button>
        <button className="icon-btn" title={t("diagram.fit")} aria-label={t("diagram.fit")} onClick={() => placed && setView(fit(placed, box.current))}><Icon name="fit_screen" /></button>
      </Toolbar>
      <div className="er" ref={box}
        onWheel={(e) => { const r = box.current!.getBoundingClientRect(); zoom(Math.exp(-e.deltaY * 0.0015), e.clientX - r.left, e.clientY - r.top); }}
        onPointerDown={(e) => { if (e.button === 0) { drag.current = { x: e.clientX, y: e.clientY, vx: view.x, vy: view.y }; (e.target as Element).setPointerCapture?.(e.pointerId); } }}
        onPointerMove={(e) => { const d = drag.current; if (d) setView((v) => ({ ...v, x: d.vx + e.clientX - d.x, y: d.vy + e.clientY - d.y })); }}
        onPointerUp={(e) => {
          const d = drag.current;
          drag.current = null;
          // A click on the background (no drag) clears the selection.
          if (d && Math.abs(e.clientX - d.x) + Math.abs(e.clientY - d.y) < 4 && (e.target as Element).tagName === "svg") setSelected(null);
        }}>
        {selection.tooMany && !focus && (
          <div className="empty"><div><Icon name="account_tree" /><b>{t("diagram.tooMany.title", { count: graph.tables.length })}</b><br />
            <span style={{ fontSize: 12 }}>{t("diagram.tooMany.body", { max: MAX_TABLES })}</span></div></div>
        )}
        {!selection.tooMany && graph.tables.length === 0 && <div className="empty"><div>{t("diagram.empty")}</div></div>}
        {placed && (
          <svg width="100%" height="100%">
            <defs>
              <marker id="er-arrow" viewBox="0 0 10 10" refX="9" refY="5" markerWidth="7" markerHeight="7" orient="auto-start-reverse">
                <path d="M0 0L10 5L0 10z" fill="var(--on-surface-var)" />
              </marker>
              <marker id="er-arrow-on" viewBox="0 0 10 10" refX="9" refY="5" markerWidth="7" markerHeight="7" orient="auto-start-reverse">
                <path d="M0 0L10 5L0 10z" fill="var(--primary)" />
              </marker>
            </defs>
            <g transform={`translate(${view.x},${view.y}) scale(${view.k})`}>
              {placed.edges.map((e) => {
                const on = !!selected && (e.source === selected || e.target === selected);
                return (
                  <path key={e.id} d={e.points.map((p, i) => `${i ? "L" : "M"}${p.x} ${p.y}`).join(" ")} fill="none"
                    stroke={on ? "var(--primary)" : "var(--outline)"} strokeWidth={on ? 2 : 1.3} opacity={selected && !on ? 0.25 : 1}
                    markerEnd={`url(#${on ? "er-arrow-on" : "er-arrow"})`}>
                    <title>{`${e.name}: ${e.label}`}</title>
                  </path>
                );
              })}
              {placed.nodes.map((n) => (
                <g key={n.id} transform={`translate(${n.x},${n.y})`} opacity={near(n.id) ? 1 : 0.3}
                  style={{ cursor: n.table ? "pointer" : "default" }}
                  onPointerDown={(e) => e.stopPropagation()}
                  onClick={() => n.table && setSelected(n.id === selected ? null : n.id)}
                  onDoubleClick={() => n.table && openStructure(connection.id, { oid: n.table.oid, schema: graph.schema, name: n.table.name })}>
                  <rect width={n.width} height={n.height} rx={10} fill="var(--surface-low)"
                    stroke={n.id === selected ? "var(--primary)" : "var(--outline-var)"} strokeWidth={n.id === selected ? 2 : 1}
                    strokeDasharray={n.table ? undefined : "5 4"} />
                  <path d={`M0 10a10 10 0 0 1 10-10h${n.width - 20}a10 10 0 0 1 10 10v${HEADER - 10}H0z`}
                    fill={n.table ? "var(--primary-c)" : "var(--surface-c)"} />
                  <text x={12} y={20} className="er-title" fill={n.table ? "var(--on-primary-c)" : "var(--on-surface-var)"}>
                    {n.label}{n.table && n.table.kind !== "table" && n.table.kind !== "partitioned-table" ? ` (${t(`structure.kind.${n.table.kind}`)})` : ""}
                    <title>{n.table ? t("diagram.nodeHint") : t("diagram.external")}</title>
                  </text>
                  {n.columns.map((c, i) => (
                    <g key={c.name} transform={`translate(0,${HEADER + 6 + i * ROW})`}>
                      <text x={12} y={14} className="er-col" fill={c.primaryKey ? "#f2c94c" : c.foreignKey ? "var(--primary)" : "var(--on-surface)"}>
                        {c.primaryKey ? "◆ " : c.foreignKey ? "→ " : "   "}{clip(c.name, nameRoom(n.width, c.type))}{c.notNull ? "" : "?"}
                        <title>{`${c.name}${c.notNull ? "" : "?"} ${c.type}`}</title>
                      </text>
                      <text x={n.width - 12} y={14} className="er-col" textAnchor="end" fill="var(--syn-fn)">{shortType(c.type)}</text>
                    </g>
                  ))}
                  {n.hidden > 0 && (
                    <text x={12} y={HEADER + 6 + n.columns.length * ROW + 14} className="er-col" fill="var(--on-surface-var)">
                      {t("diagram.moreColumns", { count: n.hidden })}</text>
                  )}
                </g>
              ))}
            </g>
          </svg>
        )}
      </div>
    </>
  );
}

function fit(p: Placed, el: HTMLElement | null): View {
  const w = el?.clientWidth ?? 800, h = el?.clientHeight ?? 600, margin = 32;
  const k = Math.max(0.1, Math.min(1.2, (w - margin * 2) / Math.max(1, p.width), (h - margin * 2) / Math.max(1, p.height)));
  return { k, x: (w - p.width * k) / 2, y: Math.max(margin, (h - p.height * k) / 2) };
}
