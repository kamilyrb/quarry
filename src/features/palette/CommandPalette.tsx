// ⌘K command palette (ADR-0023): jump to connections, tables, saved queries, diagrams, health views and
// general actions. Every entry opens or focuses something; none runs SQL.
import { useEffect, useMemo, useRef, useState } from "react";
import { Icon } from "../../components/Icon";
import { t, type MessageKey } from "../../i18n";
import { envColor, groupPath } from "../../safety/environment";
import { supports, useApp, type Rail } from "../../state/store";
import { buildItems, rank, type Item } from "./items";

const RAILS: [Rail, string, MessageKey][] = [
  ["explorer", "account_tree", "rail.explorer"], ["saved", "bookmark", "rail.saved"], ["history", "history", "rail.history"],
  ["diagram", "schema", "rail.diagram"], ["insights", "monitoring", "rail.insights"],
];

export function CommandPalette() {
  const s = useApp();
  const [query, setQuery] = useState("");
  const [index, setIndex] = useState(0);
  const list = useRef<HTMLDivElement>(null);
  useEffect(() => { void s.loadSaved(); }, []); // eslint-disable-line react-hooks/exhaustive-deps

  const close = () => s.setPalette(false);
  const items = useMemo(() => {
    const active = s.activeConnectionId;
    const general = [
      ...(active ? [{ id: "new-console", label: t("palette.newConsole"), icon: "add", run: () => s.openConsole(active, { forceNew: true }) },
        { id: "refresh", label: t("schema.refresh"), icon: "refresh", run: () => void s.loadSchema(active, true) }] : []),
      { id: "new-connection", label: t("explorer.newConnection"), icon: "add_link", run: () => s.openDialog({ kind: "connection", id: null, group: null }) },
      ...RAILS.map(([rail, icon, label]) => ({ id: `rail:${rail}`, label: t("palette.goTo", { place: t(label) }), icon, run: () => s.setRail(rail) })),
      { id: "theme", label: t("theme.toggle"), icon: "contrast", run: s.toggleTheme },
    ];
    return buildItems(
      { connections: s.workspace.connections, groupPath: (g) => groupPath(s.workspace.groups, g), schemas: s.schemas,
        saved: s.saved?.status === "ready" ? s.saved.data : [], activeConnectionId: active,
        supports: (c, capability) => supports(s.engines, c, capability) },
      {
        openConsole: (id) => s.selectConnection(id),
        openStructure: (id, r) => s.openStructure(id, { oid: r.oid, schema: r.schema, name: r.name }),
        openDiagram: (id, schema) => s.openDiagram(id, schema),
        openHealth: (id) => s.openHealth(id),
        openSaved: (id) => s.openDialog({ kind: "open-saved", id }),
        general,
      },
    );
  }, [s]);
  const shown = useMemo(() => rank(items, query), [items, query]);
  useEffect(() => setIndex(0), [query]);
  useEffect(() => { list.current?.querySelector<HTMLElement>(`[data-i="${index}"]`)?.scrollIntoView({ block: "nearest" }); }, [index]);

  const pick = (item: Item | undefined) => {
    if (!item) return;
    close();
    item.run();
  };
  const onKey = (e: React.KeyboardEvent) => {
    if (e.key === "ArrowDown") { e.preventDefault(); setIndex((i) => Math.min(shown.length - 1, i + 1)); }
    else if (e.key === "ArrowUp") { e.preventDefault(); setIndex((i) => Math.max(0, i - 1)); }
    else if (e.key === "Enter") { e.preventDefault(); pick(shown[index]); }
    else if (e.key === "Escape") { e.preventDefault(); close(); }
  };
  const loadedSchemas = Object.values(s.schemas).some((x) => x.status === "ready");

  return (
    <div className="scrim show palette-scrim" onMouseDown={(e) => { if (e.target === e.currentTarget) close(); }}>
      <div className="palette" role="dialog" aria-modal="true" aria-label={t("palette.title")}>
        <div className="palette-input"><Icon name="search" />
          <input autoFocus value={query} onChange={(e) => setQuery(e.target.value)} onKeyDown={onKey} placeholder={t("search.placeholder")}
            role="combobox" aria-expanded="true" aria-controls="palette-list" aria-activedescendant={shown[index] ? `pi-${index}` : undefined} />
          <kbd>esc</kbd>
        </div>
        <div className="palette-list" id="palette-list" role="listbox" ref={list}>
          {shown.length === 0 && <div className="muted" style={{ padding: 16 }}>{t("palette.none")}</div>}
          {shown.map((item, i) => (
            <div key={item.id} id={`pi-${i}`} data-i={i} role="option" aria-selected={i === index} className={`palette-item ${i === index ? "on" : ""}`}
              onMouseMove={() => setIndex(i)} onClick={() => pick(item)}>
              <Icon name={item.icon} small />
              <span className="lbl">{item.label}</span>
              {item.detail && <span className="muted detail">{item.detail}</span>}
              <span className="sp" />
              {item.env && <span className="env-tag" style={{ color: envColor(item.env), borderColor: envColor(item.env) }}>{t(`env.${item.env}` as MessageKey)}</span>}
              <span className="kind">{t(`palette.kind.${item.kind}` as MessageKey)}</span>
            </div>
          ))}
        </div>
        {!loadedSchemas && <div className="palette-foot muted">{t("palette.tablesNote")}</div>}
      </div>
    </div>
  );
}
