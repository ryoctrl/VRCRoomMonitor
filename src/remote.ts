import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import {
  describeRemote,
  formatDateTime,
  formatRemaining,
  type SetupStepKey,
  setupSteps,
} from "./remoteFormat";
import type { Pairing, RemoteDevice, RemoteStatus, Snapshot } from "./types";

function element<T extends HTMLElement>(id: string): T {
  const found = document.getElementById(id);
  if (!found) {
    throw new Error(`missing element: ${id}`);
  }
  return found as T;
}

const SVG = "http://www.w3.org/2000/svg";

const enabled = element<HTMLInputElement>("enabled");
const statusLine = element("status");
const login = element<HTMLButtonElement>("login");
const machines = element<HTMLButtonElement>("machines");
const dns = element<HTMLButtonElement>("dns");
const pairButton = element<HTMLButtonElement>("pair");
const pairingBox = element("pairing");
const qrBox = element("qr");
const codeText = element("code");
const remainingText = element("remaining");
const pairUrl = element("pair-url");
const pairCancel = element<HTMLButtonElement>("pair-cancel");
const pairResult = element("pair-result");
const devicesEmpty = element("devices-empty");
const deviceList = element<HTMLUListElement>("devices");
const account = element("account");
const logout = element<HTMLButtonElement>("logout");
const steps = document.querySelectorAll<HTMLLIElement>("li[data-step]");

let current: RemoteStatus | null = null;
/** 表示中の登録と、表示した時点の登録済みの端末の数。 */
let pairing: { value: Pairing; devicesBefore: number } | null = null;
let countdown: number | undefined;

function showError(action: string, error: unknown): void {
  window.alert(`${action}できませんでした。\n${String(error)}`);
}

function renderSteps(remote: RemoteStatus): void {
  const states = new Map(setupSteps(remote).map((step) => [step.key, step.state]));
  for (const step of steps) {
    step.className = states.get(step.dataset.step as SetupStepKey) ?? "todo";
  }
  const state = remote.tailscale.state;
  login.hidden = !remote.enabled || state !== "needsLogin";
  machines.hidden = !remote.enabled || state !== "needsApproval";
  dns.hidden = !remote.enabled || state !== "needsHttps";
}

function deviceItem(device: RemoteDevice): HTMLLIElement {
  const item = document.createElement("li");
  const text = document.createElement("div");
  const name = document.createElement("p");
  // 端末名はスマホから送られてくるので、HTML として解釈させず必ず文字列として入れる
  name.textContent = device.name;
  const detail = document.createElement("p");
  detail.className = "sub";
  const used = device.lastUsedAt === null ? "未接続" : formatDateTime(device.lastUsedAt);
  detail.textContent = `登録 ${formatDateTime(device.createdAt)}・最後の接続 ${used}・${device.login}`;
  text.append(name, detail);
  const revoke = document.createElement("button");
  revoke.type = "button";
  revoke.className = "link";
  revoke.textContent = "解除";
  revoke.addEventListener("click", () => {
    const message = `「${device.name}」の登録を解除しますか？\n解除すると、その端末からは見られなくなります。`;
    if (window.confirm(message)) {
      invoke("revoke_device", { id: device.id }).catch((error) => showError("解除", error));
    }
  });
  item.append(text, revoke);
  return item;
}

function renderDevices(remote: RemoteStatus): void {
  devicesEmpty.hidden = remote.devices.length > 0;
  deviceList.replaceChildren(...remote.devices.map(deviceItem));
}

function renderAccount(remote: RemoteStatus): void {
  const tailscale = remote.tailscale;
  account.textContent =
    tailscale.state === "running" && tailscale.owner
      ? `承認したアカウント: ${tailscale.owner}（このアカウントでログインした端末だけが接続できます）`
      : "";
  logout.hidden =
    !remote.enabled || !["running", "needsHttps", "needsApproval"].includes(tailscale.state);
}

