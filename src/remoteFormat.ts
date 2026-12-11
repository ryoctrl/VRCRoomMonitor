import { formatClock } from "./format";
import type { RemoteStatus } from "./types";

/** 準備の手順。上から順に済ませる。 */
export type SetupStepKey = "enable" | "approve" | "https" | "pair";
export type SetupStepState = "done" | "current" | "todo";

export interface SetupStep {
  key: SetupStepKey;
  state: SetupStepState;
}

const STEP_ORDER: SetupStepKey[] = ["enable", "approve", "https", "pair"];

/** 済んだ手順、最初の済んでいない手順（今やること）、残りの手順。 */
export function setupSteps(remote: RemoteStatus): SetupStep[] {
  const state = remote.tailscale.state;
  const enabled = remote.enabled && remote.error === null;
  const done: Record<SetupStepKey, boolean> = {
    enable: enabled,
    // ブラウザでの承認（と管理者による端末の承認）が済んでいる
    approve: enabled && (state === "needsHttps" || state === "running"),
    https: enabled && state === "running",
    pair: remote.devices.length > 0,
  };
  let currentSeen = false;
  return STEP_ORDER.map((key) => {
    if (done[key] && !currentSeen) {
      return { key, state: "done" };
    }
    if (!currentSeen) {
      currentSeen = true;
      return { key, state: "current" };
    }
    return { key, state: "todo" };
  });
}

export interface RemoteStatusView {
  text: string;
  className: "ok" | "warn" | "problem" | "";
}

export function describeRemote(remote: RemoteStatus): RemoteStatusView {
  if (!remote.enabled) {
    return { text: "オフ（スマホからは接続できません）", className: "" };
  }
  if (remote.error !== null) {
    return { text: remote.error, className: "problem" };
  }
  const tailscale = remote.tailscale;
  switch (tailscale.state) {
    case "off":
    case "starting":
      return { text: "Tailscale に接続中…", className: "" };
    case "unavailable":
      return {
        text: "この版には Tailscale の補助プログラムが入っていません。インストーラ版か zip 版をお使いください。",
        className: "problem",
      };
    case "needsLogin":
      return { text: "この PC を Tailscale の端末として承認してください", className: "warn" };
    case "needsApproval":
      return {
        text: "Tailscale の管理画面で、端末「vrchat-room-monitor」を承認してください",
        className: "warn",
      };
    case "needsHttps":
      return {
        text: "Tailscale の DNS 設定で、MagicDNS と HTTPS Certificates を有効にしてください",
        className: "warn",
      };
    case "running":
      return { text: `接続できます: ${remote.url ?? tailscale.dnsName}`, className: "ok" };
    case "error":
      return { text: `エラー（自動で再試行します）: ${tailscale.message}`, className: "problem" };
  }
}

/** 登録コードの残り時間（分:秒）。 */
export function formatRemaining(milliseconds: number): string {
  const total = Math.max(0, Math.ceil(milliseconds / 1000));
  return `${Math.floor(total / 60)}:${String(total % 60).padStart(2, "0")}`;
}

/** 月/日 時:分。 */
export function formatDateTime(time: number): string {
  const date = new Date(time);
  const pad = (value: number): string => String(value).padStart(2, "0");
  return `${pad(date.getMonth() + 1)}/${pad(date.getDate())} ${formatClock(time)}`;
}
