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
