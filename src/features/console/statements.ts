// Statement selection and offsets for the SQL console (ADR-0013). Statement boundaries come from the
// backend classifier, whose offsets are UTF-8 bytes; the editor works in UTF-16 code units.
import type { Environment, Risk, SessionMode, Statement } from "../../api/types";

export interface EditorStatement extends Statement {
  /** UTF-16 offsets into the editor text. */
  from: number;
  to: number;
}

const encoder = new TextEncoder();

/** Converts a UTF-8 byte offset into `text` to a UTF-16 index. */
export function byteToUtf16(text: string, byteOffset: number): number {
  let bytes = 0;
  let i = 0;
  while (i < text.length && bytes < byteOffset) {
    const cp = text.codePointAt(i)!;
    bytes += cp < 0x80 ? 1 : cp < 0x800 ? 2 : cp < 0x10000 ? 3 : 4;
    i += cp > 0xffff ? 2 : 1;
  }
  return i;
}

export const utf8Length = (s: string) => encoder.encode(s).length;

export function toEditor(text: string, stmts: Statement[]): EditorStatement[] {
  return stmts.map((s) => ({ ...s, from: byteToUtf16(text, s.start), to: byteToUtf16(text, s.end) }));
}

/**
 * The statement under the cursor. Ranges are half-open, so a cursor where one statement ends and the
 * next begins picks the next one. Right after a statement (e.g. after its `;`) on the same line picks
 * that statement. Anywhere else, nothing: never guess a statement the user did not point at.
 */
export function statementAt(text: string, stmts: EditorStatement[], cursor: number): EditorStatement | null {
  const inside = stmts.find((s) => cursor >= s.from && cursor < s.to);
  if (inside) return inside;
  const before = stmts.filter((s) => s.to <= cursor).pop();
  if (before && !text.slice(before.to, cursor).includes("\n")) return before;
  return null;
}

/** PostgreSQL error positions are 1-based character (code point) positions in the statement. */
export function errorOffset(statementText: string, position: number): number {
  const chars = Array.from(statementText);
  return chars.slice(0, Math.max(0, position - 1)).join("").length;
}

export type BlockReason = "read-only";
export type ConfirmReason = Risk | "staging-write";

/**
 * Statements that must not even be sent (the backend rejects them too): non-reads on a read-only session;
 * while a production unlock is active, only writes and DDL are let through (ADR-0016).
 */
export function blockReason(s: Statement, mode: SessionMode, unlocked = false): BlockReason | null {
  if (mode !== "read-only" || s.kind === "read") return null;
  if (unlocked && (s.kind === "write" || s.kind === "ddl")) return null;
  return "read-only";
}

/**
 * Why a statement needs an explicit confirmation before running (ADR-0004 §2, ADR-0013). Side-effect
 * functions (`pg_terminate_backend`, `nextval`, ...) ask on staging and prod only.
 */
export function confirmReasons(s: Statement, env: Environment): ConfirmReason[] {
  const strict = env === "staging" || env === "prod";
  const reasons: ConfirmReason[] = s.risks.filter((r) => r !== "side-effect-function" || strict);
  if (env === "staging" && (s.kind === "write" || s.kind === "ddl") && !reasons.length) reasons.push("staging-write");
  return reasons;
}
