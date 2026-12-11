//! HTTP API を実際に起動し、127.0.0.1 へ HTTP で要求して確かめる（spec/README.md）。

use monitor_core::monitor::{RoomView, Status};
use remote::devices::DeviceStore;
use remote::pairing::PairingCodes;
use remote::room::RoomFeed;
use remote::server::{Deps, Server};
use std::io::{Read, Write};
use std::net::TcpStream;
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

const OWNER: &str = "owner@example.invalid";

struct Fixture {
    server: Option<Server>,
    devices: Arc<Mutex<DeviceStore>>,
    pairing: Arc<Mutex<PairingCodes>>,
    room: RoomFeed,
    owner: Arc<Mutex<Option<String>>>,
    changes: Arc<AtomicUsize>,
    dir: PathBuf,
}

impl Fixture {
    fn new(test: &str) -> Self {
        let dir = std::env::temp_dir().join(format!("remote-server-{test}-{}", std::process::id()));
        let devices = Arc::new(Mutex::new(DeviceStore::load(
            &dir.join("remote-devices.json"),
        )));
        let pairing = Arc::new(Mutex::new(PairingCodes::default()));
        let room = RoomFeed::default();
        room.publish(&room_view("World"));
        let owner = Arc::new(Mutex::new(Some(OWNER.to_string())));
        let changes = Arc::new(AtomicUsize::new(0));
        let deps = Deps {
            devices: devices.clone(),
            pairing: pairing.clone(),
            room: room.clone(),
            owner: {
                let owner = owner.clone();
                Arc::new(move || owner.lock().unwrap().clone())
            },
            on_devices_changed: {
                let changes = changes.clone();
                Arc::new(move || {
                    changes.fetch_add(1, Ordering::SeqCst);
                })
            },
            version: "9.9.9".into(),
            long_poll: Duration::from_millis(500),
        };
        Self {
            server: Some(Server::start(deps).unwrap()),
            devices,
            pairing,
            room,
            owner,
            changes,
            dir,
        }
    }

    fn request(&self, method: &str, path: &str, headers: &[(&str, &str)], body: &str) -> Reply {
        let mut stream = TcpStream::connect(("127.0.0.1", self.port())).unwrap();
        stream
            .set_read_timeout(Some(Duration::from_secs(10)))
            .unwrap();
        let mut text = format!(
            "{method} {path} HTTP/1.1\r\nConnection: close\r\nContent-Length: {}\r\n",
            body.len()
        );
        if !headers
            .iter()
            .any(|(name, _)| name.eq_ignore_ascii_case("host"))
        {
            text.push_str("Host: 127.0.0.1\r\n");
        }
        for (name, value) in headers {
            text.push_str(&format!("{name}: {value}\r\n"));
        }
        text.push_str("\r\n");
        text.push_str(body);
        stream.write_all(text.as_bytes()).unwrap();
        let mut response = String::new();
        stream.read_to_string(&mut response).unwrap();
        let (head, body) = response.split_once("\r\n\r\n").unwrap();
        Reply {
            status: head[9..12].parse().unwrap(),
            head: head.to_ascii_lowercase(),
            body: body.to_string(),
        }
    }

    fn port(&self) -> u16 {
        self.server.as_ref().unwrap().port()
    }

