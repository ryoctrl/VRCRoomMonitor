//! 登録済みの端末。端末ごとに合言葉を作ってスマホに渡し、PC にはそのハッシュ（SHA-256）だけを保存する。
//!
//! 合言葉は、登録したときの Tailscale のアカウント（`Tailscale-User-Login`）と組みで使えるようにする。
//! 同じ PC 上の他のプログラムは 127.0.0.1 へ直接つないでアカウントのヘッダーを偽れるので、ヘッダーだけには頼らない。

use crate::{hex, random_bytes, sha256_hex};
use serde::{Deserialize, Serialize};
use std::io;
use std::path::{Path, PathBuf};
use subtle::ConstantTimeEq;
use tokio::sync::watch;

/// スマホが端末名を送らなかったときの名前
pub const DEFAULT_NAME: &str = "スマホ";
const MAX_NAME_CHARS: usize = 60;
/// 最終利用の時刻を保存し直す間隔（要求のたびには書かない）
const LAST_USED_WRITE_MILLIS: i64 = 60_000;

/// 設定画面に出す端末の情報（合言葉は含まない）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DeviceInfo {
    pub id: String,
    pub name: String,
    /// 登録したときの Tailscale のアカウント
    pub login: String,
    pub created_at: i64,
    pub last_used_at: Option<i64>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct StoredDevice {
    id: String,
    name: String,
    login: String,
    created_at: i64,
    #[serde(default)]
    last_used_at: Option<i64>,
    token_hash: String,
}

impl StoredDevice {
    fn info(&self) -> DeviceInfo {
        DeviceInfo {
            id: self.id.clone(),
            name: self.name.clone(),
            login: self.login.clone(),
            created_at: self.created_at,
            last_used_at: self.last_used_at,
        }
    }

    fn is_valid(&self) -> bool {
        !self.id.is_empty()
            && !self.login.is_empty()
            && self.token_hash.len() == 64
            && self
                .token_hash
                .bytes()
                .all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
    }
}

#[derive(Default, Serialize, Deserialize)]
struct StoredFile {
    #[serde(default)]
    devices: Vec<StoredDevice>,
}

#[derive(Debug)]
pub struct DeviceStore {
    path: PathBuf,
    devices: Vec<StoredDevice>,
    /// 登録を解除するたびに進める。変化を待っている要求は、これを見て自分の登録を確かめ直す
    revoked: watch::Sender<u64>,
}

impl DeviceStore {
    /// 保存した一覧を読み込む。ファイルが無い、または壊れている場合は空から始める。
    pub fn load(path: &Path) -> Self {
        let devices = std::fs::read_to_string(path)
            .ok()
            .and_then(|text| serde_json::from_str::<StoredFile>(&text).ok())
            .unwrap_or_default()
            .devices
            .into_iter()
            .filter(StoredDevice::is_valid)
            .collect();
        Self {
            path: path.to_path_buf(),
            devices,
            revoked: watch::channel(0).0,
        }
    }

    pub fn list(&self) -> Vec<DeviceInfo> {
        self.devices.iter().map(StoredDevice::info).collect()
    }

    /// 端末を登録し、その合言葉を返す。合言葉はこの戻り値にしか残らない。
    pub fn create(
        &mut self,
        name: &str,
        login: &str,
        now: i64,
    ) -> io::Result<(DeviceInfo, String)> {
        let token = hex(&random_bytes::<32>());
        let device = StoredDevice {
            id: hex(&random_bytes::<16>()),
            name: clean_name(name),
            login: login.to_string(),
            created_at: now,
            last_used_at: None,
            token_hash: sha256_hex(&token),
        };
        let info = device.info();
        self.devices.push(device);
        if let Err(error) = self.save() {
            self.devices.pop();
            return Err(error);
        }
        Ok((info, token))
    }

    /// 登録を解除する。あった場合は true。
    pub fn revoke(&mut self, id: &str) -> io::Result<bool> {
        let before = self.devices.len();
        self.devices.retain(|device| device.id != id);
        if self.devices.len() == before {
            return Ok(false);
        }
        // 保存に失敗しても、この時点で合言葉は使えないので知らせる
        let saved = self.save();
        self.revoked.send_modify(|count| *count += 1);
        saved?;
        Ok(true)
    }

    /// その端末が登録されていれば true。
    pub fn contains(&self, id: &str) -> bool {
        self.devices.iter().any(|device| device.id == id)
    }

    /// 登録の解除を待つための受け口。どの端末の解除でも知らせるので、受け取ったら [`Self::contains`] で確かめる。
    pub fn revocations(&self) -> watch::Receiver<u64> {
        self.revoked.subscribe()
    }

    /// 合言葉とアカウントの組が登録済みの端末のものなら、その端末を返す。
    pub fn authenticate(&mut self, token: &str, login: &str, now: i64) -> Option<DeviceInfo> {
        let presented = sha256_hex(token);
        // どの端末と一致したかで処理時間が変わらないよう、すべてと比べる
        let mut found = None;
        for (index, device) in self.devices.iter().enumerate() {
            if bool::from(device.token_hash.as_bytes().ct_eq(presented.as_bytes())) {
                found = Some(index);
            }
        }
        let device = &mut self.devices[found?];
        if !device.login.eq_ignore_ascii_case(login) {
            return None;
        }
        let stale = device
            .last_used_at
            .is_none_or(|last| now - last >= LAST_USED_WRITE_MILLIS);
        if stale {
            device.last_used_at = Some(now);
        }
        let info = device.info();
        if stale {
            // 最終利用の時刻は表示用なので、保存に失敗しても要求は通す
            let _ = self.save();
        }
        Some(info)
    }

