//! スマホのアプリ向けの HTTP API（`spec/README.md`）。127.0.0.1 の空いているポートだけで待ち受け、
//! 外への公開は補助プログラム（[`crate::sidecar`]）が行う。
//!
//! ```text
//! POST /api/v1/pair    {"code", "name"} -> {"token", "device"}
//! GET  /api/v1/ping    接続確認
//! GET  /api/v1/room    ルームの状況（?after=<revision> で変化を待つ）
//! POST /api/v1/unpair  自分の登録の解除
//! ```

use crate::devices::{DEFAULT_NAME, DeviceStore};
use crate::pairing::PairingCodes;
use crate::room::RoomFeed;
use crate::{lock, now_millis};
use http_body_util::{BodyExt, Full, Limited};
use hyper::body::{Bytes, Incoming};
use hyper::header::{self, HeaderValue};
use hyper::server::conn::http1;
use hyper::service::service_fn;
use hyper::{Method, Request, Response, StatusCode};
use hyper_util::rt::{TokioIo, TokioTimer};
use serde::Deserialize;
use std::collections::VecDeque;
use std::convert::Infallible;
use std::io;
use std::net::{Ipv4Addr, TcpListener as StdTcpListener};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::Duration;
use tokio::net::TcpListener;
use tokio::sync::oneshot;

pub const APP_NAME: &str = "VRChat Room Monitor";
/// `GET /api/v1/room?after=` が変化を待つ最大の時間
pub const LONG_POLL: Duration = Duration::from_secs(25);
const HEADER_TIMEOUT: Duration = Duration::from_secs(15);
const MAX_BODY_BYTES: usize = 16 * 1024;
const MAX_CODE_CHARS: usize = 64;
/// 登録の失敗を許す回数（すべての接続元の合計で 1 分あたり）
const MAX_PAIR_FAILURES_PER_MINUTE: usize = 20;
const LOGIN_HEADER: &str = "tailscale-user-login";
const ACCOUNT_NOT_ALLOWED: &str = "account not allowed";

type Callback<T> = Arc<dyn Fn() -> T + Send + Sync>;

/// API が使うアプリの状態。
#[derive(Clone)]
pub struct Deps {
    pub devices: Arc<Mutex<DeviceStore>>,
    pub pairing: Arc<Mutex<PairingCodes>>,
    pub room: RoomFeed,
    /// アプリの Tailscale 端末を承認したアカウント。端末が未接続で分からないときは None
    pub owner: Callback<Option<String>>,
    /// 端末の登録や解除があったとき（設定画面の一覧を更新する）
    pub on_devices_changed: Callback<()>,
    pub version: String,
    pub long_poll: Duration,
}

/// 動いている API。破棄すると止まる。
#[derive(Debug)]
pub struct Server {
    port: u16,
    shutdown: Option<oneshot::Sender<()>>,
    thread: Option<thread::JoinHandle<()>>,
}

impl Server {
    /// 127.0.0.1 の空いているポートで待ち受けを始める。処理は専用のスレッドで行う。
    pub fn start(deps: Deps) -> io::Result<Self> {
        let listener = StdTcpListener::bind((Ipv4Addr::LOCALHOST, 0))?;
        listener.set_nonblocking(true)?;
        let port = listener.local_addr()?.port();
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()?;
        let (shutdown, stop) = oneshot::channel();
        let thread = thread::Builder::new()
            .name("remote-api".into())
            .spawn(move || runtime.block_on(serve(listener, Arc::new(deps), stop)))?;
        Ok(Self {
            port,
            shutdown: Some(shutdown),
            thread: Some(thread),
        })
    }

