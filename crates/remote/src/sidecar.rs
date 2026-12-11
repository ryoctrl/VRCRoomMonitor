//! API を利用者の tailnet に公開する補助プログラム（`sidecar/tsnet`）を動かし、その状態を受け取る。
//!
//! 補助プログラムとは標準入出力の JSON 行でやり取りする。標準出力からは状態の報告（`{"type":"status", ...}`）を
//! 受け取り、標準入力へは `{"cmd":"login"}` / `{"cmd":"logout"}` を送る。標準入力を閉じると補助プログラムは終了する
//! （アプリが異常終了した場合も、入力が閉じるので一緒に終了する）。

use crate::lock;
use serde::{Deserialize, Serialize};
use std::io::{BufRead, BufReader, Write};
use std::path::PathBuf;
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, RecvTimeoutError};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

/// tailnet での端末名（既に使われていると Tailscale が番号を付ける）。証明書の公開記録に載る
pub const HOSTNAME: &str = "vrchat-room-monitor";
/// 補助プログラムが自分で終了したときに、起動し直すまで待つ時間（失敗が続くほど長くする）
pub const RESTART_DELAYS: &[Duration] = &[
    Duration::from_secs(2),
    Duration::from_secs(5),
    Duration::from_secs(15),
    Duration::from_secs(60),
];
/// 止めるときに、入力を閉じてから終了を待つ時間。過ぎたら強制的に終了させる
const STOP_TIMEOUT: Duration = Duration::from_secs(3);

/// アプリの Tailscale 端末の状態。
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
#[serde(
    tag = "state",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
pub enum TailscaleStatus {
    /// スマホからの接続が無効
    #[default]
    Off,
    /// この版には補助プログラムが入っていない
    Unavailable,
    /// 接続中、または HTTPS の準備中
    Starting,
    /// ブラウザでの承認が必要
    NeedsLogin {
        auth_url: Option<String>,
    },
    /// tailnet の管理者による端末の承認が必要
    NeedsApproval,
    /// tailnet で MagicDNS と HTTPS 証明書が無効
    NeedsHttps,
    /// `https://<dns_name>` で tailnet から接続できる
    Running {
        dns_name: String,
        /// 端末を承認したアカウント。このアカウントの端末だけが接続できる
        owner: Option<String>,
    },
    Error {
        message: String,
    },
}

impl TailscaleStatus {
    pub fn owner(&self) -> Option<&str> {
        match self {
            Self::Running { owner, .. } => owner.as_deref(),
            _ => None,
        }
    }

    /// スマホが接続する URL。
    pub fn url(&self) -> Option<String> {
        match self {
            Self::Running { dns_name, .. } => Some(format!("https://{dns_name}")),
            _ => None,
        }
    }
}

/// 補助プログラムの 1 行の報告（`sidecar/tsnet/main.go` の `statusMsg`）。
#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct StatusLine {
    #[serde(rename = "type")]
    kind: String,
    /// Tailscale の状態（NeedsLogin、NeedsMachineAuth、Starting、Running など）
    state: String,
    #[serde(rename = "authURL")]
    auth_url: Option<String>,
    #[serde(rename = "dnsName")]
    dns_name: Option<String>,
    #[serde(rename = "magicDNS")]
    magic_dns: Option<bool>,
    https: Option<bool>,
    serving: Option<bool>,
    owner: Option<String>,
    error: Option<String>,
}

/// 報告の 1 行を状態にする。報告ではない行は None。
pub fn parse_line(line: &str) -> Option<TailscaleStatus> {
    let line: StatusLine = serde_json::from_str(line).ok()?;
    if line.kind != "status" || line.state.is_empty() {
        return None;
    }
    let non_empty = |value: Option<String>| value.filter(|value| !value.is_empty());
    Some(match line.state.as_str() {
        "Error" => TailscaleStatus::Error {
            message: non_empty(line.error).unwrap_or_else(|| "不明なエラー".into()),
        },
        "NeedsLogin" => TailscaleStatus::NeedsLogin {
            auth_url: line.auth_url.filter(|url| is_tailscale_url(url)),
        },
        "NeedsMachineAuth" => TailscaleStatus::NeedsApproval,
        "Running" => match (line.serving, non_empty(line.dns_name)) {
            (Some(true), Some(dns_name)) => TailscaleStatus::Running {
                dns_name,
                owner: non_empty(line.owner),
            },
            _ if line.magic_dns == Some(false) || line.https == Some(false) => {
                TailscaleStatus::NeedsHttps
            }
            _ => TailscaleStatus::Starting,
        },
        _ => TailscaleStatus::Starting,
    })
}

