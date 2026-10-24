import { useState } from "react";
import { api, type ApiError } from "../../api";
import { Dialog } from "../../components/Dialog";
import { Icon } from "../../components/Icon";
import { t } from "../../i18n";
import { allowedParents, groupTree } from "../../safety/connection";
import { useApp } from "../../state/store";

const ICONS = ["folder", "hub", "public", "analytics", "person", "cloud", "storage", "shopping_cart", "security", "science"];

export function GroupDialog({ id, parent }: { id: string | null; parent: string | null }) {
  const { workspace, setWorkspace, closeDialog, showSnack, revealGroup } = useApp();
  const existing = id ? workspace.groups.find((g) => g.id === id) ?? null : null;
  const [name, setName] = useState(existing?.name ?? "");
  const [parentId, setParentId] = useState<string | null>(existing ? existing.parent : parent);
  const [icon, setIcon] = useState(existing?.icon ?? "folder");
  const [ssh, setSsh] = useState(existing?.sshHost ?? "");
  const [error, setError] = useState<string | null>(null);
  const [saving, setSaving] = useState(false);

  const allowed = new Set(allowedParents(workspace.groups, id).map((g) => g.id));
  const direct = id ? workspace.connections.filter((c) => c.group === id).length : 0;

  const empty = !!existing && !workspace.groups.some((g) => g.parent === id) && !workspace.connections.some((c) => c.group === id);
  const removeGroup = async () => {
    setSaving(true);
    setError(null);
    try {
      setWorkspace(await api.deleteGroup(existing!.id));
      closeDialog();
      showSnack("delete", t("delete.group.done", { name: existing!.name }));
    } catch (e) {
      setError((e as ApiError).message ?? String(e));
      setSaving(false);
    }
  };

  const save = async () => {
    setSaving(true);
    setError(null);
    try {
      const groupId = existing?.id ?? crypto.randomUUID();
      const ws = await api.upsertGroup({ id: groupId, name: name.trim(), icon, parent: parentId, sshHost: ssh.trim() || null });
      setWorkspace(ws);
      revealGroup(groupId);
      closeDialog();
      showSnack("folder", t(existing ? "group.saved.updated" : "group.saved.created"));
    } catch (e) {
      setError((e as ApiError).message ?? String(e));
      setSaving(false);
    }
  };

  return (
    <Dialog
      icon={<Icon name={existing ? "tune" : "create_new_folder"} />}
      title={t(existing ? "group.title.edit" : "group.title.new")}
      onClose={closeDialog}
      actions={<>
        {existing && (
          <button className="btn" style={{ color: "var(--error)", marginRight: "auto" }} disabled={!empty || saving}
            title={empty ? undefined : t("delete.group.notEmpty")} onClick={removeGroup}>
            <Icon name="delete" small />{t("delete.group.button")}
          </button>
        )}
        <button className="btn" onClick={closeDialog}>{t("common.cancel")}</button>
        <button className="btn filled" disabled={!name.trim() || saving} onClick={save}>{t("common.save")}</button>
      </>}
    >
      <p>{t("group.intro")}</p>
      <div className="tf"><label htmlFor="g-name">{t("group.name")}</label>
        <input id="g-name" value={name} onChange={(e) => setName(e.target.value)} placeholder={t("group.name.placeholder")} />
      </div>
      <div className="tf"><label htmlFor="g-parent">{t("group.parent")}</label>
        <select id="g-parent" value={parentId ?? ""} onChange={(e) => setParentId(e.target.value || null)}>
          <option value="">{t("group.parent.top")}</option>
          {groupTree(workspace.groups).filter(({ group }) => allowed.has(group.id)).map(({ group, depth }) => (
            <option key={group.id} value={group.id}>{" ".repeat(depth * 4)}{group.name}</option>
          ))}
        </select>
      </div>
      <div style={{ marginTop: 14, fontWeight: 600 }}>{t("group.icon")}</div>
      <div className="icons" role="radiogroup" aria-label={t("group.icon")}>
        {ICONS.map((i) => (
          <button key={i} role="radio" aria-checked={i === icon} aria-label={i} className={i === icon ? "on" : ""} onClick={() => setIcon(i)}>
            <Icon name={i} />
          </button>
        ))}
      </div>
      <div style={{ marginTop: 16, fontWeight: 600 }}>{t("group.shared")}</div>
      <div className="tf"><label htmlFor="g-ssh">{t("group.ssh")}</label>
        <input id="g-ssh" value={ssh} onChange={(e) => setSsh(e.target.value)} placeholder={t("group.ssh.placeholder")} />
        <div className="help">{t("group.ssh.help")}</div>
      </div>
      {existing && <div className="note-box"><Icon name="info" /><div>{t("group.inherits", { count: direct })}</div></div>}
      {error && <div className="note-box warn" role="alert"><Icon name="error" /><div>{error}</div></div>}
    </Dialog>
  );
}
