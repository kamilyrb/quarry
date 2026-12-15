// Provider, model and API key of the Ask panel (ADR-0035, ADR-0036). Claude Code needs no key. The key is write-only: it goes to the OS
// keychain through the backend and never comes back to this view.
import { useState } from "react";
import { api, type ApiError, type AskSettings } from "../../api";
import { Dialog } from "../../components/Dialog";
import { Icon } from "../../components/Icon";
import { t } from "../../i18n";
import { useApp } from "../../state/store";

const MODELS = ["claude-opus-5-5", "claude-sonnet-5-5", "claude-haiku-5-5", "claude-fable-5-2"];
const DEFAULT_URL = "https://api.anthropic.com";

export function AskSettingsDialog({ settings, onSaved, onClose }: { settings: AskSettings; onSaved(s: AskSettings): void; onClose(): void }) {
  const [provider, setProvider] = useState(settings.provider);
  const cli = provider === "claude-code";
  const [model, setModel] = useState(settings.model);
  const [endpoint, setEndpoint] = useState(settings.endpoint ?? "");
  const [key, setKey] = useState("");
  const [error, setError] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  const withAccess = useApp((s) => s.workspace.connections.filter((c) => (c.aiAccess ?? "off") !== "off").length);
  // The stored key was entered for the saved address; it is not sent to another one.
  const moved = provider !== settings.provider || (!cli && (endpoint.trim().replace(/\/+$/, "") || DEFAULT_URL) !== settings.baseUrl);
  const dropsKey = moved && !cli && settings.provider === "anthropic" && settings.hasKey && !key.trim();
  const choose = (next: AskSettings["provider"]) => {
    setProvider(next);
    // Claude Code's own default model, or the API's.
    setModel(next === settings.provider ? settings.model : next === "anthropic" ? MODELS[0] : "");
  };

  const done = (s: AskSettings, message: string) => {
    onSaved(s);
    onClose();
    useApp.getState().showSnack("key", message);
  };
  const call = async (work: () => Promise<void>) => {
    setBusy(true);
    setError(null);
    try {
      await work();
    } catch (e) {
      setError((e as ApiError).message ?? String(e));
      setBusy(false);
    }
  };
  const save = () => call(async () =>
    done(await api.setAskSettings({ provider, model, endpoint: cli ? null : endpoint.trim() || null }, cli ? null : key.trim() || null), t("ask.set.saved")));
  const removeKey = () => call(async () => done(await api.deleteAskApiKey(), t("ask.set.removed")));

  return (
    <Dialog icon={<Icon name="smart_toy" />} title={t("ask.set.title")} onClose={onClose}
      actions={<>
        {settings.provider === "anthropic" && settings.hasKey && <button className="btn" disabled={busy} onClick={removeKey}>{t("ask.set.removeKey")}</button>}
        <span style={{ flex: 1 }} />
        <button className="btn" onClick={onClose}>{t("common.cancel")}</button>
        <button className="btn filled" disabled={busy || (!cli && !model.trim())} onClick={save}>{t("common.save")}</button>
      </>}
    >
      <p>{t("ask.set.intro")}</p>
      <div className="tf"><label htmlFor="ask-provider">{t("ask.set.provider")}</label>
        <select id="ask-provider" value={provider} onChange={(e) => choose(e.target.value as AskSettings["provider"])}>
          <option value="claude-code">{t("ask.provider.claude-code")}</option>
          <option value="anthropic">{t("ask.provider.anthropic")}</option>
        </select>
        <div className="help">{t(cli ? "ask.set.cliHelp" : "ask.set.apiHelp")}</div>
      </div>
      <div className="tf"><label htmlFor="ask-model">{t("ask.set.model")}</label>
        <input id="ask-model" list="ask-models" value={model} onChange={(e) => setModel(e.target.value)} autoComplete="off" spellCheck={false}
          placeholder={cli ? t("ask.model.default") : undefined} />
        <datalist id="ask-models">{MODELS.map((m) => <option key={m} value={m} />)}</datalist>
      </div>
      {!cli && <><div className="tf"><label htmlFor="ask-endpoint">{t("ask.set.endpoint")}</label>
        <input id="ask-endpoint" value={endpoint} onChange={(e) => setEndpoint(e.target.value)} placeholder={DEFAULT_URL} autoComplete="off" spellCheck={false} />
        <div className="help">{t("ask.set.endpointHelp")}</div>
      </div>
      <div className="tf"><label htmlFor="ask-key">{t("ask.set.key")}</label>
        <input id="ask-key" type="password" value={key} onChange={(e) => setKey(e.target.value)} autoComplete="off" spellCheck={false}
          placeholder={t(settings.hasKey ? "ask.set.keyStored" : "ask.set.keyMissing")} />
        <div className="help">{t("ask.set.keyHelp")}</div>
      </div></>}
      {dropsKey && <div className="note-box warn"><Icon name="key_off" /><div>{t("ask.set.dropsKey")}</div></div>}
      {moved && withAccess > 0 && <div className="note-box"><Icon name="receipt_long" /><div>{t("ask.set.audit", { count: withAccess })}</div></div>}
      {error && <div className="note-box warn" role="alert"><Icon name="error" /><div>{error}</div></div>}
    </Dialog>
  );
}