/// ブラウザで開くのは、Tailscale の承認ページだけにする。
pub fn is_tailscale_url(url: &str) -> bool {
    if url.chars().any(|c| c.is_control() || c.is_whitespace()) {
        return false;
    }
    let Some(rest) = url.strip_prefix("https://") else {
        return false;
    };
    let authority = rest.split(['/', '?', '#']).next().unwrap_or_default();
    if authority.contains('@') {
        return false;
    }
    let host = authority
        .split(':')
        .next()
        .unwrap_or_default()
        .to_ascii_lowercase();
    host == "tailscale.com" || host.ends_with(".tailscale.com")
}

#[derive(Debug, Clone)]
pub struct SidecarConfig {
    pub program: PathBuf,
    /// 端末の鍵などの保存先
    pub state_dir: PathBuf,
    pub hostname: String,
    /// 中継先の API のポート（127.0.0.1）
    pub backend_port: u16,
    pub restart_delays: &'static [Duration],
}

type OnStatus = Box<dyn Fn(TailscaleStatus) + Send + Sync>;

struct Shared {
    stopped: AtomicBool,
    stdin: Mutex<Option<ChildStdin>>,
    child: Mutex<Option<Child>>,
    on_status: OnStatus,
}

/// 動いている補助プログラム。終了すると起動し直す。破棄すると止まる。
pub struct Sidecar {
    shared: Arc<Shared>,
    wake: mpsc::Sender<()>,
    done: mpsc::Receiver<()>,
    thread: Option<thread::JoinHandle<()>>,
}

impl Sidecar {
    /// 補助プログラムを起動する。状態の変化は `on_status` で別のスレッドから知らせる（この関数の中からは呼ばない）。
    pub fn start(
        config: SidecarConfig,
        on_status: impl Fn(TailscaleStatus) + Send + Sync + 'static,
    ) -> Self {
        let shared = Arc::new(Shared {
            stopped: AtomicBool::new(false),
            stdin: Mutex::new(None),
            child: Mutex::new(None),
            on_status: Box::new(on_status),
        });
        let (wake, sleeping) = mpsc::channel();
        let (finished, done) = mpsc::channel();
        let thread = {
            let shared = shared.clone();
            thread::Builder::new()
                .name("tailscale-sidecar".into())
                .spawn(move || {
                    supervise(&config, &shared, &sleeping);
                    let _ = finished.send(());
                })
                .ok()
        };
        Self {
            shared,
            wake,
            done,
            thread,
        }
    }

