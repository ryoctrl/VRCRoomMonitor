//! 補助プログラムの起動、状態の受け取り、指示、再起動、停止を、代わりのプログラム
//! （src/bin/fake-tailscale-sidecar.rs）で確かめる。

use remote::sidecar::{Sidecar, SidecarConfig, TailscaleStatus};
use std::sync::mpsc;
use std::time::{Duration, Instant};

const FAKE: &str = env!("CARGO_BIN_EXE_fake-tailscale-sidecar");
const QUICK_RESTART: &[Duration] = &[Duration::from_millis(100)];

fn config(program: &str, hostname: &str) -> SidecarConfig {
    SidecarConfig {
        program: program.into(),
        state_dir: std::env::temp_dir(),
        hostname: hostname.into(),
        backend_port: 4321,
        restart_delays: QUICK_RESTART,
    }
}

fn start(program: &str, hostname: &str) -> (Sidecar, mpsc::Receiver<TailscaleStatus>) {
    let (sender, receiver) = mpsc::channel();
    let sidecar = Sidecar::start(config(program, hostname), move |status| {
        let _ = sender.send(status);
    });
    (sidecar, receiver)
}

fn next(receiver: &mpsc::Receiver<TailscaleStatus>) -> TailscaleStatus {
    receiver
        .recv_timeout(Duration::from_secs(10))
        .expect("the sidecar reports a status")
}

fn stop_quickly(sidecar: Sidecar, limit: Duration) {
    let started = Instant::now();
    drop(sidecar);
    assert!(
        started.elapsed() < limit,
        "stopping took {:?}",
        started.elapsed()
    );
}

#[test]
fn reports_status_and_forwards_login() {
    let (sidecar, receiver) = start(FAKE, "vrchat-room-monitor");
    assert_eq!(
        next(&receiver),
        TailscaleStatus::NeedsLogin {
            auth_url: Some("https://login.tailscale.com/a/test".into())
        }
    );
    sidecar.login();
    let running = next(&receiver);
    assert_eq!(
        running.url().as_deref(),
        Some("https://vrchat-room-monitor.example.ts.net")
    );
    // 中継先のポートを引数で渡している
    assert_eq!(running.owner(), Some("127.0.0.1:4321"));
    stop_quickly(sidecar, Duration::from_secs(2));
}

#[test]
fn restarts_after_the_program_exits() {
    let (sidecar, receiver) = start(FAKE, "exit");
    assert!(matches!(
        next(&receiver),
        TailscaleStatus::NeedsLogin { .. }
    ));
    match next(&receiver) {
        TailscaleStatus::Error { message } => assert!(message.contains('3'), "{message}"),
        other => panic!("unexpected {other:?}"),
    }
    assert!(matches!(
        next(&receiver),
        TailscaleStatus::NeedsLogin { .. }
    ));
    stop_quickly(sidecar, Duration::from_secs(2));
}

#[test]
fn missing_program_is_reported_and_stops_while_waiting() {
    let (sidecar, receiver) = start("does-not-exist-vrchat-room-monitor.exe", "x");
    match next(&receiver) {
        TailscaleStatus::Error { message } => {
            assert!(message.contains("起動できません"), "{message}")
        }
        other => panic!("unexpected {other:?}"),
    }
    stop_quickly(sidecar, Duration::from_secs(1));
}

#[test]
fn program_that_ignores_stop_is_killed() {
    let (sidecar, receiver) = start(FAKE, "hang");
    assert!(matches!(
        next(&receiver),
        TailscaleStatus::NeedsLogin { .. }
    ));
    stop_quickly(sidecar, Duration::from_secs(6));
    // 止めた後は状態を知らせない
    assert!(receiver.recv_timeout(Duration::from_millis(300)).is_err());
}
