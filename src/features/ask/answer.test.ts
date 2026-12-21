import { describe, expect, it } from "vitest";
import { blocks, inline, splitAnswer } from "./answer";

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

describe("answer formatting", () => {
  it("reads headings, lists, tables and paragraphs", () => {
    expect(blocks("## Result\nThere are **590** tables,\nall in `public`.\n\n- one\n- two\n\n1. first\n2) second\n\n| schema | tables |\n|---|---:|\n| public | 590 |\n| audit | 3 |\nDone.")).toEqual([
      { kind: "h", text: "Result" },
      { kind: "p", text: "There are **590** tables,\nall in `public`." },
      { kind: "ul", items: ["one", "two"] },
      { kind: "ol", items: ["first", "second"] },
      { kind: "table", head: ["schema", "tables"], rows: [["public", "590"], ["audit", "3"]] },
      { kind: "p", text: "Done." },
    ]);
  });

  it("a line starting with a pipe is only a table with its ruler", () => {
    expect(blocks("| not a table")).toEqual([{ kind: "p", text: "| not a table" }]);
  });

  it("marks bold and code, and leaves an unclosed mark as text", () => {
    expect(inline("There are **590 tables** in `socradar_local`.")).toEqual([
      { text: "There are ", mark: null }, { text: "590 tables", mark: "b" }, { text: " in ", mark: null },
      { text: "socradar_local", mark: "code" }, { text: ".", mark: null },
    ]);
    expect(inline("still **stream")).toEqual([{ text: "still **stream", mark: null }]);
  });
});

describe("highlightSql", () => {
  it("keeps the text and marks keywords, strings and numbers", async () => {
    const { highlightSql } = await import("../console/SqlEditor");
    const nodes = highlightSql("SELECT 'a', 1\nFROM t -- c") as (string | { props: { className: string; children: string } })[];
    expect(nodes.map((n) => typeof n === "string" ? n : n.props.children).join("")).toBe("SELECT 'a', 1\nFROM t -- c");
    const classes = Object.fromEntries(nodes.filter((n) => typeof n !== "string").map((n) => [(n as { props: { children: string } }).props.children, (n as { props: { className: string } }).props.className]));
    expect(classes).toMatchObject({ SELECT: "k", "'a'": "s", "1": "n", FROM: "k", "-- c": "c" });
  });
});
