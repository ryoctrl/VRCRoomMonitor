//! スマホのアプリから PC の状況を見るためのリモート API（`spec/README.md`）。GUI には依存しない。
//!
//! - [`server`] は、127.0.0.1 だけで待ち受ける HTTP API
//! - [`sidecar`] は、API を利用者の tailnet に公開する補助プログラム（`sidecar/tsnet`）の起動と状態の受け取り
//! - [`devices`] と [`pairing`] は、登録済みの端末と、QR で渡す一度きりの登録コード
//! - [`room`] は、スマホに渡すルームの状況と、その版
//! - [`qr`] は、登録の QR を画面に描くための図形

pub mod devices;
pub mod pairing;
pub mod qr;
pub mod room;
pub mod server;
pub mod sidecar;

use sha2::{Digest, Sha256};
use std::sync::{Mutex, MutexGuard};
use std::time::{SystemTime, UNIX_EPOCH};

/// 現在の UNIX 時刻（ミリ秒）。
pub fn now_millis() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |elapsed| elapsed.as_millis() as i64)
}

/// OS の乱数で埋めたバイト列。乱数が得られないと合言葉を安全に作れないので、その場合は止める。
fn random_bytes<const N: usize>() -> [u8; N] {
    let mut bytes = [0; N];
    getrandom::fill(&mut bytes).expect("the OS random number generator is available");
    bytes
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

fn sha256_hex(text: &str) -> String {
    hex(&Sha256::digest(text.as_bytes()))
}

/// 他のスレッドが処理の途中で止まっても、保持している値はそのまま使い続ける。
fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hashes_as_lowercase_hex() {
        assert_eq!(
            sha256_hex("abc"),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
    }

    #[test]
    fn random_bytes_differ() {
        assert_ne!(random_bytes::<32>(), random_bytes::<32>());
    }
}