function render(remote: RemoteStatus): void {
  current = remote;
  enabled.checked = remote.enabled;
  const status = describeRemote(remote);
  statusLine.textContent = status.text;
  statusLine.className = `status ${status.className}`;
  renderSteps(remote);
  pairButton.disabled = !remote.enabled || remote.tailscale.state !== "running";
  renderDevices(remote);
  renderAccount(remote);
  if (pairing && remote.devices.length > pairing.devicesBefore) {
    const added = remote.devices[remote.devices.length - 1];
    closePairing(`「${added?.name ?? "スマホ"}」を登録しました`);
  } else if (pairing && !remote.enabled) {
    closePairing("");
  }
}

function drawQr(qr: NonNullable<Pairing["qr"]>): SVGSVGElement {
  const svg = document.createElementNS(SVG, "svg");
  svg.setAttribute("viewBox", `0 0 ${qr.size} ${qr.size}`);
  svg.setAttribute("shape-rendering", "crispEdges");
  svg.setAttribute("role", "img");
  svg.setAttribute("aria-label", "登録用の QR");
  const background = document.createElementNS(SVG, "rect");
  background.setAttribute("width", String(qr.size));
  background.setAttribute("height", String(qr.size));
  background.setAttribute("fill", "#fff");
  const modules = document.createElementNS(SVG, "path");
  modules.setAttribute("d", qr.path);
  modules.setAttribute("fill", "#000");
  svg.append(background, modules);
  return svg;
}

function tickPairing(): void {
  if (!pairing) {
    return;
  }
  const left = pairing.value.expiresAt - Date.now();
  if (left <= 0) {
    closePairing("期限が切れました。もう一度「登録用の QR を表示」を押してください。");
    return;
  }
  remainingText.textContent = formatRemaining(left);
}

function openPairing(value: Pairing): void {
  pairing = { value, devicesBefore: current?.devices.length ?? 0 };
  qrBox.replaceChildren(...(value.qr ? [drawQr(value.qr)] : []));
  codeText.textContent = value.code;
  pairUrl.textContent = current?.url ?? "";
  pairResult.hidden = true;
  pairingBox.hidden = false;
  tickPairing();
  window.clearInterval(countdown);
  countdown = window.setInterval(tickPairing, 1000);
}

function closePairing(result: string): void {
  pairing = null;
  window.clearInterval(countdown);
  pairingBox.hidden = true;
  qrBox.replaceChildren();
  pairResult.textContent = result;
  pairResult.hidden = result === "";
}

enabled.addEventListener("change", () => {
  enabled.disabled = true;
  invoke("set_remote_access", { enabled: enabled.checked })
    .catch((error) => showError("設定を変更", error))
    .finally(() => {
      enabled.disabled = false;
    });
});

// 初回は承認の URL を用意してから開くので、少し時間がかかる
login.addEventListener("click", () => {
  login.disabled = true;
  login.textContent = "ページを開いています…";
  window.setTimeout(() => {
    login.disabled = false;
    login.textContent = "ブラウザで承認";
  }, 5000);
  invoke("open_tailscale_login").catch((error) => showError("承認のページを開", error));
});

machines.addEventListener("click", () => {
  invoke("open_tailscale_admin", { page: "machines" }).catch((error) =>
    showError("管理画面を開", error),
  );
});

dns.addEventListener("click", () => {
  invoke("open_tailscale_admin", { page: "dns" }).catch((error) =>
    showError("DNS 設定を開", error),
  );
});

pairButton.addEventListener("click", () => {
  invoke<Pairing>("start_pairing")
    .then(openPairing)
    .catch((error) => showError("登録を開始", error));
});

pairCancel.addEventListener("click", () => {
  if (pairing) {
    void invoke("cancel_pairing", { code: pairing.value.code });
  }
  closePairing("");
});

// 登録の途中で閉じたら、使わなかったコードを取り下げる
window.addEventListener("pagehide", () => {
  if (pairing) {
    void invoke("cancel_pairing", { code: pairing.value.code });
  }
});

logout.addEventListener("click", () => {
  const message =
    "Tailscale からログアウトしますか？\nもう一度使うには、ブラウザでの承認が必要になります。登録済みの端末はそのまま残ります。";
  if (window.confirm(message)) {
    void invoke("logout_tailscale");
  }
});

await listen<Snapshot>("snapshot", (event) => render(event.payload.remote));
render((await invoke<Snapshot>("get_snapshot")).remote);
