import { describe, expect, it } from "vitest";
import type { Statement } from "../../api/types";
import { blockReason, byteToUtf16, confirmReasons, errorOffset, statementAt, toEditor, utf8Length } from "./statements";

const stmt = (kind: Statement["kind"], start: number, end: number, risks: Statement["risks"] = []): Statement => ({ kind, risks, start, end });

describe("offsets", () => {
  it("converts UTF-8 byte offsets to UTF-16 indices", () => {
    const text = "SELECT 'ü😀'; SELECT 2";
    const secondStart = utf8Length("SELECT 'ü😀'; ");
    expect(byteToUtf16(text, secondStart)).toBe(text.indexOf("SELECT 2"));
    expect(byteToUtf16(text, 0)).toBe(0);
    expect(byteToUtf16(text, utf8Length(text))).toBe(text.length);
  });
  it("maps PostgreSQL character positions to UTF-16 offsets", () => {
    expect(errorOffset("SELECT nope", 8)).toBe(7);
    expect(errorOffset("SELECT '😀', nope", 13)).toBe("SELECT '😀', ".length);
  });
});

describe("statement at cursor", () => {
  const text = "SELECT 1;\n\nSELECT 2;  ";
  const stmts = toEditor(text, [stmt("read", 0, 8), stmt("read", 11, 19)]);
  it("picks the statement containing the cursor", () => {
    expect(statementAt(text, stmts, 3)!.from).toBe(0);
    expect(statementAt(text, stmts, 15)!.from).toBe(11);
  });
  it("after a statement on the same line, picks that statement", () => {
    expect(statementAt(text, stmts, 8)!.from).toBe(0); // right before the ;
    expect(statementAt(text, stmts, 9)!.from).toBe(0); // right after the ;
    expect(statementAt(text, stmts, text.length)!.from).toBe(11);
  });
  it("on a blank line between statements, picks nothing", () => {
    expect(statementAt(text, stmts, 10)).toBeNull();
  });
  it("where two statements touch, picks the one that starts there", () => {
    const t = "DELETE FROM t WHERE id=1;SELECT 1";
    const s = toEditor(t, [stmt("write", 0, 24), stmt("read", 25, 33)]);
    expect(statementAt(t, s, 25)!.kind).toBe("read");
    expect(statementAt(t, s, 24)!.kind).toBe("write");
  });
  it("never falls back to the first statement", () => {
    const t = "\n\nSELECT 1";
    expect(statementAt(t, toEditor(t, [stmt("read", 2, 10)]), 0)).toBeNull();
    expect(statementAt("", [], 0)).toBeNull();
  });
  it("handles Turkish characters and emoji before later statements", () => {
    const t = "SELECT 'şğüİ😀'; DELETE FROM ç WHERE a = 'ğ'";
    const second = utf8Length("SELECT 'şğüİ😀'; ");
    const s = toEditor(t, [stmt("read", 0, utf8Length("SELECT 'şğüİ😀'")), stmt("write", second, utf8Length(t))]);
    expect(t.slice(s[1].from, s[1].to)).toBe("DELETE FROM ç WHERE a = 'ğ'");
    expect(statementAt(t, s, t.indexOf("ç"))!.kind).toBe("write");
  });
});

describe("guards", () => {
  it("blocks non-reads on read-only sessions only", () => {
    expect(blockReason(stmt("write", 0, 1), "read-only")).toBe("read-only");
    expect(blockReason(stmt("session", 0, 1), "read-only")).toBe("read-only");
    expect(blockReason(stmt("read", 0, 1), "read-only")).toBeNull();
    expect(blockReason(stmt("write", 0, 1), "read-write")).toBeNull();
  });
  it("while unlocked, lets writes and DDL through but never transaction or session commands", () => {
    expect(blockReason(stmt("write", 0, 1), "read-only", true)).toBeNull();
    expect(blockReason(stmt("ddl", 0, 1), "read-only", true)).toBeNull();
    expect(blockReason(stmt("tx-control", 0, 1), "read-only", true)).toBe("read-only");
    expect(blockReason(stmt("session", 0, 1), "read-only", true)).toBe("read-only");
  });
  it("asks for confirmation on risky statements in every environment", () => {
    expect(confirmReasons(stmt("write", 0, 1, ["delete-without-where"]), "local")).toEqual(["delete-without-where"]);
    expect(confirmReasons(stmt("ddl", 0, 1, ["drop"]), "dev")).toEqual(["drop"]);
  });
  it("asks about side-effect functions on staging and prod only", () => {
    const fn = stmt("write", 0, 1, ["side-effect-function"]);
    expect(confirmReasons(fn, "dev")).toEqual([]);
    expect(confirmReasons(fn, "staging")).toEqual(["side-effect-function"]);
    expect(confirmReasons(fn, "prod")).toEqual(["side-effect-function"]);
  });
  it("asks for confirmation on every write or DDL on staging", () => {
    expect(confirmReasons(stmt("write", 0, 1), "staging")).toEqual(["staging-write"]);
    expect(confirmReasons(stmt("ddl", 0, 1), "staging")).toEqual(["staging-write"]);
    expect(confirmReasons(stmt("write", 0, 1), "dev")).toEqual([]);
    expect(confirmReasons(stmt("read", 0, 1), "staging")).toEqual([]);
  });
});
