//! スマホから見る機能（`spec/README.md`）をアプリに組み込む。
//!
//! 設定「remoteAccess」がオンの間だけ、127.0.0.1 の API（`remote::server`）と、それを tailnet に公開する
//! 補助プログラム（`remote::sidecar`）を動かす。状態は画面の Snapshot の `remote` で伝える。

use crate::state::{self, AppState};
use monitor_core::monitor::RoomView;
use remote::devices::{DeviceInfo, DeviceStore};
use remote::pairing::{self, PairingCodes};
use remote::qr::{self, Qr};
use remote::room::RoomFeed;
use remote::server::{self, Deps, Server};
use remote::sidecar::{self, Sidecar, SidecarConfig, TailscaleStatus};
use serde::Serialize;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use tauri::{AppHandle, Manager};
use tauri_plugin_opener::OpenerExt;

/// 配布物で exe の隣に置く補助プログラム
const SIDECAR_EXE: &str = "VRChatRoomMonitor-Tailscale.exe";
/// 開発中は scripts/build-sidecar.ps1 が作ったものを使う
const DEV_SIDECAR: &str =
    "../sidecar/tsnet/bin/VRChatRoomMonitor-Tailscale-x86_64-pc-windows-msvc.exe";
const TAILSCALE_DNS_URL: &str = "https://login.tailscale.com/admin/dns";
const TAILSCALE_MACHINES_URL: &str = "https://login.tailscale.com/admin/machines";

pub struct Remote {
    devices: Arc<Mutex<DeviceStore>>,
    pairing: Arc<Mutex<PairingCodes>>,
    room: RoomFeed,
    tailscale: Arc<Mutex<Tracked>>,
    running: Mutex<Option<Running>>,
    /// 有効なのに API を起動できなかった理由
    error: Mutex<Option<String>>,
    /// 起動と停止を 1 つずつ行う（停止中の補助プログラムと新しいものが同じ保存先を使わないように）
    syncing: Mutex<()>,
    /// 承認のページを開くよう求められたが、まだ URL が無い（届いたら開く）
    open_login_when_ready: Arc<AtomicBool>,
    state_dir: PathBuf,
    version: String,
}

/// 補助プログラムの状態。止めた後に届いた古い報告で上書きしないよう、起動ごとに番号を進める。
#[derive(Default)]
struct Tracked {
    generation: u64,
    status: TailscaleStatus,
}

/// 動いている API と補助プログラム。補助プログラムから先に止める（宣言の順に破棄される）。
struct Running {
    sidecar: Option<Sidecar>,
    _server: Server,
}

/// 画面に渡す状態。
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RemoteView {
    enabled: bool,
    error: Option<String>,
    tailscale: TailscaleStatus,
    /// スマホが接続する URL（接続中のときだけ）
    url: Option<String>,
    devices: Vec<DeviceInfo>,
}

/// 設定画面で始めた登録。
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PairingView {
    code: String,
    expires_at: i64,
    /// QR の中身。アプリの Tailscale 端末が接続中でないと URL が分からないので None
    link: Option<String>,
    qr: Option<Qr>,
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().expect("lock is never poisoned")
}

impl Remote {
    pub fn new(data_dir: &Path, version: String) -> Self {
        Self {
            devices: Arc::new(Mutex::new(DeviceStore::load(
                &data_dir.join("remote-devices.json"),
            ))),
            pairing: Arc::new(Mutex::new(PairingCodes::default())),
            room: RoomFeed::default(),
            tailscale: Arc::default(),
            running: Mutex::new(None),
            error: Mutex::new(None),
            syncing: Mutex::new(()),
            open_login_when_ready: Arc::default(),
            state_dir: data_dir.join("tailscale"),
            version,
        }
    }

    pub fn view(&self, enabled: bool) -> RemoteView {
        let tailscale = lock(&self.tailscale).status.clone();
        RemoteView {
            enabled,
            error: lock(&self.error).clone(),
            url: tailscale.url(),
            tailscale,
            devices: lock(&self.devices).list(),
        }
    }

    /// スマホに渡すルームの状況を更新する。変化を待っている要求には、ここで知らせる。
    pub fn publish_room(&self, room: &RoomView) {
        self.room.publish(room);
    }
}

fn sidecar_program() -> Option<PathBuf> {
    let beside = std::env::current_exe().ok()?.parent()?.join(SIDECAR_EXE);
    if beside.exists() {
        return Some(beside);
    }
    let dev = Path::new(env!("CARGO_MANIFEST_DIR")).join(DEV_SIDECAR);
    (cfg!(debug_assertions) && dev.exists()).then_some(dev)
}

/// 設定に合わせて API と補助プログラムを起動・停止する。補助プログラムの停止を数秒待つことがある。
pub fn sync(app: &AppHandle) {
    let state = app.state::<AppState>();
    let remote = &state.remote;
    let _syncing = lock(&remote.syncing);
    let enabled = state.lock().settings.remote_access;
    let running = lock(&remote.running).is_some();
    if enabled && !running {
        match start(app, remote) {
            Ok(started) => {
                *lock(&remote.running) = Some(started);
                *lock(&remote.error) = None;
            }
            Err(error) => *lock(&remote.error) = Some(error),
        }
    } else if !enabled {
        stop(remote);
        *lock(&remote.error) = None;
    }
    state::publish(app);
}