    fn save(&self) -> io::Result<()> {
        if let Some(parent) = self.path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let file = StoredFile {
            devices: self.devices.clone(),
        };
        std::fs::write(&self.path, serde_json::to_string_pretty(&file)?)
    }
}

/// 前後の空白と制御文字を除き、長すぎる名前は切り詰める。
fn clean_name(name: &str) -> String {
    let cleaned: String = name
        .trim()
        .chars()
        .filter(|c| !c.is_control())
        .take(MAX_NAME_CHARS)
        .collect();
    let cleaned = cleaned.trim();
    if cleaned.is_empty() {
        DEFAULT_NAME.to_string()
    } else {
        cleaned.to_string()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const LOGIN: &str = "owner@example.invalid";

    fn temp_path(test: &str) -> PathBuf {
        std::env::temp_dir()
            .join(format!("remote-devices-{test}-{}", std::process::id()))
            .join("remote-devices.json")
    }

    fn cleanup(path: &Path) {
        let _ = std::fs::remove_dir_all(path.parent().unwrap());
    }

    #[test]
    fn created_device_authenticates_with_its_token_and_login() {
        let path = temp_path("auth");
        let mut store = DeviceStore::load(&path);
        let (device, token) = store.create(" iPhone ", LOGIN, 1_000).unwrap();
        assert_eq!(device.name, "iPhone");
        assert_eq!(token.len(), 64);

        let found = store.authenticate(&token, "Owner@Example.invalid", 2_000);
        assert_eq!(found.map(|d| d.id), Some(device.id.clone()));
        assert!(
            store
                .authenticate(&token, "other@example.invalid", 2_000)
                .is_none()
        );
        assert!(store.authenticate("wrong", LOGIN, 2_000).is_none());
        cleanup(&path);
    }

    #[test]
    fn only_the_hash_is_saved_and_reloaded() {
        let path = temp_path("persist");
        let mut store = DeviceStore::load(&path);
        let (device, token) = store.create("iPhone", LOGIN, 1_000).unwrap();
        let saved = std::fs::read_to_string(&path).unwrap();
        assert!(!saved.contains(&token));
        assert!(saved.contains(&sha256_hex(&token)));

        let mut reloaded = DeviceStore::load(&path);
        assert_eq!(reloaded.list(), vec![device]);
        assert!(reloaded.authenticate(&token, LOGIN, 2_000).is_some());
        cleanup(&path);
    }

    #[test]
    fn revoked_device_no_longer_authenticates() {
        let path = temp_path("revoke");
        let mut store = DeviceStore::load(&path);
        let (device, token) = store.create("iPhone", LOGIN, 1_000).unwrap();
        assert!(store.revoke(&device.id).unwrap());
        assert!(!store.revoke(&device.id).unwrap());
        assert!(store.authenticate(&token, LOGIN, 2_000).is_none());
        assert!(DeviceStore::load(&path).list().is_empty());
        cleanup(&path);
    }

    #[test]
    fn revoking_notifies_those_waiting() {
        let path = temp_path("notify");
        let mut store = DeviceStore::load(&path);
        let (device, _) = store.create("iPhone", LOGIN, 1_000).unwrap();
        assert!(store.contains(&device.id));
        let mut revocations = store.revocations();
        assert!(!store.revoke("unknown").unwrap());
        assert!(!revocations.has_changed().unwrap());
        assert!(store.revoke(&device.id).unwrap());
        assert!(revocations.has_changed().unwrap());
        revocations.mark_unchanged();
        assert!(!store.contains(&device.id));
        cleanup(&path);
    }

    #[test]
    fn last_use_is_recorded_at_most_once_a_minute() {
        let path = temp_path("last-used");
        let mut store = DeviceStore::load(&path);
        let (_, token) = store.create("iPhone", LOGIN, 0).unwrap();
        store.authenticate(&token, LOGIN, 1_000).unwrap();
        store.authenticate(&token, LOGIN, 30_000).unwrap();
        assert_eq!(DeviceStore::load(&path).list()[0].last_used_at, Some(1_000));
        store.authenticate(&token, LOGIN, 61_000).unwrap();
        assert_eq!(
            DeviceStore::load(&path).list()[0].last_used_at,
            Some(61_000)
        );
        cleanup(&path);
    }

    #[test]
    fn broken_file_and_invalid_entries_are_ignored() {
        let path = temp_path("broken");
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, "{ not json").unwrap();
        assert!(DeviceStore::load(&path).list().is_empty());
        std::fs::write(
            &path,
            r#"{"devices": [{"id": "a", "name": "x", "login": "l", "createdAt": 0, "tokenHash": "short"}]}"#,
        )
        .unwrap();
        assert!(DeviceStore::load(&path).list().is_empty());
        cleanup(&path);
    }

    #[test]
    fn names_are_cleaned() {
        assert_eq!(clean_name("  "), DEFAULT_NAME);
        assert_eq!(clean_name("a\u{0}b\nc"), "abc");
        assert_eq!(
            clean_name(&"あ".repeat(100)).chars().count(),
            MAX_NAME_CHARS
        );
    }
}
