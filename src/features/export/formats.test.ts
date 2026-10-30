import { describe, expect, it } from "vitest";
import type { CellValue, Column } from "../../api";
import { ALL_ROWS_FORMATS, lossyColumns, qualifiedName, render, sqlLiteral, toDelimited, toJson, toMarkdown, toSqlInsert } from "./formats";

const columns: Column[] = [{ name: "id", type: "int8" }, { name: "note", type: "text" }, { name: "ok", type: "bool" }];
const rows: CellValue[][] = [["1", 'say "hi", then\nleave', true], ["2", null, false]];

describe("export formats", () => {
  it("writes RFC 4180 CSV with NULL as an empty field", () => {
    expect(toDelimited(columns, rows, ",")).toBe('id,note,ok\r\n1,"say ""hi"", then\nleave",true\r\n2,,false\r\n');
    expect(toDelimited(columns, [["1", "a,b", null]], "\t", false)).toBe("1\ta,b\t\r\n");
  });

  it("writes JSON objects, keeping exact numbers as strings and naming duplicate columns apart", () => {
    const dup: Column[] = [{ name: "a", type: "int4" }, { name: "a", type: "int4" }];
    expect(JSON.parse(toJson(dup, [[1, 2]]))).toEqual([{ a: 1, a_2: 2 }]);
    expect(JSON.parse(toJson(columns, rows))[0]).toEqual({ id: "1", note: 'say "hi", then\nleave', ok: true });
  });

  it("escapes pipes and line breaks in Markdown", () => {
    expect(toMarkdown([{ name: "a|b", type: "text" }], [["x\ny|z"], [null]])).toBe("| a\\|b |\n| --- |\n| x<br>y\\|z |\n| NULL |\n");
  });

  it("writes INSERTs with quoted literals and identifiers", () => {
    expect(toSqlInsert(columns, rows, "public.Orders")).toBe(
      `INSERT INTO public."Orders" (id, note, ok) VALUES ('1', 'say "hi", then\nleave', TRUE);\n` +
      `INSERT INTO public."Orders" (id, note, ok) VALUES ('2', NULL, FALSE);\n`);
    expect(sqlLiteral("O'Brien")).toBe("'O''Brien'");
    expect(sqlLiteral([1, null, 'a "b"', ["x"]])).toBe(`'{1,NULL,"a \\"b\\"",{"x"}}'`);
    expect(qualifiedName(" my schema . t ")).toBe('"my schema".t');
  });

  it("flags columns the grid only previews", () => {
    const cols: Column[] = [{ name: "blob", type: "bytea" }, { name: "geom", type: "geometry" }, { name: "t", type: "text" }];
    expect(lossyColumns(cols, [["\\x00", "<geometry>", "<b>bold</b>"]])).toEqual(["blob", "geom"]);
  });
});

describe("export table guess", async () => {
  const { guessTable } = await import("./ExportDialog");
  it("takes the first FROM target, unquoted", () => {
    expect(guessTable("SELECT * FROM public.orders WHERE id = 1")).toBe("public.orders");
    expect(guessTable('select a from "My Schema"."Orders" o')).toBe("My Schema.Orders");
    expect(guessTable("SELECT 1")).toBeNull();
  });

  it("previews XLSX as the same rows with a header, and streams it for All rows", () => {
    const opts = { table: "t", header: false };
    expect(render("xlsx", columns, rows, opts)).toBe('id\tnote\tok\n1\tsay "hi", then leave\ttrue\n2\t\tfalse\n');
    expect(ALL_ROWS_FORMATS).toContain("xlsx");
  });
});
