import { describe, expect, it } from "vitest";
import type { Connection, Group } from "../api/types";
import { allowedParents, groupTree, protectedChanges, suggestedEnv } from "./connection";

const base: Connection = { id: "c", name: "main", group: "g", env: "prod", host: "db", port: 5432, database: "app", user: "u", readOnly: false };

describe("protected connection changes", () => {
  it("leaving prod and turning read-only off need confirmation", () => {
    expect(protectedChanges(base, { ...base, env: "dev" })).toEqual(["leaves-prod", "read-only-off"]);
    const ro = { ...base, env: "dev" as const, readOnly: true };
    expect(protectedChanges(ro, { ...ro, readOnly: false })).toEqual(["read-only-off"]);
  });
  it("identity changes on protected connections need confirmation", () => {
    expect(protectedChanges(base, { ...base, name: "x", host: "other" })).toEqual(["name", "host"]);
  });
  it("unprotected connections and safety increases save freely", () => {
    const dev = { ...base, env: "dev" as const };
    expect(protectedChanges(dev, { ...dev, host: "elsewhere", name: "y" })).toEqual([]);
    expect(protectedChanges(dev, { ...dev, env: "prod" })).toEqual([]);
    expect(protectedChanges(base, { ...base, group: "other" })).toEqual([]);
  });
});

describe("helpers", () => {
  it("suggests prod for production-looking hosts", () => {
    expect(suggestedEnv("prod-db-01.internal")).toBe("prod");
    expect(suggestedEnv("PRD.example")).toBe("prod");
    expect(suggestedEnv("live-eu")).toBe("prod");
    expect(suggestedEnv("dev-db")).toBeNull();
  });
  const groups: Group[] = [
    { id: "a", name: "A", icon: "folder", parent: null, sshHost: null },
    { id: "b", name: "B", icon: "folder", parent: "a", sshHost: null },
    { id: "c", name: "C", icon: "folder", parent: "b", sshHost: null },
    { id: "d", name: "D", icon: "folder", parent: null, sshHost: null },
  ];
  it("a group cannot move under itself or a descendant", () => {
    expect(allowedParents(groups, "a").map((g) => g.id)).toEqual(["d"]);
    expect(allowedParents(groups, "b").map((g) => g.id)).toEqual(["a", "d"]);
    expect(allowedParents(groups, null)).toHaveLength(4);
  });
  it("lists groups in tree order", () => {
    expect(groupTree(groups).map((x) => `${x.group.id}${x.depth}`)).toEqual(["a0", "b1", "c2", "d0"]);
  });
});
