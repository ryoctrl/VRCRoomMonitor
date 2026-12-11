# ルームの状況と入退室の記録

PC の画面と同じ内容（現在のワールド、インスタンス、ルーム内の人、入退室の記録）を返す。
`after` を付けると、内容が変わるまで最大 25 秒待ってから返す（ロングポーリング）。アプリは前面にある間、
返ってきた `revision` を `after` に入れて呼び続ければ、変化をすぐに受け取れる。

## API Endpoint

- Method: `GET`
- Path: `/api/v1/room`

## Request Parameters

### ヘッダー

| パラメータ名 | 型 | 必須 | 説明 |
|---|---|---|---|
| `Authorization` | string | ○ | `Bearer <端末の合言葉>` |

### クエリ

| パラメータ名 | 型 | 必須 | 説明 |
|---|---|---|---|
| `after` | integer | - | 手元にある `revision`。現在の `revision` と同じなら、変わるまで最大 25 秒待つ。待っている間にこの端末の登録が解除されると（PC の設定画面からの解除を含む）、すぐに `401` を返す。違う値（PC のアプリを再起動した場合など）や省略時は、すぐに返す |

## Response

### 成功時

- Response Status: `200`（内容を返す）/ `204`（`after` を付けて 25 秒待っても変わらなかった。本文なし）

```json
{
  "revision": 42,
  "serverTime": 1765459200000,
  "room": {
    "status": "inRoom",
    "worldName": "Example World",
    "location": {
      "worldId": "wrld_00000000-0000-0000-0000-000000000000",
      "instanceName": "12345",
      "access": "Friends+",
      "region": "JP"
    },
    "enteredAt": 1765458000000,
    "players": [
      { "key": "usr_00000000-0000-0000-0000-000000000002", "name": "Bob", "joinedAt": 1765459100000, "initial": false, "isLocal": false },
      { "key": "usr_00000000-0000-0000-0000-000000000001", "name": "Me", "joinedAt": 1765458010000, "initial": true, "isLocal": true }
    ],
    "feed": [
      { "time": 1765459100000, "kind": "join", "text": "Bob が入室" },
      { "time": 1765458010000, "kind": "info", "text": "入室完了（先客 0 人）" },
      { "time": 1765458000000, "kind": "room", "text": "Example World" }
    ]
  }
}
```

時刻はすべて UNIX 時刻（ミリ秒）。

| 項目 | 型 | 説明 |
|---|---|---|
| `revision` | integer | 内容の版。内容が変わるたびに増える。PC のアプリを起動するたびに小さい値からやり直す |
| `serverTime` | integer | 応答した時点の PC の時刻。経過時間を表示するときに、スマホとの時計のずれを補正するのに使う |
| `room.status` | string | 下表のどれか |
| `room.worldName` | string \| null | 現在のワールド名。ルーム外では `null` |
| `room.location` | object \| null | インスタンスの情報。ルーム外や不明なときは `null` |
| `room.location.worldId` | string | ワールドの ID |
| `room.location.instanceName` | string | インスタンス番号 |
| `room.location.access` | string | `Public` / `Friends+` / `Friends` / `Invite+` / `Invite` / `Group Public` / `Group+` / `Group` |
| `room.location.region` | string | リージョン（`JP`、`US` など大文字） |
| `room.enteredAt` | integer \| null | 現在のワールドに入った時刻 |
| `room.players` | array | ルーム内の人。後から来た人が上、自分が一番下 |
| `room.players[].key` | string | ユーザー ID（ログに無いときは表示名） |
| `room.players[].name` | string | 表示名 |
| `room.players[].joinedAt` | integer | 入室した時刻 |
| `room.players[].initial` | boolean | 自分が入室した時点で既にいた（先客） |
| `room.players[].isLocal` | boolean | 自分 |
| `room.feed` | array | 入退室などの記録。新しいものが先頭で、最大 500 件 |
| `room.feed[].time` | integer | 記録の時刻 |
| `room.feed[].kind` | string | `join`（入室）/ `leave`（退室）/ `room`（ワールドへの移動。`text` はワールド名）/ `notice`（招待やグループ通知）/ `info`（その他） |
| `room.feed[].text` | string | PC の画面と同じ日本語の文 |

| `room.status` | 意味 |
|---|---|
| `loading` | 起動直後で、過去のログを読み込み中 |
| `noLog` | VRChat のログが見つからない |
| `error` | ログの読み込みに失敗している |
| `offline` | VRChat が起動していない |
| `inRoom` | ルーム内 |
| `moving` | ワールドの移動中 |

PC の画面に出すエラーの詳細（PC 上のフォルダのパスを含む）は返さない。

### エラー時

| Response Status | 条件 |
|---|---|
| `400` | `after` が整数ではない |
| `401` | 合言葉が無い・違う・解除済み（待っている間に解除された場合を含む） |
| `403` | 許可されていないアカウント |

```json
{ "error": "invalid after" }
```
