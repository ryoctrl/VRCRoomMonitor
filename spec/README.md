# リモート API（スマホのアプリ向け）

PC の VRChat Room Monitor の状況を、iPhone のアプリから Tailscale 経由で見るための HTTP API。
読み取り専用で、PC の設定や SteamVR は操作できない。各エンドポイントの仕様は `spec/v1/` にある。

| Method | Path | 内容 |
|---|---|---|
| `POST` | `/api/v1/pair` | 端末の登録（[pair.md](v1/pair.md)） |
| `GET` | `/api/v1/ping` | 接続確認（[ping.md](v1/ping.md)） |
| `GET` | `/api/v1/room` | ルームの状況と入退室の記録（[room.md](v1/room.md)） |
| `POST` | `/api/v1/unpair` | 自分の登録の解除（[unpair.md](v1/unpair.md)） |

## 公開のしかた

```mermaid
flowchart LR
    A[iPhone のアプリ] -->|HTTPS（tailnet の中だけ）| B[補助プログラム<br>VRChatRoomMonitor-Tailscale.exe]
    B -->|HTTP| C[アプリ本体の API<br>127.0.0.1 の空きポート]
```

- 設定画面「スマホから見る」で有効にしたときだけ動く（既定はオフ。設定 `remoteAccess`）。
- アプリ本体は **127.0.0.1** の空いているポートだけで待ち受ける。外への公開は、同梱の補助プログラム
  `VRChatRoomMonitor-Tailscale.exe`（`sidecar/tsnet/`、Go、`tailscale.com/tsnet`）が行う。
  - 補助プログラムは利用者の tailnet に端末「vrchat-room-monitor」として参加し、tailnet からの HTTPS（443）だけを
    受けて本体の API へ中継する。インターネットには公開しない（Funnel は使わない）。PC に Tailscale を入れる必要はない。
  - 初回はブラウザでの承認が必要。補助プログラムが承認 URL を報告し、設定画面の「ブラウザで承認」で開く。
    端末の鍵はデータフォルダの `tailscale\` に保存され、次回からは承認なしで参加する。
  - tailnet で MagicDNS と HTTPS 証明書が有効でないと HTTPS を受けられない。その間は設定画面に案内を出す。
  - 証明書は待ち受けの開始直後に取得し、取れてから「接続中」を報告する（最初の接続が証明書の取得を待って失敗しないように）。
- スマホが使う URL は `https://<端末の MagicDNS 名>`（例: `https://vrchat-room-monitor.<tailnet 名>.ts.net`）。
- 補助プログラムと本体は標準入出力の JSON 行でやり取りする（状態の報告、`login` / `logout` の指示）。
  本体が終了して入力が閉じると、補助プログラムも終了する。

## 認証

| 対象 | 条件 |
|---|---|
| すべて | `Host` が `127.0.0.1` / `localhost` / `[::1]` / `*.ts.net` のどれか（それ以外は 421） |
| すべて | `Tailscale-User-Login` があり、アプリの Tailscale 端末を承認したアカウント（持ち主）と一致する（大文字小文字は区別しない）。違えば 403 `{"error": "account not allowed"}`。持ち主が分からないあいだ（端末が未接続で、要求はこの PC の中からしか来られない）は一致を求めない |
| `/api/v1/pair` 以外 | `Authorization: Bearer <端末の合言葉>` が登録済みの端末のもので、その端末を登録したときの `Tailscale-User-Login` と一致する |

- `Tailscale-User-Login` は補助プログラムが付ける。クライアントが送った `Tailscale-*` ヘッダーはすべて捨て、
  接続元を Tailscale に問い合わせた結果（WhoIs）のログイン名を入れる。タグ付きの端末（人ではないサーバー）は 401。
- 合言葉は PC にハッシュ（SHA-256）だけを保存する（データフォルダの `remote-devices.json`）。合言葉を必須にするのは、
  同じ PC 上の他のプログラムが 127.0.0.1 へ直接つないで `Tailscale-User-Login` を偽れるため。
- 端末の解除は、PC の設定画面か `POST /api/v1/unpair` で行う。解除した端末が変化を待っている要求（`GET /api/v1/room?after=`）は、
  待ち時間を待たずにすぐ `401` で終わる。

## 端末の登録（QR）

1. PC の設定画面で「スマホを登録」を押すと、一度だけ使える登録コード（16 文字、5 分有効、メモリにハッシュだけを保持）を作り、
   QR を表示する。QR の中身は `vrcroommonitor://pair?u=<PC の URL>&c=<登録コード>`（値は URL エンコード）。
2. iPhone のアプリ内のカメラ、または iPhone 標準のカメラ（アプリが `vrcroommonitor` を登録）で読み取る。
   読み取れないときは、アプリに PC の URL と登録コードを入力する。
3. アプリが `POST /api/v1/pair` に登録コードを送ると、PC は端末を作り、合言葉を返す。アプリはそれを保存して以後の要求に使う。

## 共通の応答

- 本文は JSON（UTF-8）。`Cache-Control: no-store`。
- 失敗時の本文は `{"error": "<理由>"}`。

| Status | 意味 |
|---|---|
| 400 | 本文や引数の形式が違う |
| 401 | 合言葉が無い・違う、`Tailscale-User-Login` が無い |
| 403 | 許可されていないアカウント、登録コードの誤り |
| 404 | 無いパス |
| 405 | Method が違う（`Allow` ヘッダーで正しいものを示す） |
| 413 | 本文が大きすぎる（上限 16 KiB） |
| 415 | `Content-Type` が `application/json` ではない |
| 421 | `Host` が許可されていない |
| 429 | 登録の失敗が多すぎる |
| 500 | 内部の失敗（詳細は返さない） |
