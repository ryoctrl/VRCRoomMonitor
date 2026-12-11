import { describe, expect, it } from "vitest";
import { describeRemote, formatDateTime, formatRemaining, setupSteps } from "./remoteFormat";
import type { RemoteDevice, RemoteStatus, TailscaleStatus } from "./types";

const device: RemoteDevice = {
  id: "1",
  name: "iPhone",
  login: "owner@example.invalid",
  createdAt: 0,
  lastUsedAt: null,
};

function remote(tailscale: TailscaleStatus, overrides: Partial<RemoteStatus> = {}): RemoteStatus {
  return { enabled: true, error: null, tailscale, url: null, devices: [], ...overrides };
}

function states(status: RemoteStatus): string[] {
  return setupSteps(status).map((step) => `${step.key}:${step.state}`);
}

describe("setupSteps", () => {
  it("starts at turning it on", () => {
    expect(states(remote({ state: "off" }, { enabled: false }))).toEqual([
      "enable:current",
      "approve:todo",
      "https:todo",
      "pair:todo",
    ]);
  });

  it("asks for the approval, then HTTPS, then pairing", () => {
    expect(states(remote({ state: "needsLogin", authUrl: null }))[1]).toBe("approve:current");
    expect(states(remote({ state: "needsHttps" }))).toEqual([
      "enable:done",
      "approve:done",
      "https:current",
      "pair:todo",
    ]);
    const running: TailscaleStatus = { state: "running", dnsName: "a.ts.net", owner: null };
    expect(states(remote(running))[3]).toBe("pair:current");
    expect(states(remote(running, { devices: [device] }))[3]).toBe("pair:done");
  });

  it("does not count later steps before an earlier one is done", () => {
    expect(states(remote({ state: "off" }, { enabled: false, devices: [device] }))[3]).toBe(
      "pair:todo",
    );
  });

  it("treats a failed start as not enabled", () => {
    expect(states(remote({ state: "off" }, { error: "x" }))[0]).toBe("enable:current");
  });
});

describe("describeRemote", () => {
  it("shows the URL when connected", () => {
    const view = describeRemote(
      remote({ state: "running", dnsName: "a.ts.net", owner: null }, { url: "https://a.ts.net" }),
    );
    expect(view).toEqual({ text: "接続できます: https://a.ts.net", className: "ok" });
  });

  it("explains what is missing", () => {
    expect(describeRemote(remote({ state: "unavailable" })).className).toBe("problem");
    expect(describeRemote(remote({ state: "needsHttps" })).text).toContain("MagicDNS");
    expect(describeRemote(remote({ state: "off" }, { error: "開けません" })).text).toBe(
      "開けません",
    );
    expect(describeRemote(remote({ state: "off" }, { enabled: false })).className).toBe("");
  });
});

describe("formatting", () => {
  it("formats the remaining time", () => {
    expect(formatRemaining(300_000)).toBe("5:00");
    expect(formatRemaining(59_001)).toBe("1:00");
    expect(formatRemaining(-1)).toBe("0:00");
  });

  it("formats dates", () => {
    expect(formatDateTime(new Date(2026, 11, 1, 9, 5).getTime())).toBe("12/01 09:05");
  });
});
