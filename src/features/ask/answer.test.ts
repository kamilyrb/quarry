import { describe, expect, it } from "vitest";
import { splitAnswer } from "./answer";

describe("splitAnswer", () => {
  it("separates prose from SQL blocks and drops the language tag", () => {
    expect(splitAnswer("Here:\n\n```sql\nSELECT 1;\n```\n\nand\n```\nSELECT 2\n```")).toEqual([
      { text: "Here:", sql: null },
      { text: "", sql: "SELECT 1;" },
      { text: "and", sql: null },
      { text: "", sql: "SELECT 2" },
    ]);
  });

  it("shows a block that is still streaming as SQL", () => {
    expect(splitAnswer("Try\n```sql\nSELECT id\nFROM us")).toEqual([
      { text: "Try", sql: null },
      { text: "", sql: "SELECT id\nFROM us" },
    ]);
    // Only the fence line so far: nothing to insert yet.
    expect(splitAnswer("Try\n```sq")).toEqual([{ text: "Try", sql: null }]);
  });
});
