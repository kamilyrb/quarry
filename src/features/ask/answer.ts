/** A piece of an answer: prose (`sql` null), or the SQL of one fenced block. */
export interface Segment {
  text: string;
  sql: string | null;
}

/**
 * Splits a (possibly still streaming) answer at its ``` fences. A block that has not closed yet is
 * still shown as SQL, so the text does not jump when the closing fence arrives.
 */
export function splitAnswer(answer: string): Segment[] {
  const out: Segment[] = [];
  answer.split("```").forEach((piece, i) => {
    if (i % 2 === 0) {
      if (piece.trim()) out.push({ text: piece.trim(), sql: null });
      return;
    }
    // Drop the language tag on the fence line ("sql", "postgresql", none).
    const sql = piece.replace(/^[^\n]*\n?/, "").trim();
    if (sql) out.push({ text: "", sql });
  });
  return out;
}

/** One block of answer prose. Inline text keeps its `**bold**` and `` `code` `` marks for `inline`. */
export type Block =
  | { kind: "p"; text: string }
  | { kind: "h"; text: string }
  | { kind: "ul"; items: string[] }
  | { kind: "ol"; items: string[] }
  | { kind: "table"; head: string[]; rows: string[][] };

const cells = (line: string) => line.trim().replace(/^\||\|$/g, "").split("|").map((c) => c.trim());

/**
 * The small part of Markdown models answer in: headings, lists, tables and paragraphs.
 * shortcut: no nested lists, links or block quotes (shown as plain text); swap in a Markdown
 * library if answers start needing them.
 */
export function blocks(text: string): Block[] {
  const out: Block[] = [];
  const lines = text.split("\n");
  for (let i = 0; i < lines.length; i++) {
    const line = lines[i].trim();
    if (!line) continue;
    const list = /^([-*]|\d+[.)])\s+(.*)$/.exec(line);
    const last = out[out.length - 1];
    if (/^#{1,6}\s/.test(line)) out.push({ kind: "h", text: line.replace(/^#+\s*/, "") });
    else if (line.startsWith("|") && /^\|?[\s:|-]+\|?$/.test(lines[i + 1]?.trim() ?? "") && lines[i + 1].includes("-")) {
      const rows: string[][] = [];
      let j = i + 2;
      for (; j < lines.length && lines[j].trim().startsWith("|"); j++) rows.push(cells(lines[j]));
      out.push({ kind: "table", head: cells(line), rows });
      i = j - 1;
    } else if (list) {
      const kind: "ol" | "ul" = /^\d/.test(list[1]) ? "ol" : "ul";
      if (last?.kind === kind && lines[i - 1]?.trim()) last.items.push(list[2]);
      else out.push({ kind, items: [list[2]] });
    } else if (last?.kind === "p" && lines[i - 1]?.trim()) last.text += `\n${line}`;
    else out.push({ kind: "p", text: line });
  }
  return out;
}

/** Splits inline text at `**bold**` and `` `code` ``. An unclosed mark (still streaming) stays text. */
export function inline(text: string): { text: string; mark: "b" | "code" | null }[] {
  return text.split(/(\*\*[^*\n]+\*\*|`[^`\n]+`)/).filter(Boolean).map((piece) =>
    piece.length > 4 && piece.startsWith("**") && piece.endsWith("**") ? { text: piece.slice(2, -2), mark: "b" as const }
    : piece.length > 2 && piece.startsWith("`") && piece.endsWith("`") ? { text: piece.slice(1, -1), mark: "code" as const }
    : { text: piece, mark: null });
}
