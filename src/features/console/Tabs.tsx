import { Icon } from "../../components/Icon";
import { t, type MessageKey } from "../../i18n";
import { envColor } from "../../safety/environment";
import { useApp } from "../../state/store";
import { forgetEditorState } from "./SqlEditor";

/** Console tabs; each carries its connection's environment colour and, on prod, a PROD tag (ADR-0004). */
export function Tabs() {
  const { tabs, activeTabId, activateTab, closeTab, openConsole, workspace, activeConnectionId } = useApp();
  return (
    <div className="tabs" role="tablist">
      {tabs.map((tab) => {
        const c = workspace.connections.find((x) => x.id === tab.connectionId);
        if (!c) return null;
        return (
          <div key={tab.id} role="tab" aria-selected={tab.id === activeTabId} tabIndex={0}
            className={`tab ${tab.id === activeTabId ? "on" : ""}`} style={{ "--c": envColor(c.env) } as React.CSSProperties}
            onClick={() => activateTab(tab.id)} onKeyDown={(e) => { if (e.key === "Enter") activateTab(tab.id); }}>
            <Icon name={tab.kind === "structure" ? "view_column" : tab.kind === "diagram" ? "schema" : tab.kind === "health" ? "monitor_heart" : "terminal"} />{tab.title}
            <span className="tag">{c.env === "prod" ? `${t(`env.${c.env}` as MessageKey)} · ${c.name}` : c.name}</span>
            <button className="x" aria-label={t("tabs.close")} title={t("tabs.close")}
              onClick={(e) => { e.stopPropagation(); forgetEditorState(tab.id); closeTab(tab.id); }}>
              <Icon name="close" small />
            </button>
          </div>
        );
      })}
      {activeConnectionId && (
        <button className="icon-btn tab-add" title={t("tabs.new")} aria-label={t("tabs.new")}
          onClick={() => openConsole(activeConnectionId, { forceNew: true })}>
          <Icon name="add" />
        </button>
      )}
    </div>
  );
}
