// All user-facing text comes from the catalog (ADR-0006). English is the only locale for now.
import en from "./en.json";

export type MessageKey = keyof typeof en;

export function t(key: MessageKey, vars?: Record<string, string | number>): string {
  const msg: string = en[key] ?? key;
  return vars ? msg.replace(/\{(\w+)\}/g, (_, k) => String(vars[k] ?? `{${k}}`)) : msg;
}
