//! アプリ全体の状態と、画面への反映。

use crate::remote::{Remote, RemoteView};
use crate::updates::UpdateStatus;
use crate::window;
use monitor_core::monitor::{Monitor, RoomView};
use monitor_core::settings::Settings;
use monitor_core::watcher::WatcherHandle;
use serde::Serialize;
use std::path::PathBuf;
use std::sync::{Mutex, MutexGuard, OnceLock};
use tauri::{AppHandle, Emitter, Manager};
use tauri_plugin_updater::Update;

pub const SNAPSHOT_EVENT: &str = "snapshot";

pub struct AppState {
    pub inner: Mutex<Inner>,
    pub settings_path: PathBuf,
    /// 確認で見つかった更新。利用者が更新を選ぶまで保持する
    pub pending_update: Mutex<Option<Update>>,
    pub steamvr: OnceLock<steamvr::Handle>,
    /// 保持している間だけログの監視が続く
    pub watcher: OnceLock<WatcherHandle>,
    /// スマホから見る機能
    pub remote: Remote,
}

pub struct Inner {
    pub monitor: Monitor,
    pub settings: Settings,
    pub steamvr: steamvr::Status,
    pub update: UpdateStatus,
    pub app_version: String,
}

/// 画面に渡す現在の状態。
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Snapshot {
    #[serde(flatten)]
    room: RoomView,
    settings: Settings,
    steamvr: steamvr::Status,
    update: UpdateStatus,
    app_version: String,
    remote: RemoteView,
}

impl Inner {
    /// トレイの説明。今のルームの状況を含む。
    pub fn room_title(&self) -> String {
        match self.monitor.summary() {
            Some(summary) => format!("{summary} - {}", window::APP_NAME),
            None => window::APP_NAME.to_string(),
        }
    }

    /// ウィンドウの題名。固定する設定なら、ウィンドウキャプチャで一致させられるようアプリ名だけにする。
    pub fn window_title(&self) -> String {
        if self.settings.fixed_title {
            window::APP_NAME.to_string()
        } else {
            self.room_title()
        }
    }
}

impl AppState {
    pub fn lock(&self) -> MutexGuard<'_, Inner> {
        self.inner.lock().expect("state lock is never poisoned")
    }

    pub fn snapshot(&self) -> Snapshot {
        let inner = self.lock();
        Snapshot {
            room: inner.monitor.view(),
            settings: inner.settings.clone(),
            steamvr: inner.steamvr.clone(),
            update: inner.update.clone(),
            app_version: inner.app_version.clone(),
            remote: self.remote.view(inner.settings.remote_access),
        }
    }

    /// 設定を変更して保存する。保存に失敗しても、動作中の設定は変更したまま続ける。
    pub fn update_settings(&self, change: impl FnOnce(&mut Settings)) {
        let mut inner = self.lock();
        change(&mut inner.settings);
        let _ = inner.settings.save(&self.settings_path);
    }
}

/// 現在の状態を画面、ウィンドウの題名、トレイの説明、スマホに反映する。
pub fn publish(app: &AppHandle) {
    let state = app.state::<AppState>();
    let snapshot = state.snapshot();
    let (window_title, room_title) = {
        let inner = state.lock();
        (inner.window_title(), inner.room_title())
    };
    state.remote.publish_room(&snapshot.room);
    let _ = app.emit(SNAPSHOT_EVENT, &snapshot);
    if let Some(main) = app.get_webview_window(window::MAIN) {
        let _ = main.set_title(&window_title);
    }
    if let Some(tray) = app.tray_by_id(window::TRAY) {
        let _ = tray.set_tooltip(Some(&room_title));
    }
}
