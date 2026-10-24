import { describe, expect, it } from "vitest";
import { isSelect } from "./Console";

describe("pageable statements", () => {
  it("recognises SELECT-like statements after leading comments", () => {
    for (const sql of ["SELECT 1", "  with x as (select 1) select * from x", "-- note\nselect 1", "/* a */ VALUES (1)", "TABLE t", "(SELECT 1)"]) {
      expect(isSelect(sql), sql).toBe(true);
    }
    for (const sql of ["SHOW search_path", "EXPLAIN SELECT 1", "selectx", "DELETE FROM t"]) {
      expect(isSelect(sql), sql).toBe(false);
    }
  });
});
