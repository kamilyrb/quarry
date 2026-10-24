// "Unlock writes on production" (mockup: openUnlock, ADR-0016). The backend checks every rule again.
import { useState } from "react";
import { UNLOCK_MINUTES, type ApiError, type Connection } from "../../api";
import { Dialog } from "../../components/Dialog";
import { Icon } from "../../components/Icon";
import { t } from "../../i18n";
import { useApp } from "../../state/store";

export function UnlockDialog({ connection: c }: { connection: Connection }) {
  const { closeDialog, unlock, showSnack, ensureSession } = useApp();
  const [minutes, setMinutes] = useState<number>(10);
  const [reason, setReason] = useState("");
  const [typed, setTyped] = useState("");
  const [error, setError] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  const ready = reason.trim().length > 0 && typed === c.database && !busy;

  const submit = async () => {
    setBusy(true);
    setError(null);
    try {
      await ensureSession(c.id);
      await unlock(c.id, minutes, reason.trim(), typed);
      closeDialog();
      showSnack("lock_open", t("unlock.done", { minutes }));
    } catch (e) {
      setError((e as ApiError).message ?? String(e));
      setBusy(false);
    }
  };

  return (
    <Dialog danger icon={<Icon name="lock_open" fill style={{ color: "var(--env-prod)" }} />}
      title={<span style={{ color: "var(--env-prod)" }}>{t("unlock.title")}</span>} onClose={closeDialog}
      actions={<>
        <button className="btn" onClick={closeDialog}>{t("common.cancel")}</button>
        <button className="btn danger" disabled={!ready} onClick={submit}>{t("unlock.submit", { minutes })}</button>
      </>}
    >
      <p><b>{c.name}</b> · {c.host} · {c.database}</p>
      <div className="note-box warn"><Icon name="timer" /><div>{t("unlock.explain", { minutes })}</div></div>
      <div style={{ marginTop: 14, fontWeight: 600 }} id="unlock-minutes">{t("unlock.duration")}</div>
      <div className="seg" role="radiogroup" aria-labelledby="unlock-minutes" style={{ marginTop: 6 }}>
        {UNLOCK_MINUTES.map((m) => (
          <button key={m} role="radio" aria-checked={m === minutes} className={m === minutes ? "on" : ""} onClick={() => setMinutes(m)}>
            {t("unlock.minutes", { minutes: m })}
          </button>
        ))}
      </div>
      <div className="tf"><label htmlFor="unlock-reason">{t("unlock.reason")}</label>
        <input id="unlock-reason" value={reason} onChange={(e) => setReason(e.target.value)} placeholder={t("unlock.reason.placeholder")} />
      </div>
      <div className="tf"><label htmlFor="unlock-confirm">{t("unlock.type", { database: c.database })}</label>
        <input id="unlock-confirm" value={typed} onChange={(e) => setTyped(e.target.value)} placeholder={c.database} autoComplete="off" spellCheck={false} />
      </div>
      {error && <div className="note-box warn" role="alert"><Icon name="error" /><div>{error}</div></div>}
    </Dialog>
  );
}
