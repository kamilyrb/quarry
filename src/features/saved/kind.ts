// The label a saved query carries (read / write / ddl / mixed …). Display only: running it goes through
// the classifier and every check again (ADR-0022).
import { api, type Engine } from "../../api";
import { findParams, substitute } from "./params";

/** Parameters become NULL so the text parses; a parse failure leaves the label empty. */
export async function kindOf(sql: string, engine: Engine | undefined): Promise<string | null> {
  const values = Object.fromEntries(findParams(sql).map((p) => [p.name, null]));
  try {
    const kinds = [...new Set((await api.classifySql(substitute(sql, values), engine)).map((s) => s.kind))];
    return kinds.length === 0 ? null : kinds.length === 1 ? kinds[0] : "mixed";
  } catch {
    return null;
  }
}

/** Anything that is not a plain read deserves a visible label. */
export const changesData = (kind: string | null) => kind !== null && kind !== "read";