    pub fn port(&self) -> u16 {
        self.port
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        if let Some(shutdown) = self.shutdown.take() {
            let _ = shutdown.send(());
        }
        // スレッドの終了とともに、変化を待っている要求も打ち切られる
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

async fn serve(listener: StdTcpListener, deps: Arc<Deps>, mut stop: oneshot::Receiver<()>) {
    let Ok(listener) = TcpListener::from_std(listener) else {
        return;
    };
    let limiter = Arc::new(Mutex::new(PairLimiter::default()));
    loop {
        let accepted = tokio::select! {
            _ = &mut stop => break,
            accepted = listener.accept() => accepted,
        };
        let Ok((stream, _)) = accepted else {
            // 接続を受けられない状態が続いても、空回りしないよう少し待つ
            tokio::time::sleep(Duration::from_millis(100)).await;
            continue;
        };
        let deps = deps.clone();
        let limiter = limiter.clone();
        tokio::spawn(async move {
            let service = service_fn(move |request| {
                let deps = deps.clone();
                let limiter = limiter.clone();
                async move { Ok::<_, Infallible>(handle(request, &deps, &limiter).await) }
            });
            let _ = http1::Builder::new()
                .timer(TokioTimer::new())
                .header_read_timeout(HEADER_TIMEOUT)
                .serve_connection(TokioIo::new(stream), service)
                .await;
        });
    }
}

type Reply = Response<Full<Bytes>>;

async fn handle(request: Request<Incoming>, deps: &Deps, limiter: &Mutex<PairLimiter>) -> Reply {
    if !is_allowed_host(header(&request, header::HOST.as_str())) {
        return error(StatusCode::MISDIRECTED_REQUEST, "misdirected request");
    }
    let login = header(&request, LOGIN_HEADER).map(str::to_string);
    let path = request.uri().path().to_string();
    match path.strip_prefix("/api/v1/") {
        Some("pair") => pair(request, login, deps, limiter).await,
        Some(route) => api(route, request, login, deps).await,
        None => error(StatusCode::NOT_FOUND, "not found"),
    }
}

/// 正しい要求の Host は、待ち受けている 127.0.0.1 か、補助プログラムが中継した tailnet の名前だけ。
/// それ以外を断るのは、ブラウザで開いた悪意のあるページから DNS を使って 127.0.0.1 へ届かせる攻撃を防ぐため。
pub fn is_allowed_host(host: Option<&str>) -> bool {
    let Some(host) = host else {
        return false;
    };
    let name = match host.rsplit_once(':') {
        Some((name, port)) if !port.is_empty() && port.bytes().all(|b| b.is_ascii_digit()) => name,
        _ => host,
    };
    let name = name.to_ascii_lowercase();
    if matches!(name.as_str(), "127.0.0.1" | "localhost" | "[::1]") {
        return true;
    }
    let Some(prefix) = name.strip_suffix(".ts.net") else {
        return false;
    };
    !prefix.is_empty()
        && prefix.split('.').all(|label| {
            !label.is_empty()
                && label
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b == b'-')
        })
}

/// 持ち主が分からないあいだ（端末が未接続で、要求はこの PC の中からしか来られない）は、合言葉だけで判断する。
fn is_allowed_login(deps: &Deps, login: &str) -> bool {
    (deps.owner)().is_none_or(|owner| owner.eq_ignore_ascii_case(login))
}

#[derive(Deserialize)]
struct PairRequest {
    code: String,
    #[serde(default)]
    name: Option<String>,
}

async fn pair(
    request: Request<Incoming>,
    login: Option<String>,
    deps: &Deps,
    limiter: &Mutex<PairLimiter>,
) -> Reply {
    if request.method() != Method::POST {
        return method_not_allowed("POST");
    }
    let Some(login) = login else {
        return error(StatusCode::UNAUTHORIZED, "unauthorized");
    };
    if !is_allowed_login(deps, &login) {
        return error(StatusCode::FORBIDDEN, ACCOUNT_NOT_ALLOWED);
    }
    let now = now_millis();
    if lock(limiter).is_blocked(now) {
        let mut reply = error(StatusCode::TOO_MANY_REQUESTS, "too many attempts");
        reply
            .headers_mut()
            .insert(header::RETRY_AFTER, HeaderValue::from_static("60"));
        return reply;
    }
    if !is_json(&request) {
        return error(
            StatusCode::UNSUPPORTED_MEDIA_TYPE,
            "expected application/json",
        );
    }
    let body = match read_body(request).await {
        Ok(body) => body,
        Err(reply) => return *reply,
    };
    let Ok(parsed) = serde_json::from_slice::<PairRequest>(&body) else {
        return error(StatusCode::BAD_REQUEST, "invalid request");
    };
    let valid = parsed.code.chars().count() <= MAX_CODE_CHARS
        && lock(&deps.pairing).consume(&parsed.code, now);
    if !valid {
        lock(limiter).fail(now);
        return error(StatusCode::FORBIDDEN, "invalid or expired code");
    }
    let name = parsed.name.as_deref().unwrap_or(DEFAULT_NAME);
    let created = lock(&deps.devices).create(name, &login, now);
    let Ok((device, token)) = created else {
        return error(StatusCode::INTERNAL_SERVER_ERROR, "internal error");
    };
    (deps.on_devices_changed)();
    json(
        StatusCode::OK,
        serde_json::json!({ "token": token, "device": device.name }).to_string(),
    )
}

async fn api(route: &str, request: Request<Incoming>, login: Option<String>, deps: &Deps) -> Reply {
    if let Some(login) = &login
        && !is_allowed_login(deps, login)
    {
        return error(StatusCode::FORBIDDEN, ACCOUNT_NOT_ALLOWED);
    }
    let device = match (bearer(&request), &login) {
        (Some(token), Some(login)) => lock(&deps.devices).authenticate(token, login, now_millis()),
        _ => None,
    };
    let Some(device) = device else {
        return unauthorized();
    };
    let method = request.method().clone();
    match route {
        "ping" if method == Method::GET => json(
            StatusCode::OK,
            serde_json::json!({ "app": APP_NAME, "version": deps.version, "device": device.name })
                .to_string(),
        ),
        "room" if method == Method::GET => room(request.uri().query(), &device.id, deps).await,
        "unpair" if method == Method::POST => {
            if lock(&deps.devices).revoke(&device.id).is_err() {
                return error(StatusCode::INTERNAL_SERVER_ERROR, "internal error");
            }
            (deps.on_devices_changed)();
            no_content()
        }
        "ping" | "room" => method_not_allowed("GET"),
        "unpair" => method_not_allowed("POST"),
        _ => error(StatusCode::NOT_FOUND, "not found"),
    }
}

async fn room(query: Option<&str>, device_id: &str, deps: &Deps) -> Reply {
    let after = match query_param(query, "after").map(str::parse::<u64>) {
        None => None,
        Some(Ok(after)) => Some(after),
        Some(Err(_)) => return error(StatusCode::BAD_REQUEST, "invalid after"),
    };
    let mut receiver = deps.room.subscribe();
    let mut current = receiver.borrow_and_update().clone();
    if after == Some(current.revision) {
        // 待っている間にこの端末の登録が解除されたら（PC の設定画面からでも）、待ち時間を待たずに 401 を返す。
        // 受け口を作ってから確かめるので、合言葉を確かめた直後の解除も取りこぼさない
        let (mut revocations, registered) = {
            let devices = lock(&deps.devices);
            (devices.revocations(), devices.contains(device_id))
        };
        if !registered {
            return unauthorized();
        }
        let deadline = tokio::time::Instant::now() + deps.long_poll;
        loop {
            tokio::select! {
                changed = receiver.changed() => {
                    if changed.is_err() {
                        return no_content();
                    }
                    current = receiver.borrow_and_update().clone();
                    break;
                }
                revoked = revocations.changed() => {
                    if revoked.is_err() {
                        return no_content();
                    }
                    if !lock(&deps.devices).contains(device_id) {
                        return unauthorized();
                    }
                }
                () = tokio::time::sleep_until(deadline) => return no_content(),
            }
        }
    }
    json(
        StatusCode::OK,
        format!(
            r#"{{"revision":{},"serverTime":{},"room":{}}}"#,
            current.revision,
            now_millis(),
            current.json
        ),
    )
}

/// 登録の失敗の記録。1 分の間に上限を超えたら、しばらく登録を受け付けない。
#[derive(Debug, Default)]
struct PairLimiter {
    failures: VecDeque<i64>,
}

impl PairLimiter {
    fn is_blocked(&mut self, now: i64) -> bool {
        while self
            .failures
            .front()
            .is_some_and(|&time| time <= now - 60_000)
        {
            self.failures.pop_front();
        }
        self.failures.len() >= MAX_PAIR_FAILURES_PER_MINUTE
    }

