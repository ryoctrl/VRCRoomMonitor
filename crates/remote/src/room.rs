//! スマホに渡すルームの状況。内容が変わるたびに版（revision）を進め、変化を待っている要求に知らせる。

use monitor_core::location::Location;
use monitor_core::monitor::{FeedView, PlayerView, RoomView, Status};
use serde::Serialize;
use std::sync::Arc;
use tokio::sync::watch;

/// 公開中の内容。`json` は `spec/v1/room.md` の `room` の部分。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Published {
    pub revision: u64,
    pub json: Arc<str>,
}

/// PC の画面に出すエラーの詳細（PC 上のフォルダのパスを含む）は渡さない。
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct RemoteRoom<'a> {
    status: Status,
    world_name: &'a Option<String>,
    location: &'a Option<Location>,
    entered_at: Option<i64>,
    players: &'a [PlayerView],
    feed: &'a [FeedView],
}

#[derive(Debug, Clone)]
pub struct RoomFeed {
    sender: Arc<watch::Sender<Published>>,
}

impl Default for RoomFeed {
    fn default() -> Self {
        let (sender, _) = watch::channel(Published {
            revision: 0,
            json: Arc::from("null"),
        });
        Self {
            sender: Arc::new(sender),
        }
    }
}

impl RoomFeed {
    /// 状況を反映する。内容が変わった場合だけ版を進めて true を返す。
    pub fn publish(&self, room: &RoomView) -> bool {
        let remote = RemoteRoom {
            status: room.status,
            world_name: &room.world_name,
            location: &room.location,
            entered_at: room.entered_at,
            players: &room.players,
            feed: &room.feed,
        };
        let Ok(json) = serde_json::to_string(&remote) else {
            return false;
        };
        self.sender.send_if_modified(|current| {
            if *current.json == *json {
                return false;
            }
            current.revision += 1;
            current.json = Arc::from(json);
            true
        })
    }

    pub fn current(&self) -> Published {
        self.sender.borrow().clone()
    }

    pub fn subscribe(&self) -> watch::Receiver<Published> {
        self.sender.subscribe()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn room(world: &str) -> RoomView {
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
    fn revision_advances_only_on_change() {
        let feed = RoomFeed::default();
        assert_eq!(feed.current().revision, 0);
        assert!(feed.publish(&room("A")));
        assert!(!feed.publish(&room("A")));
        assert!(feed.publish(&room("B")));
        assert_eq!(feed.current().revision, 2);
    }

    #[test]
    fn local_details_are_not_published() {
        let feed = RoomFeed::default();
        feed.publish(&room("A"));
        let json: serde_json::Value = serde_json::from_str(&feed.current().json).unwrap();
        assert_eq!(json["status"], "inRoom");
        assert_eq!(json["worldName"], "A");
        assert!(json.get("problem").is_none());
    }
}