    fn pair(&self, login: &str) -> Reply {
        let code = self
            .pairing
            .lock()
            .unwrap()
            .create(remote::now_millis())
            .code;
        self.request(
            "POST",
            "/api/v1/pair",
            &[
                ("Tailscale-User-Login", login),
                ("Content-Type", "application/json"),
            ],
            &format!(r#"{{"code": "{code}", "name": "iPhone"}}"#),
        )
    }

    fn token(&self) -> String {
        let reply = self.pair(OWNER);
        assert_eq!(reply.status, 200, "{}", reply.body);
        reply.json()["token"].as_str().unwrap().to_string()
    }

    fn get(&self, path: &str, token: &str) -> Reply {
        let auth = format!("Bearer {token}");
        self.request(
            "GET",
            path,
            &[("Authorization", &auth), ("Tailscale-User-Login", OWNER)],
            "",
        )
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

struct Reply {
    status: u16,
    head: String,
    body: String,
}

impl Reply {
    fn json(&self) -> serde_json::Value {
        serde_json::from_str(&self.body).unwrap()
    }
}

fn room_view(world: &str) -> RoomView {
    RoomView {
        status: Status::InRoom,
        problem: Some(r"ログが見つかりません: C:\Users\someone".into()),
        world_name: Some(world.into()),
        location: None,
        entered_at: Some(1),
        players: vec![],
        feed: vec![],
    }
}

#[test]
fn pairs_and_then_uses_the_token() {
    let app = Fixture::new("pair");
    let reply = app.pair(OWNER);
    assert_eq!(reply.status, 200, "{}", reply.body);
    assert!(reply.head.contains("cache-control: no-store"));
    let json = reply.json();
    assert_eq!(json["device"], "iPhone");
    let token = json["token"].as_str().unwrap();
    assert_eq!(app.changes.load(Ordering::SeqCst), 1);
    assert_eq!(app.devices.lock().unwrap().list()[0].login, OWNER);

    let ping = app.get("/api/v1/ping", token);
    assert_eq!(ping.status, 200);
    assert_eq!(
        ping.json(),
        serde_json::json!({ "app": "VRChat Room Monitor", "version": "9.9.9", "device": "iPhone" })
    );
}

#[test]
fn pairing_code_works_once() {
    let app = Fixture::new("once");
    let code = app
        .pairing
        .lock()
        .unwrap()
        .create(remote::now_millis())
        .code;
    let body = format!(r#"{{"code": "{code}"}}"#);
    let headers = [
        ("Tailscale-User-Login", OWNER),
        ("Content-Type", "application/json; charset=utf-8"),
    ];
    let first = app.request("POST", "/api/v1/pair", &headers, &body);
    assert_eq!(first.status, 200);
    assert_eq!(first.json()["device"], "スマホ");
    let second = app.request("POST", "/api/v1/pair", &headers, &body);
    assert_eq!(second.status, 403);
    assert_eq!(second.json()["error"], "invalid or expired code");
}

#[test]
fn pairing_rejects_bad_requests() {
    let app = Fixture::new("bad-pair");
    let json = ("Content-Type", "application/json");
    let login = ("Tailscale-User-Login", OWNER);
    let cases = [
        ("GET", vec![login, json], "{}".to_string(), 405),
        ("POST", vec![json], r#"{"code":"x"}"#.to_string(), 401),
        ("POST", vec![login], r#"{"code":"x"}"#.to_string(), 415),
        ("POST", vec![login, json], "not json".to_string(), 400),
        ("POST", vec![login, json], "{}".to_string(), 400),
        (
            "POST",
            vec![login, json],
            format!(r#"{{"code":"{}"}}"#, "A".repeat(20_000)),
            413,
        ),
    ];
    for (method, headers, body, status) in cases {
        let reply = app.request(method, "/api/v1/pair", &headers, &body);
        assert_eq!(reply.status, status, "{method} {headers:?} {}", reply.body);
    }
}

#[test]
fn too_many_wrong_codes_are_refused_for_a_while() {
    let app = Fixture::new("limit");
    let headers = [
        ("Tailscale-User-Login", OWNER),
        ("Content-Type", "application/json"),
    ];
    for _ in 0..20 {
        let reply = app.request(
            "POST",
            "/api/v1/pair",
            &headers,
            r#"{"code":"AAAA-AAAA-AAAA-AAAA"}"#,
        );
        assert_eq!(reply.status, 403);
    }
    let blocked = app.pair(OWNER);
    assert_eq!(blocked.status, 429);
    assert!(blocked.head.contains("retry-after: 60"));
}

#[test]
fn only_the_owner_account_is_allowed() {
    let app = Fixture::new("owner");
    let token = app.token();
    let other = app.pair("other@example.invalid");
    assert_eq!(other.status, 403);
    assert_eq!(other.json()["error"], "account not allowed");

    let auth = format!("Bearer {token}");
    let ping = app.request(
        "GET",
        "/api/v1/ping",
        &[
            ("Authorization", &auth),
            ("Tailscale-User-Login", "other@example.invalid"),
        ],
        "",
    );
    assert_eq!(ping.status, 403);

    // 持ち主が分からないあいだは、合言葉と登録時のアカウントだけで判断する
    *app.owner.lock().unwrap() = None;
    assert_eq!(app.pair("someone@example.invalid").status, 200);
}

#[test]
fn api_needs_a_token_bound_to_the_same_login() {
    let app = Fixture::new("auth");
    let token = app.token();
    let auth = format!("Bearer {token}");
    let cases: [&[(&str, &str)]; 4] = [
        &[("Tailscale-User-Login", OWNER)],
        &[("Authorization", &auth)],
        &[
            ("Authorization", "Bearer 0000000000000000"),
            ("Tailscale-User-Login", OWNER),
        ],
        &[("Authorization", &auth), ("Tailscale-User-Login", "")],
    ];
    for headers in cases {
        let reply = app.request("GET", "/api/v1/ping", headers, "");
        assert_eq!(reply.status, 401, "{headers:?}");
        assert!(reply.head.contains("www-authenticate: bearer"));
    }
}

#[test]
fn other_hosts_and_paths_are_refused() {
    let app = Fixture::new("host");
    let token = app.token();
    let auth = format!("Bearer {token}");
    let headers = [
        ("Host", "attacker.example.invalid"),
        ("Authorization", auth.as_str()),
        ("Tailscale-User-Login", OWNER),
    ];
    assert_eq!(app.request("GET", "/api/v1/ping", &headers, "").status, 421);
    let tailnet = [
        ("Host", "vrchat-room-monitor.tail0000.ts.net"),
        ("Authorization", auth.as_str()),
        ("Tailscale-User-Login", OWNER),
    ];
    assert_eq!(app.request("GET", "/api/v1/ping", &tailnet, "").status, 200);
    assert_eq!(app.get("/api/v1/unknown", &token).status, 404);
    assert_eq!(app.get("/", &token).status, 404);
    let wrong_method = app.request(
        "POST",
        "/api/v1/room",
        &[("Authorization", &auth), ("Tailscale-User-Login", OWNER)],
        "",
    );
    assert_eq!(wrong_method.status, 405);
    assert!(wrong_method.head.contains("allow: get"));
}

#[test]
fn room_is_returned_without_local_details() {
    let app = Fixture::new("room");
    let token = app.token();
    let reply = app.get("/api/v1/room", &token);
    assert_eq!(reply.status, 200);
    let json = reply.json();
    assert_eq!(json["revision"], 1);
    assert!(json["serverTime"].as_i64().unwrap() > 0);
    assert_eq!(json["room"]["worldName"], "World");
    assert!(json["room"].get("problem").is_none());
    assert_eq!(app.get("/api/v1/room?after=x", &token).status, 400);
}

#[test]
fn room_waits_for_a_change() {
    let app = Fixture::new("long-poll");
    let token = app.token();
    let room = app.room.clone();
    let publisher = std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(200));
        room.publish(&room_view("Next World"));
    });
    let started = Instant::now();
    let reply = app.get("/api/v1/room?after=1", &token);
    publisher.join().unwrap();
    assert_eq!(reply.status, 200);
    assert!(started.elapsed() >= Duration::from_millis(150));
    assert_eq!(reply.json()["revision"], 2);
    assert_eq!(reply.json()["room"]["worldName"], "Next World");

    // 変わらなければ待ち時間の後に本文なしで返る
    let unchanged = app.get("/api/v1/room?after=2", &token);
    assert_eq!(unchanged.status, 204);
    assert!(unchanged.body.is_empty());
    // 手元の版が違えば（PC のアプリを再起動した場合など）すぐに返る
    let started = Instant::now();
    assert_eq!(app.get("/api/v1/room?after=99", &token).status, 200);
    assert!(started.elapsed() < Duration::from_millis(400));
}

#[test]
fn unpair_revokes_the_token() {
    let app = Fixture::new("unpair");
    let token = app.token();
    let auth = format!("Bearer {token}");
    let headers = [
        ("Authorization", auth.as_str()),
        ("Tailscale-User-Login", OWNER),
    ];
    assert_eq!(
        app.request("GET", "/api/v1/unpair", &headers, "").status,
        405
    );
    assert_eq!(
        app.request("POST", "/api/v1/unpair", &headers, "").status,
        204
    );
    assert_eq!(app.changes.load(Ordering::SeqCst), 2);
    assert!(app.devices.lock().unwrap().list().is_empty());
    assert_eq!(app.get("/api/v1/ping", &token).status, 401);
}

#[test]
fn revoking_a_device_ends_its_waiting_request() {
    let app = Fixture::new("revoke-waiting");
    let revoked = app.token();
    let kept = app.token();
    let id = app.devices.lock().unwrap().list()[0].id.clone();
    std::thread::scope(|scope| {
        let started = Instant::now();
        let revoked_wait = scope.spawn(|| app.get("/api/v1/room?after=1", &revoked));
        let kept_wait = scope.spawn(|| app.get("/api/v1/room?after=1", &kept));
        std::thread::sleep(Duration::from_millis(100));
        // PC の設定画面から解除したときと同じ
        app.devices.lock().unwrap().revoke(&id).unwrap();
        let reply = revoked_wait.join().unwrap();
        assert_eq!(reply.status, 401);
        assert!(reply.head.contains("www-authenticate: bearer"));
        assert!(started.elapsed() < Duration::from_millis(400));
        // ほかの端末の解除では終わらず、待ち時間の後に 204 を返す
        assert_eq!(kept_wait.join().unwrap().status, 204);
        assert!(started.elapsed() >= Duration::from_millis(450));
    });
}

#[test]
fn stopping_ends_waiting_requests() {
    let app = Fixture::new("stop");
    let token = app.token();
    let port = app.port();
    let waiting = std::thread::spawn(move || {
        let mut stream = TcpStream::connect(("127.0.0.1", port)).unwrap();
        let request = format!(
            "GET /api/v1/room?after=1 HTTP/1.1\r\nHost: 127.0.0.1\r\nAuthorization: Bearer {token}\r\nTailscale-User-Login: {OWNER}\r\n\r\n"
        );
        stream.write_all(request.as_bytes()).unwrap();
        let mut response = String::new();
        let _ = stream.read_to_string(&mut response);
        response
    });
    std::thread::sleep(Duration::from_millis(100));
    let started = Instant::now();
    let mut app = app;
    drop(app.server.take());
    assert!(started.elapsed() < Duration::from_millis(400));
    // 接続は応答なしで閉じられる
    assert_eq!(waiting.join().unwrap(), "");
    assert!(TcpStream::connect(("127.0.0.1", port)).is_err());
}
