//! テストで補助プログラム（sidecar/tsnet）の代わりに動かすプログラム（crates/remote/tests/sidecar.rs）。
//! 本物と同じ形で状態を報告する。`--hostname` の値で動きを変える。
//!
//! - `exit`: 1 行報告して、すぐに終了コード 3 で終わる
//! - `hang`: 入力が閉じても終わらない
//! - それ以外: 承認待ちを報告し、`login` の指示で接続済みを報告する（持ち主の欄に `--backend` の値を入れる）

use std::io::{BufRead, Write};
use std::time::Duration;

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let value = |name: &str| {
        args.iter()
            .position(|arg| arg == name)
            .and_then(|index| args.get(index + 1))
            .cloned()
            .unwrap_or_default()
    };
    let hostname = value("--hostname");
    let backend = value("--backend");
    let mut out = std::io::stdout().lock();
    let mut report = |line: String| {
        let _ = writeln!(out, "{line}").and_then(|()| out.flush());
    };
    report(
        r#"{"type":"status","state":"NeedsLogin","authURL":"https://login.tailscale.com/a/test"}"#
            .into(),
    );
    if hostname == "exit" {
        std::process::exit(3);
    }
    for line in std::io::stdin().lock().lines() {
        let Ok(line) = line else { break };
        if line.contains(r#""login""#) {
            report(format!(
                r#"{{"type":"status","state":"Running","dnsName":"{hostname}.example.ts.net","magicDNS":true,"https":true,"serving":true,"owner":"{backend}"}}"#
            ));
        }
    }
    if hostname == "hang" {
        std::thread::sleep(Duration::from_secs(60));
    }
}