    fn fail(&mut self, now: i64) {
        self.failures.push_back(now);
    }
}

fn header<'a>(request: &'a Request<Incoming>, name: &str) -> Option<&'a str> {
    request
        .headers()
        .get(name)
        .and_then(|value| value.to_str().ok())
        .filter(|value| !value.is_empty())
}

fn bearer(request: &Request<Incoming>) -> Option<&str> {
    header(request, header::AUTHORIZATION.as_str())?
        .strip_prefix("Bearer ")
        .filter(|token| {
            (16..=128).contains(&token.len())
                && token
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
        })
}

fn is_json(request: &Request<Incoming>) -> bool {
    header(request, header::CONTENT_TYPE.as_str()).is_some_and(|value| {
        let media = value.split(';').next().unwrap_or_default().trim();
        media.eq_ignore_ascii_case("application/json")
    })
}

/// 失敗したときは、そのまま返す応答（大きいので Box に入れる）。
async fn read_body(request: Request<Incoming>) -> Result<Bytes, Box<Reply>> {
    match Limited::new(request.into_body(), MAX_BODY_BYTES)
        .collect()
        .await
    {
        Ok(collected) => Ok(collected.to_bytes()),
        Err(error) if error.is::<http_body_util::LengthLimitError>() => Err(Box::new(self::error(
            StatusCode::PAYLOAD_TOO_LARGE,
            "request too large",
        ))),
        Err(_) => Err(Box::new(self::error(
            StatusCode::BAD_REQUEST,
            "invalid request",
        ))),
    }
}

