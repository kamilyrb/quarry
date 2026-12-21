// What models are doing with connections right now, for the Explorer's markers. Display only.
import { useEffect } from "react";
import { create } from "zustand";
import { api, type AiActivity } from "../../api";
import { t } from "../../i18n";

export const useAiActivity = create<{ byId: Record<string, AiActivity> }>(() => ({ byId: {} }));

/** Keeps the activity fresh while the caller is mounted. */
export function useAiActivityPolling() {
  useEffect(() => {
    let alive = true;
    const load = () => api.getAiActivity().then(
      (list) => { if (alive) useAiActivity.setState({ byId: Object.fromEntries(list.map((a) => [a.connectionId, a])) }); },
      () => {}, // a marker that cannot refresh keeps its last state
    );
    void load();
    const timer = setInterval(load, 3000);
    return () => { alive = false; clearInterval(timer); };
  }, []);
}

/** "now", "3 min ago", "2 h ago", or null when it is older than a day (not worth a marker). */
export function ago(iso: string, now: number): string | null {
  const min = Math.floor((now - new Date(iso).getTime()) / 60000);
  if (Number.isNaN(min) || min >= 24 * 60) return null;
  return min < 1 ? t("explorer.ai.now") : min < 60 ? t("explorer.ai.minutes", { count: min }) : t("explorer.ai.hours", { count: Math.floor(min / 60) });
}

/** MCP queries this recent count as "in use": the MCP server is another program, History is all the app sees of it. */
export const MCP_LIVE_MS = 2 * 60 * 1000;
