// Schema completion for the SQL editor: tables, views, schemas, functions and the columns of the
// tables a statement names. Pure: it works on the schema the app has already loaded and says
// which columns it would still need; the caller decides whether to fetch them.
import type { ColumnInfo, Relation, SchemaTree } from "../../api";
import { quoteIdent } from "../explorer/SchemaTree";

export interface Suggestion {
  label: string;
  /** What is inserted: the label, quoted when the name needs it. */
  apply: string;
  type: "table" | "view" | "column" | "schema" | "function";
  detail?: string;
  /** Higher sorts first among equally good matches. */
  boost?: number;
}

export interface Suggestions {
  /** Where the word being typed starts. */
  from: number;
  options: Suggestion[];
  /** Relations whose columns belong in the list but are not loaded yet. */
  need: Relation[];
}

const IDENT = "[A-Za-z_][\\w$]*";
/** Words that follow a table name without being its alias. */
const NOT_ALIAS = new Set([
  "where", "on", "join", "left", "right", "inner", "outer", "cross", "full", "natural", "group", "order", "limit", "offset",
  "set", "using", "union", "except", "intersect", "having", "window", "values", "returning", "as", "for", "fetch", "lateral",
]);

const lower = (s: string) => s.toLowerCase();

function find(tree: SchemaTree, name: string, schema?: string): Relation | undefined {
  const matches = tree.relations.filter((r) => lower(r.name) === lower(name) && (!schema || lower(r.schema) === lower(schema)));
  return matches.find((r) => r.schema === "public") ?? matches[0];
}

/**
 * The relations the statement around `pos` reads or writes, by the name used for them: the alias if
 * there is one, the table name otherwise.
 * shortcut: only the first table of a comma list (`FROM a, b`) and no CTEs or subquery aliases;
 * a parser that tolerates half-written SQL is the roadmap's context-aware completion.
 */
export function referenced(doc: string, pos: number, tree: SchemaTree): Map<string, Relation> {
  const start = doc.lastIndexOf(";", pos - 1) + 1;
  const end = doc.indexOf(";", pos);
  const statement = doc.slice(start, end < 0 ? doc.length : end);
  const found = new Map<string, Relation>();
  const table = new RegExp(`\\b(?:from|join|update|into)\\s+(?:(${IDENT})\\.)?(${IDENT})(?:\\s+(?:as\\s+)?(${IDENT}))?`, "gi");
  for (const m of statement.matchAll(table)) {
    const relation = find(tree, m[2], m[1]);
    if (!relation) continue;
    const alias = m[3] && !NOT_ALIAS.has(lower(m[3])) ? m[3] : null;
    found.set(lower(alias ?? m[2]), relation);
  }
  return found;
}

const relationOption = (r: Relation, boost = 0): Suggestion => ({
  label: r.name, apply: quoteIdent(r.name), type: r.kind.includes("view") ? "view" : "table", detail: r.schema, boost: boost + (r.schema === "public" ? 1 : 0),
});

/**
 * What to offer at `pos`. Without a qualifier nothing is offered until a letter is typed, unless
 * the user asked (`explicit`). Returns null where there is nothing to complete.
 */
export function suggest(
  doc: string, pos: number, tree: SchemaTree, columnsOf: (r: Relation) => ColumnInfo[] | undefined, explicit = false,
): Suggestions | null {
  const before = doc.slice(0, pos).match(new RegExp(`((?:${IDENT}\\.){0,2})(${IDENT})?$`));
  if (!before) return null;
  const qualifier = before[1].split(".").filter(Boolean);
  const prefix = before[2] ?? "";
  const from = pos - prefix.length;
  const need: Relation[] = [];
  const columns = (r: Relation, table: string, boost = 0): Suggestion[] => {
    const loaded = columnsOf(r);
    if (!loaded) need.push(r);
    return (loaded ?? []).map((c) => ({ label: c.name, apply: quoteIdent(c.name), type: "column", detail: `${table} · ${c.type}`, boost }));
  };

  if (qualifier.length) {
    const used = referenced(doc, pos, tree);
    const relation = qualifier.length === 2 ? find(tree, qualifier[1], qualifier[0]) : used.get(lower(qualifier[0])) ?? undefined;
    if (relation) return { from, options: columns(relation, relation.name), need };
    if (qualifier.length === 1 && tree.schemas.some((s) => lower(s) === lower(qualifier[0]))) {
      const inSchema = <T extends { schema: string }>(x: T) => lower(x.schema) === lower(qualifier[0]);
      return {
        from, need,
        options: [
          ...tree.relations.filter((r) => inSchema(r) && r.kind !== "sequence").map((r) => relationOption(r)),
          ...tree.functions.filter(inSchema).map((f): Suggestion => ({ label: f.name, apply: quoteIdent(f.name), type: "function", detail: f.arguments })),
        ],
      };
    }
    // An unknown qualifier may still be a table without alias that is not in FROM yet.
    const table = qualifier.length === 1 ? find(tree, qualifier[0]) : undefined;
    return table ? { from, options: columns(table, table.name), need } : null;
  }

  if (!prefix && !explicit) return null;
  const used = [...referenced(doc, pos, tree)];
  const seen = new Set<string>();
  const functions = tree.functions.filter((f) => !seen.has(f.name) && !!seen.add(f.name));
  return {
    from, need,
    options: [
      // Columns of the statement's own tables first: that is what is usually being typed.
      ...used.flatMap(([name, r]) => columns(r, name, 3)),
      ...tree.relations.filter((r) => r.kind !== "sequence").map((r) => relationOption(r, 1)),
      ...tree.schemas.map((s): Suggestion => ({ label: s, apply: quoteIdent(s), type: "schema" })),
      ...functions.map((f): Suggestion => ({ label: f.name, apply: quoteIdent(f.name), type: "function", detail: f.schema })),
    ],
  };
}
