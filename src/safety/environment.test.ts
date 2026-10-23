import { describe, expect, it } from "vitest";
import type { Connection, Group } from "../api/types";
import { connectionsInGroup, groupPath, inheritedSsh, isReadOnly, isUnlocked } from "./environment";

const conn = (env: Connection["env"], readOnly = false, id = "c"): Connection =>
  ({ id, name: id, group: "eu", env, host: "h", port: 5432, database: "app", user: "u", readOnly });

const groups: Group[] = [
  { id: "platform", name: "Platform", icon: "hub", parent: null, sshHost: "bastion" },
  { id: "eu", name: "EU", icon: "public", parent: "platform", sshHost: null },
];

describe("read-only rules", () => {
  it("prod is read-only unless unlocked", () => {
    expect(isReadOnly(conn("prod"), {})).toBe(true);
    expect(isReadOnly(conn("prod"), { c: Date.now() + 60_000 })).toBe(false);
  });
  it("an expired unlock is read-only again", () => {
    expect(isUnlocked(conn("prod"), { c: 1000 }, 2000)).toBe(false);
  });
  it("unlocks never apply to non-prod", () => {
    expect(isUnlocked(conn("dev"), { c: Date.now() + 60_000 })).toBe(false);
  });
  it("non-prod follows its own read-only flag", () => {
    expect(isReadOnly(conn("dev"), {})).toBe(false);
    expect(isReadOnly(conn("staging", true), {})).toBe(true);
  });
});

describe("groups", () => {
  it("builds the full path", () => expect(groupPath(groups, "eu")).toBe("Platform / EU"));
  it("inherits SSH from the nearest ancestor", () => expect(inheritedSsh(groups, "eu")).toBe("bastion"));
  it("collects connections from subgroups", () => {
    expect(connectionsInGroup(groups, [conn("dev")], "platform")).toHaveLength(1);
  });
  it("survives a parent cycle", () => {
    const cyc: Group[] = [{ ...groups[0], parent: "eu" }, groups[1]];
    expect(groupPath(cyc, "eu")).toBe("Platform / EU");
  });
});
