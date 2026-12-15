// Save a console's SQL as a saved query, or edit one (ADR-0022). Saving never runs anything.
import { useEffect, useState } from "react";
import type { ApiError } from "../../api";
import { Dialog } from "../../components/Dialog";
import { Icon } from "../../components/Icon";
import { t } from "../../i18n";
import { useApp } from "../../state/store";
import { changesData, kindOf } from "./kind";
import { paramNames } from "./params";

interface Props {
  sql: string;
  connectionId: string | null;
  id: string | null;
  tabId?: string;
}

export function SaveQueryDialog({ sql, connectionId, id, tabId }: Props) {
  const { closeDialog, saveQuery, showSnack, saved, loadSaved } = useApp();
  useEffect(() => { void loadSaved(); }, [loadSaved]);
  const list = saved?.status === "ready" ? saved.data : [];
  const existing = id ? list.find((q) => q.id === id) : undefined;
  const [name, setName] = useState("");
  const [folder, setFolder] = useState("");
  const [description, setDescription] = useState("");
  const [asNew, setAsNew] = useState(false);
  const [kind, setKind] = useState<string | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  // Fill the form once the existing query is known.
  useEffect(() => {
    if (!existing) return;
    setName(existing.name);
    setFolder(existing.folder);
    setDescription(existing.description ?? "");
  }, [existing]);
  const engine = useApp((s) => s.workspace.connections.find((c) => c.id === connectionId)?.engine);
  useEffect(() => { void kindOf(sql, engine).then(setKind); }, [sql, engine]);

  const folders = [...new Set(list.map((q) => q.folder).filter(Boolean))];
  const params = paramNames(sql);
  const updating = !!existing && !asNew;

  const save = async () => {
    setBusy(true);
    setError(null);
    try {
      const q = await saveQuery({
        id: updating ? existing!.id : null, name, folder, description: description || null, sql, kind,
        connectionId: connectionId ?? existing?.connectionId ?? null,
      });
      if (tabId) useApp.setState({ tabs: useApp.getState().tabs.map((x) => (x.id === tabId ? { ...x, savedId: q.id } : x)) });
      closeDialog();
      showSnack("bookmark_added", t(updating ? "saved.updated" : "saved.created", { name: q.name }));
    } catch (e) {
      setError((e as ApiError).message ?? String(e));
      setBusy(false);
    }
  };

  return (
    <Dialog icon={<Icon name="bookmark_add" />} title={t(existing ? "saved.title.edit" : "saved.title.new")} onClose={closeDialog}
      actions={<>
        {existing && <label className="muted" style={{ marginRight: "auto", display: "flex", gap: 6, alignItems: "center", fontSize: 13 }}>
          <input type="checkbox" checked={asNew} onChange={(e) => setAsNew(e.target.checked)} />{t("saved.asNew")}</label>}
        <button className="btn" onClick={closeDialog}>{t("common.cancel")}</button>
        <button className="btn filled" disabled={!name.trim() || busy} onClick={() => void save()}>{t(updating ? "saved.update" : "common.save")}</button>
      </>}>
      <div className="tf"><label htmlFor="sq-name">{t("saved.name")}</label>
        <input id="sq-name" value={name} onChange={(e) => setName(e.target.value)} placeholder={t("saved.name.placeholder")}
          onKeyDown={(e) => { if (e.key === "Enter" && name.trim()) void save(); }} />
      </div>
      <div className="tf"><label htmlFor="sq-folder">{t("saved.folder")}</label>
        <input id="sq-folder" list="sq-folders" value={folder} onChange={(e) => setFolder(e.target.value)} placeholder={t("saved.folder.placeholder")} />
        <datalist id="sq-folders">{folders.map((f) => <option key={f} value={f} />)}</datalist>
      </div>
      <div className="tf"><label htmlFor="sq-desc">{t("saved.description")}</label>
        <input id="sq-desc" value={description} onChange={(e) => setDescription(e.target.value)} />
      </div>
      <pre className="sq-preview">{sql}</pre>
      <div className="muted" style={{ fontSize: 12, display: "flex", gap: 8, flexWrap: "wrap", alignItems: "center" }}>
        {kind && <span className={`kind-tag ${changesData(kind) ? "danger" : ""}`}>{kind.toUpperCase()}</span>}
        {params.length > 0 ? t("saved.params", { names: params.map((p) => `:${p}`).join(", ") }) : t("saved.noParams")}
      </div>
      {error && <div className="note-box warn" role="alert"><Icon name="error" /><div>{error}</div></div>}
    </Dialog>
  );
}
