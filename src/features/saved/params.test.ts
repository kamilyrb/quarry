import { describe, expect, it } from "vitest";
import { literal, paramNames, substitute } from "./params";

describe("saved query parameters", () => {
  it("finds :name parameters in order, once each", () => {
    expect(paramNames("SELECT * FROM t WHERE a = :id AND b > :since OR c = :id")).toEqual(["id", "since"]);
  });

  it("ignores casts, strings, identifiers, comments and dollar-quoted bodies", () => {
    const sql = `SELECT x::text, ':no' AS a, E'\\':no', "col:no", $$ :no $$, $f$ :no $f$ -- :no
      /* :no /* :no */ :no */ FROM t WHERE y = :yes AND f(a := 1)`;
    expect(paramNames(sql)).toEqual(["yes"]);
  });

  it("does not take a doubled colon or a dollar parameter for a name", () => {
    expect(paramNames("SELECT $1, a::int, b:::c")).toEqual([]);
  });

  it("quotes every value as a literal, so it cannot change the statement", () => {
    expect(literal("O'Brien")).toBe("'O''Brien'");
    expect(literal("x'; DROP TABLE users; --")).toBe("'x''; DROP TABLE users; --'");
    expect(literal(null)).toBe("NULL");
    expect(substitute("SELECT * FROM t WHERE a = :a AND b = :b AND c = ':a'", { a: "1", b: null }))
      .toBe("SELECT * FROM t WHERE a = '1' AND b = NULL AND c = ':a'");
  });

  it("leaves names without a value in place", () => {
    expect(substitute("SELECT :a, :b", { a: "x" })).toBe("SELECT 'x', :b");
  });
});