/// アプリの終了時や更新のインストール前に、補助プログラムを止める。
pub fn shutdown(app: &AppHandle) {
    let state = app.state::<AppState>();
    let _syncing = lock(&state.remote.syncing);
    stop(&state.remote);
}

fn stop(remote: &Remote) {
    let running = lock(&remote.running).take();
    drop(running);
    remote.open_login_when_ready.store(false, Ordering::SeqCst);
    let mut tracked = lock(&remote.tailscale);
    tracked.generation += 1;
    tracked.status = TailscaleStatus::Off;
}

fn start(app: &AppHandle, remote: &Remote) -> Result<Running, String> {
    let deps = Deps {
        devices: remote.devices.clone(),
        pairing: remote.pairing.clone(),
        room: remote.room.clone(),
        owner: {
            let tailscale = remote.tailscale.clone();
            Arc::new(move || lock(&tailscale).status.owner().map(str::to_string))
        },
        on_devices_changed: {
            let app = app.clone();
            Arc::new(move || state::publish(&app))
        },
        version: remote.version.clone(),
        long_poll: server::LONG_POLL,
    };
    let server = Server::start(deps)
        .map_err(|error| format!("スマホ向けの接続口を開けませんでした: {error}"))?;
    let program = sidecar_program();
    let generation = {
        let mut tracked = lock(&remote.tailscale);
        tracked.generation += 1;
        tracked.status = if program.is_some() {
            TailscaleStatus::Starting
        } else {
            TailscaleStatus::Unavailable
        };
        tracked.generation
    };
    let sidecar = program.map(|program| {
        let config = SidecarConfig {
            program,
            state_dir: remote.state_dir.clone(),
            hostname: sidecar::HOSTNAME.into(),
            backend_port: server.port(),
            restart_delays: sidecar::RESTART_DELAYS,
        };
        let tailscale = remote.tailscale.clone();
        let open_login = remote.open_login_when_ready.clone();
        let app = app.clone();
        Sidecar::start(config, move |status| {
            let auth_url = match &status {
                TailscaleStatus::NeedsLogin { auth_url } => auth_url.clone(),
                _ => None,
            };
            {
                let mut tracked = lock(&tailscale);
                if tracked.generation != generation {
                    return;
                }
                tracked.status = status;
            }
            if let Some(url) = auth_url
                && open_login.swap(false, Ordering::SeqCst)
            {
                let _ = app.opener().open_url(url, None::<&str>);
            }
            state::publish(&app);
        })
    });
    Ok(Running {
        sidecar,
        _server: server,
    })
}

fn with_sidecar(remote: &Remote, action: impl FnOnce(&Sidecar)) {
    if let Some(sidecar) = lock(&remote.running)
        .as_ref()
        .and_then(|running| running.sidecar.as_ref())
    {
        action(sidecar);
    }
}

/// スマホの登録を始める。
pub fn start_pairing(remote: &Remote) -> Result<PairingView, String> {
    if lock(&remote.running).is_none() {
        return Err("スマホからの接続が無効です".into());
    }
    let new = lock(&remote.pairing).create(remote::now_millis());
    let link = lock(&remote.tailscale)
        .status
        .url()
        .map(|url| pairing::link(&url, &new.code));
    Ok(PairingView {
        qr: link.as_deref().and_then(qr::encode),
        link,
        code: new.code,
        expires_at: new.expires_at,
    })
}

pub fn cancel_pairing(remote: &Remote, code: &str) {
    lock(&remote.pairing).cancel(code);
}

pub fn revoke_device(app: &AppHandle, id: &str) -> Result<(), String> {
    let revoked = lock(&app.state::<AppState>().remote.devices).revoke(id);
    revoked.map_err(|error| format!("登録を解除できませんでした: {error}"))?;
    state::publish(app);
    Ok(())
}

/// ブラウザで端末を承認するページを開く。承認の URL がまだ無ければ補助プログラムに求め、
/// 届いたときに開く。
pub fn open_login(app: &AppHandle) -> Result<(), String> {
    let remote = &app.state::<AppState>().remote;
    let status = lock(&remote.tailscale).status.clone();
    match status {
        TailscaleStatus::NeedsLogin {
            auth_url: Some(url),
        } => app
            .opener()
            .open_url(url, None::<&str>)
            .map_err(|error| error.to_string()),
        _ => {
            remote.open_login_when_ready.store(true, Ordering::SeqCst);
            with_sidecar(remote, Sidecar::login);
            Ok(())
        }
    }
}

pub fn logout(app: &AppHandle) {
    with_sidecar(&app.state::<AppState>().remote, Sidecar::logout);
}

/// Tailscale の管理画面を開く。開けるのは決まったページだけ。
pub fn open_admin(app: &AppHandle, page: &str) -> Result<(), String> {
    let url = match page {
        "dns" => TAILSCALE_DNS_URL,
        "machines" => TAILSCALE_MACHINES_URL,
        _ => return Err(format!("unknown page: {page}")),
    };
    app.opener()
        .open_url(url, None::<&str>)
        .map_err(|error| error.to_string())
}
