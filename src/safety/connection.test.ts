import { describe, expect, it } from "vitest";
import type { Connection, Group } from "../api/types";
import { allowedParents, creationNeedsConfirmation, groupTree, isProxyInstance, protectedChanges, suggestedEnv } from "./connection";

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
  it("a proxy is part of where a protected connection goes", () => {
    const proxy = (instance: string) => ({ kind: "cloud-sql" as const, instance, network: "public" as const });
    const proxied = { ...base, host: "p:r:prod", proxy: proxy("p:r:prod") };
    // Host and port only repeat the instance, so one line says it.
    expect(protectedChanges(base, proxied)).toEqual(["proxy"]);
    expect(protectedChanges(proxied, base)).toEqual(["proxy"]);
    expect(protectedChanges(proxied, { ...proxied, host: "p:r:other", proxy: proxy("p:r:other") })).toEqual(["proxy"]);
    expect(protectedChanges(proxied, { ...proxied, proxy: { ...proxied.proxy, network: "private" } })).toEqual(["proxy"]);
    expect(protectedChanges(proxied, { ...proxied })).toEqual([]);
    const dev = { ...base, env: "dev" as const };
    expect(protectedChanges(dev, { ...dev, host: "p:r:dev", proxy: proxy("p:r:dev") })).toEqual([]);
  });
  it("accepts only the documented instance names", () => {
    expect(isProxyInstance("alloydb", "projects/my-project/locations/europe-west4/clusters/prod-1/instances/main")).toBe(true);
    expect(isProxyInstance("cloud-sql", "my-project:europe-west4:dev")).toBe(true);
    for (const bad of ["", "my-project:europe-west4:dev", "projects/p/locations/r/clusters/c/instances/i?port=1", "projects/p/locations/r/clusters/c/instances/-i", "projects/P/locations/r/clusters/c/instances/i"]) {
      expect(isProxyInstance("alloydb", bad), bad).toBe(false);
    }
    for (const bad of ["", "p:r", "p:r:i:x", "p:r:i --private-ip", "-p:r:i", "projects/p/locations/r/clusters/c/instances/i"]) {
      expect(isProxyInstance("cloud-sql", bad), bad).toBe(false);
    }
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

describe("trusted CA changes", () => {
  it("count as protected on prod and read-only connections only", () => {
    const base = { id: "p", name: "p", group: "g", host: "h", port: 5432, database: "d", user: "u", readOnly: false };
    expect(protectedChanges({ ...base, env: "prod" }, { ...base, env: "prod", caCert: "/ca.pem" })).toEqual(["ca-cert"]);
    expect(protectedChanges({ ...base, env: "prod", caCert: "/ca.pem" }, { ...base, env: "prod", caCert: null })).toEqual(["ca-cert"]);
    expect(protectedChanges({ ...base, env: "dev" }, { ...base, env: "dev", caCert: "/ca.pem" })).toEqual([]);
  });
});

describe("AI access (ADR-0034)", () => {
  it("raising it on a protected connection needs the name; lowering and dev do not", () => {
    expect(protectedChanges(base, { ...base, aiAccess: "read" })).toEqual(["ai-access"]);
    expect(protectedChanges({ ...base, aiAccess: "read" }, { ...base, aiAccess: "schema" })).toEqual([]);
    const dev = { ...base, env: "dev" as const };
    expect(protectedChanges(dev, { ...dev, aiAccess: "read" })).toEqual([]);
    expect(protectedChanges(dev, { ...dev, env: "prod", aiAccess: "schema" })).toEqual(["ai-access"]);
    // Relabelling a connection that already has AI access, in a second save.
    const devRead = { ...dev, aiAccess: "read" as const };
    expect(protectedChanges(devRead, { ...devRead, env: "prod" })).toEqual(["ai-access"]);
    expect(protectedChanges(devRead, { ...devRead, readOnly: true })).toEqual(["ai-access"]);
  });
  it("a new protected connection with AI access needs its name", () => {
    expect(creationNeedsConfirmation({ ...base, aiAccess: "schema" })).toBe(true);
    expect(creationNeedsConfirmation(base)).toBe(false);
    expect(creationNeedsConfirmation({ ...base, env: "dev", aiAccess: "read" })).toBe(false);
  });
});
