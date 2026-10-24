// `:name` parameters in saved queries (ADR-0022). Values are always inserted as quoted SQL literals
// (or NULL), so a value can never change the statement's structure; the result is only put in a
// console, where it goes through the classifier and every confirmation like typed SQL.

export interface ParamUse {
  name: string;
  start: number;
  end: number;
}

const IDENT_START = /[A-Za-z_\u0080-￿]/;
const IDENT = /[A-Za-z0-9_$\u0080-￿]/;

/** Every `:name` outside strings, quoted identifiers, comments and dollar-quoted bodies; `::` is a cast. */
export function findParams(sql: string): ParamUse[] {
  const out: ParamUse[] = [];
  let i = 0;
  const n = sql.length;
  while (i < n) {
    const c = sql[i];
    const next = sql[i + 1];
    if (c === "-" && next === "-") {
      while (i < n && sql[i] !== "\n") i++;
    } else if (c === "/" && next === "*") {
      let depth = 1;
      i += 2;
      while (i < n && depth > 0) {
        if (sql[i] === "/" && sql[i + 1] === "*") { depth++; i += 2; }
        else if (sql[i] === "*" && sql[i + 1] === "/") { depth--; i += 2; }
        else i++;
      }
    } else if (c === "'") {
      // E'…' strings honour backslash escapes.
      const escapes = i > 0 && /[eE]/.test(sql[i - 1]) && (i < 2 || !IDENT.test(sql[i - 2]));
      i++;
      while (i < n) {
        if (escapes && sql[i] === "\\") { i += 2; continue; }
        if (sql[i] === "'") {
          if (sql[i + 1] === "'") { i += 2; continue; }
          break;
        }
        i++;
      }
      i++;
    } else if (c === '"') {
      i++;
      while (i < n) {
        if (sql[i] === '"') {
          if (sql[i + 1] === '"') { i += 2; continue; }
          break;
        }
        i++;
      }
      i++;
    } else if (c === "$" && (i === 0 || !IDENT.test(sql[i - 1]))) {
      const m = /^\$([A-Za-z_\u0080-￿][A-Za-z0-9_\u0080-￿]*)?\$/.exec(sql.slice(i));
      if (m) {
        const close = sql.indexOf(m[0], i + m[0].length);
        i = close < 0 ? n : close + m[0].length;
      } else {
        i++;
      }
    } else if (c === ":" && next === ":") {
      i += 2;
    } else if (c === ":" && next !== undefined && IDENT_START.test(next) && (i === 0 || sql[i - 1] !== ":")) {
      let j = i + 1;
      while (j < n && IDENT.test(sql[j]) && sql[j] !== "$") j++;
      out.push({ name: sql.slice(i + 1, j), start: i, end: j });
      i = j;
    } else {
      i++;
    }
  }
  return out;
}

/** Distinct parameter names, in order of first use. */
export function paramNames(sql: string): string[] {
  return [...new Set(findParams(sql).map((p) => p.name))];
}

/** A SQL string literal (`standard_conforming_strings` is on for every session), or NULL. */
export function literal(value: string | null): string {
  return value === null ? "NULL" : `'${value.replace(/'/g, "''")}'`;
}

/** Replaces every `:name` with its value's literal. Missing names are left as they are. */
export function substitute(sql: string, values: Record<string, string | null>): string {
  let out = sql;
  for (const p of findParams(sql).reverse()) {
    if (!(p.name in values)) continue;
    out = out.slice(0, p.start) + literal(values[p.name]) + out.slice(p.end);
  }
  return out;
}
