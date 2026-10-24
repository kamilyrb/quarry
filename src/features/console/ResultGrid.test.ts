import { describe, expect, it } from "vitest";
import { autoWidth, display, toTsv } from "./ResultGrid";

describe("result grid helpers", () => {
  it("displays values like the grid does", () => {
    expect(display(null)).toBe("NULL");
    expect(display("x")).toBe("x");
    expect(display(12)).toBe("12");
    expect(display([1, null])).toBe("[1,null]");
  });
  it("copies rows as TSV, quoting only when needed", () => {
    expect(toTsv(["a", 1, null, true])).toBe("a\t1\tNULL\ttrue");
    expect(toTsv(["tab\there", 'say "hi"', "line\nbreak"])).toBe('"tab\there"\t"say ""hi"""\t"line\nbreak"');
  });
  it("sizes columns from header and content, within bounds", () => {
    const col = { name: "id", type: "int4" };
    expect(autoWidth(col, [[1], [22]], 0)).toBe(56); // "int4" + padding
    expect(autoWidth({ name: "", type: "" }, [[""]], 0)).toBe(48); // minimum
    const wide = autoWidth({ name: "body", type: "text" }, [["x".repeat(500)]], 0);
    expect(wide).toBeLessThanOrEqual(480);
    expect(wide).toBeGreaterThan(300);
  });
});
