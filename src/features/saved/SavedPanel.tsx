// Saved rail: saved queries by folder (ADR-0022). A click opens the "open in console" dialog.
import { useEffect, useState } from "react";
import type { ApiError, SavedQuery } from "../../api";
import { Icon } from "../../components/Icon";
import { t } from "../../i18n";
import { useApp } from "../../state/store";
import { changesData } from "./kind";
import { paramNames } from "./params";

export function SavedPanel() {
  const { saved, loadSaved, openDialog, deleteSaved, showSnack } = useApp();
  const [search, setSearch] = useState("");
  const [collapsed, setCollapsed] = useState<Record<string, boolean>>({});
  const [confirmDelete, setConfirmDelete] = useState<string | null>(null);
  useEffect(() => { void loadSaved(); }, [loadSaved]);

  const q = search.trim().toLowerCase();
  const list = saved?.status === "ready" ? saved.data : [];
  const shown = list.filter((x) => !q || [x.name, x.folder, x.description ?? "", x.sql].some((s) => s.toLowerCase().includes(q)));
  const folders = [...new Set(shown.map((x) => x.folder))];

  const remove = async (x: SavedQuery) => {
    setConfirmDelete(null);
    try {
      await deleteSaved(x.id);
      showSnack("delete", t("saved.deleted", { name: x.name }));
    } catch (e) {
      showSnack("error", (e as ApiError).message);
    }
  };

  return (
    <aside className="drawer">
      <div className="drawer-head">{t("saved.panel.title")}</div>
      <div className="field"><Icon name="search" small />
        <input value={search} onChange={(e) => setSearch(e.target.value)} placeholder={t("saved.search")} aria-label={t("saved.search")} />
      </div>
      <div className="drawer-body">
        {saved?.status === "error" && <div className="empty" style={{ height: "auto" }}>{saved.error.message}</div>}
        {saved?.status === "ready" && list.length === 0 && <div className="empty" style={{ height: "auto" }}>{t("saved.empty")}</div>}
        {saved?.status === "ready" && list.length > 0 && shown.length === 0 && <div className="empty" style={{ height: "auto" }}>{t("saved.noMatch")}</div>}
        {folders.map((f) => {
          const open = !!q || !collapsed[f];
          return (
            <div key={f || "(top)"}>
              {f && (
                <div className="group-lbl" role="button" tabIndex={0} style={{ cursor: "pointer", display: "flex", alignItems: "center", gap: 4 }}
                  onClick={() => setCollapsed({ ...collapsed, [f]: !collapsed[f] })}>
                  <Icon name={open ? "expand_more" : "chevron_right"} small />{f}
                </div>
              )}
              {open && shown.filter((x) => x.folder === f).map((x) => {
                const params = paramNames(x.sql);
                return (
                  <div key={x.id} className="li saved-li" role="button" tabIndex={0} title={x.description ?? undefined}
                    onClick={() => openDialog({ kind: "open-saved", id: x.id })}
                    onKeyDown={(e) => { if (e.key === "Enter") openDialog({ kind: "open-saved", id: x.id }); }}>
                    <Icon name="description" small style={{ color: "var(--primary)" }} />
                    <span className="t" style={{ color: "var(--on-surface)" }}>{x.name}
                      {params.length > 0 && <span className="muted"> · {params.map((p) => `:${p}`).join(" ")}</span>}</span>
                    <span className="r">
                      {x.kind && changesData(x.kind) && <span className="kind-tag danger">{x.kind.toUpperCase()}</span>}
                      <span className="acts" onClick={(e) => e.stopPropagation()}>
                        {confirmDelete === x.id
                          ? <>
                              <button className="chip danger" onClick={() => void remove(x)}>{t("saved.deleteConfirm")}</button>
                              <button className="icon-btn" aria-label={t("common.cancel")} title={t("common.cancel")} onClick={() => setConfirmDelete(null)}><Icon name="close" small /></button>
                            </>
                          : <>
                              <button className="icon-btn" aria-label={t("common.edit")} title={t("common.edit")}
                                onClick={() => openDialog({ kind: "save-query", sql: x.sql, connectionId: x.connectionId, id: x.id })}><Icon name="edit" small /></button>
                              <button className="icon-btn" aria-label={t("saved.delete")} title={t("saved.delete")} onClick={() => setConfirmDelete(x.id)}><Icon name="delete" small /></button>
                            </>}
                      </span>
                    </span>
                    <code>{x.sql.split("\n")[0]}</code>
                  </div>
                );
              })}
            </div>
          );
        })}
        <div className="hint" style={{ margin: 12 }}><Icon name="info" small /><div>{t("saved.panel.note")}</div></div>
      </div>
    </aside>
  );
}