    /// 新しい承認 URL を求める（前の URL の期限が切れた場合など）。
    pub fn login(&self) {
        self.send(r#"{"cmd":"login"}"#);
    }

    /// tailnet からログアウトする。もう一度使うには、ブラウザでの承認が必要になる。
    pub fn logout(&self) {
        self.send(r#"{"cmd":"logout"}"#);
    }

    fn send(&self, line: &str) {
        if let Some(stdin) = lock(&self.shared.stdin).as_mut() {
            let _ = writeln!(stdin, "{line}").and_then(|()| stdin.flush());
        }
    }
}

impl Drop for Sidecar {
    fn drop(&mut self) {
        self.shared.stopped.store(true, Ordering::SeqCst);
        // 再起動を待っていれば起こし、動いていれば入力を閉じて終了させる
        let _ = self.wake.send(());
        drop(lock(&self.shared.stdin).take());
        if let Err(RecvTimeoutError::Timeout) = self.done.recv_timeout(STOP_TIMEOUT)
            && let Some(child) = lock(&self.shared.child).as_mut()
        {
            let _ = child.kill();
        }
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

fn supervise(config: &SidecarConfig, shared: &Shared, sleeping: &mpsc::Receiver<()>) {
    let stopped = || shared.stopped.load(Ordering::SeqCst);
    let mut failures = 0;
    while !stopped() {
        let ended = match spawn(config) {
            Ok(mut child) => {
                let stdout = child.stdout.take();
                *lock(&shared.stdin) = child.stdin.take();
                *lock(&shared.child) = Some(child);
                // 起動の途中で止められた場合は、ここで入力を閉じる
                if stopped() {
                    drop(lock(&shared.stdin).take());
                }
                if let Some(stdout) = stdout {
                    for line in BufReader::new(stdout).lines() {
                        let Ok(line) = line else { break };
                        let Some(status) = parse_line(&line) else {
                            continue;
                        };
                        if matches!(status, TailscaleStatus::Running { .. }) {
                            failures = 0;
                        }
                        if !stopped() {
                            (shared.on_status)(status);
                        }
                    }
                }
                drop(lock(&shared.stdin).take());
                let code = reap(shared);
                format!(
                    "補助プログラムが終了しました（終了コード {}）",
                    code.map_or_else(|| "不明".into(), |code| code.to_string())
                )
            }
            Err(error) => format!("補助プログラムを起動できません: {error}"),
        };
        if stopped() {
            break;
        }
        (shared.on_status)(TailscaleStatus::Error { message: ended });
        let delays = config.restart_delays;
        let delay = delays[failures.min(delays.len().saturating_sub(1))];
        failures += 1;
        // 止めるときは起こされる
        if sleeping.recv_timeout(delay) != Err(RecvTimeoutError::Timeout) {
            break;
        }
    }
}

/// 終了を待って終了コードを返す。出力を閉じたまま終わらない場合は、強制的に終了させる。
fn reap(shared: &Shared) -> Option<i32> {
    let deadline = Instant::now() + STOP_TIMEOUT;
    loop {
        {
            let mut guard = lock(&shared.child);
            let child = guard.as_mut()?;
            match child.try_wait() {
                Ok(Some(status)) => {
                    guard.take();
                    return status.code();
                }
                Ok(None) if Instant::now() >= deadline => {
                    let _ = child.kill();
                    let status = child.wait().ok();
                    guard.take();
                    return status.and_then(|status| status.code());
                }
                Ok(None) => {}
                Err(_) => {
                    guard.take();
                    return None;
                }
            }
        }
        thread::sleep(Duration::from_millis(50));
    }
}

fn spawn(config: &SidecarConfig) -> std::io::Result<Child> {
    let mut command = Command::new(&config.program);
    command
        .arg("--dir")
        .arg(&config.state_dir)
        .arg("--hostname")
        .arg(&config.hostname)
        .arg("--backend")
        .arg(format!("127.0.0.1:{}", config.backend_port))
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        /// コンソールのウィンドウを出さない
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        command.creation_flags(CREATE_NO_WINDOW);
    }
    command.spawn()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn status(json: &str) -> Option<TailscaleStatus> {
        parse_line(json)
    }

    #[test]
    fn reads_each_state() {
        assert_eq!(
            status(
                r#"{"type":"status","state":"NeedsLogin","authURL":"https://login.tailscale.com/a/abc"}"#
            ),
            Some(TailscaleStatus::NeedsLogin {
                auth_url: Some("https://login.tailscale.com/a/abc".into())
            })
        );
        assert_eq!(
            status(r#"{"type":"status","state":"NeedsMachineAuth"}"#),
            Some(TailscaleStatus::NeedsApproval)
        );
        assert_eq!(
            status(
                r#"{"type":"status","state":"Running","dnsName":"a.b.ts.net","magicDNS":true,"https":false,"serving":false}"#
            ),
            Some(TailscaleStatus::NeedsHttps)
        );
        assert_eq!(
            status(
                r#"{"type":"status","state":"Running","dnsName":"a.b.ts.net","magicDNS":true,"https":true,"serving":false}"#
            ),
            Some(TailscaleStatus::Starting)
        );
        let running = status(
            r#"{"type":"status","state":"Running","dnsName":"a.b.ts.net","magicDNS":true,"https":true,"serving":true,"owner":"owner@example.invalid"}"#,
        )
        .unwrap();
        assert_eq!(running.owner(), Some("owner@example.invalid"));
        assert_eq!(running.url().as_deref(), Some("https://a.b.ts.net"));
        assert_eq!(
            status(r#"{"type":"status","state":"Error","error":"boom"}"#),
            Some(TailscaleStatus::Error {
                message: "boom".into()
            })
        );
        assert_eq!(
            status(r#"{"type":"status","state":"Starting"}"#),
            Some(TailscaleStatus::Starting)
        );
    }

    #[test]
    fn ignores_other_lines() {
        assert_eq!(status("not json"), None);
        assert_eq!(status(r#"{"type":"log","state":"Running"}"#), None);
        assert_eq!(status(r#"{"type":"status"}"#), None);
    }

    #[test]
    fn opens_only_tailscale_pages() {
        assert!(is_tailscale_url("https://login.tailscale.com/a/abc"));
        assert!(is_tailscale_url("https://tailscale.com"));
        for url in [
            "http://login.tailscale.com/a/abc",
            "https://tailscale.com.example.invalid/",
            "https://evil.invalid/?tailscale.com",
            "https://login.tailscale.com@evil.invalid/",
            "https://login.tailscale.com/a b",
            "javascript:alert(1)",
        ] {
            assert!(!is_tailscale_url(url), "{url}");
        }
    }

    #[test]
    fn serializes_for_the_ui() {
        let running = TailscaleStatus::Running {
            dns_name: "a.b.ts.net".into(),
            owner: None,
        };
        let json = serde_json::to_value(running).unwrap();
        assert_eq!(json["state"], "running");
        assert_eq!(json["dnsName"], "a.b.ts.net");
        let login = serde_json::to_value(TailscaleStatus::NeedsLogin { auth_url: None }).unwrap();
        assert_eq!(login["state"], "needsLogin");
        assert!(login.get("authUrl").is_some());
    }
}
