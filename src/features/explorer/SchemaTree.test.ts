import { describe, expect, it } from "vitest";
import { compactCount, quoteIdent } from "./SchemaTree";

describe("schema tree helpers", () => {
  it("quotes identifiers only when PostgreSQL needs it", () => {
    expect(quoteIdent("users")).toBe("users");
    expect(quoteIdent("order_lines2")).toBe("order_lines2");
    expect(quoteIdent("Orders")).toBe('"Orders"');
    expect(quoteIdent("my table")).toBe('"my table"');
    expect(quoteIdent('we"ird')).toBe('"we""ird"');
    expect(quoteIdent("2fast")).toBe('"2fast"');
  });
  it("formats row estimates compactly", () => {
    expect(compactCount(999)).toBe("999");
    expect(compactCount(2500)).toBe("2.5k");
    expect(compactCount(184_000)).toBe("184k");
    expect(compactCount(1_000_000)).toBe("1M");
    expect(compactCount(12_400_000)).toBe("12M");
  });
});