fn query_param<'a>(query: Option<&'a str>, name: &str) -> Option<&'a str> {
    query?
        .split('&')
        .filter_map(|pair| pair.split_once('='))
        .find(|(key, _)| *key == name)
        .map(|(_, value)| value)
}

fn reply(status: StatusCode, body: Bytes) -> Reply {
    let mut reply = Response::new(Full::new(body));
    *reply.status_mut() = status;
    let headers = reply.headers_mut();
    headers.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    headers.insert(
        header::X_CONTENT_TYPE_OPTIONS,
        HeaderValue::from_static("nosniff"),
    );
    reply
}

fn json(status: StatusCode, body: String) -> Reply {
    let mut reply = reply(status, Bytes::from(body));
    reply.headers_mut().insert(
        header::CONTENT_TYPE,
        HeaderValue::from_static("application/json; charset=utf-8"),
    );
    reply
}

fn error(status: StatusCode, message: &str) -> Reply {
    json(status, serde_json::json!({ "error": message }).to_string())
}

fn unauthorized() -> Reply {
    let mut reply = error(StatusCode::UNAUTHORIZED, "unauthorized");
    reply
        .headers_mut()
        .insert(header::WWW_AUTHENTICATE, HeaderValue::from_static("Bearer"));
    reply
}

fn no_content() -> Reply {
    reply(StatusCode::NO_CONTENT, Bytes::new())
}

fn method_not_allowed(allow: &'static str) -> Reply {
    let mut reply = error(StatusCode::METHOD_NOT_ALLOWED, "method not allowed");
    reply
        .headers_mut()
        .insert(header::ALLOW, HeaderValue::from_static(allow));
    reply
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn allows_only_loopback_and_tailnet_hosts() {
        for host in [
            "127.0.0.1",
            "127.0.0.1:50000",
            "localhost:8080",
            "[::1]:80",
            "vrchat-room-monitor.tail0000.ts.net",
            "VRChat-Room-Monitor.Tail0000.TS.NET:443",
        ] {
            assert!(is_allowed_host(Some(host)), "{host}");
        }
        for host in [
            "",
            "example.com",
            "evil.ts.net.example.com",
            ".ts.net",
            "a..ts.net",
            "a_b.ts.net",
            "127.0.0.2",
        ] {
            assert!(!is_allowed_host(Some(host)), "{host}");
        }
        assert!(!is_allowed_host(None));
    }

    #[test]
    fn pair_failures_are_limited_per_minute() {
        let mut limiter = PairLimiter::default();
        for _ in 0..MAX_PAIR_FAILURES_PER_MINUTE {
            assert!(!limiter.is_blocked(0));
            limiter.fail(0);
        }
        assert!(limiter.is_blocked(59_999));
        assert!(!limiter.is_blocked(60_000));
    }

    #[test]
    fn reads_query_parameters() {
        assert_eq!(query_param(Some("a=1&after=42"), "after"), Some("42"));
        assert_eq!(query_param(Some("after"), "after"), None);
        assert_eq!(query_param(None, "after"), None);
    }
}
