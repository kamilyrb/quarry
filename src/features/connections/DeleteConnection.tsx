// Deleting a connection (ADR-0017): prod / read-only connections need their name typed, like other
// protected changes. The backend checks again, closes the session and removes the keychain password.
import { useState } from "react";
import { api, type ApiError, type Connection } from "../../api";
import { Dialog } from "../../components/Dialog";
import { Icon } from "../../components/Icon";
import { t, type MessageKey } from "../../i18n";
import { opensReadOnly } from "../../safety/connection";
import { envColor } from "../../safety/environment";
import { useApp } from "../../state/store";
import { forgetEditorState } from "../console/SqlEditor";

export function DeleteConnection({ connection: c, onCancel }: { connection: Connection; onCancel(): void }) {
  const { setWorkspace, closeDialog, showSnack, forgetConnection, tabs } = useApp();
  const protectedConn = opensReadOnly(c);
  const [typed, setTyped] = useState("");
  const [error, setError] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  const ready = (!protectedConn || typed === c.name) && !busy;
  const openTabs = tabs.filter((x) => x.connectionId === c.id);

  const remove = async () => {
    setBusy(true);
    setError(null);
    try {
      const ws = await api.deleteConnection(c.id, protectedConn ? typed : null);
      openTabs.forEach((x) => forgetEditorState(x.id));
      forgetConnection(c.id);
      setWorkspace(ws);
      closeDialog();
      showSnack("delete", t("delete.conn.done", { name: c.name }));
    } catch (e) {
      // Part of it may have happened: if the connection is gone, clean up as on success.
      const ws = await api.getWorkspace().catch(() => null);
      if (ws && !ws.connections.some((x) => x.id === c.id)) {
        openTabs.forEach((x) => forgetEditorState(x.id));
        forgetConnection(c.id);
        setWorkspace(ws);
        closeDialog();
        showSnack("delete", t("delete.conn.done", { name: c.name }));
        return;
      }
      setError((e as ApiError).message ?? String(e));
      setBusy(false);
    }
  };

  const color = envColor(c.env);
  return (
    <Dialog danger={protectedConn} icon={<Icon name="delete" style={{ color: "var(--error)" }} />} title={t("delete.conn.title")} onClose={onCancel}
      actions={<>
        <button className="btn" onClick={onCancel}>{t("common.back")}</button>
        <button className="btn danger" disabled={!ready} onClick={remove}>{t("delete.conn.submit")}</button>
      </>}
    >
      <p><span className="env-tag" style={{ color, borderColor: color }}>{t(`env.${c.env}` as MessageKey)}</span>{" "}
        <b>{c.name}</b> · {c.host} · {c.database}</p>
      <ul style={{ margin: "10px 0", paddingLeft: 20 }}>
        <li>{t("delete.conn.password")}</li>
        {openTabs.length > 0 && <li>{t("delete.conn.tabs", { count: openTabs.length })}</li>}
        <li>{t("delete.conn.audit")}</li>
      </ul>
      {protectedConn && (
        <div className="tf"><label htmlFor="delete-confirm">{t("confirm.type", { name: c.name })}</label>
          <input id="delete-confirm" value={typed} onChange={(e) => setTyped(e.target.value)} placeholder={c.name} autoComplete="off" spellCheck={false} />
        </div>
      )}
      {error && <div className="note-box warn" role="alert"><Icon name="error" /><div>{error}</div></div>}
    </Dialog>
  );
}
