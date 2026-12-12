# セキュリティ

## 対象のバージョン

修正は最新のバージョンにだけ入れます。

| アプリ | 対象 |
|---|---|
| Windows 版 | [Releases](https://github.com/ryoctrl/VRCRoomMonitor/releases/latest) の最新のバージョン |
| iPhone 版 | App Store の最新のバージョン |

## 脆弱性の報告

公開の Issue には書かず、GitHub の非公開の脆弱性報告で知らせてください。このリポジトリの「Security」タブの「Report a vulnerability」から送れます（[GitHub の説明](https://docs.github.com/ja/code-security/how-tos/report-and-fix-vulnerabilities/report-privately)）。

報告には、影響を受けるバージョン、再現の手順、起こりうる影響を書いてください。VRChat のログファイルを添えるときは、ほかの人の表示名などを伏せてください。

## 公表

修正したバージョンを公開したあとに、[GitHub Security Advisories](https://github.com/ryoctrl/VRCRoomMonitor/security/advisories) で内容を公表します。

## 対象の範囲

- Windows 版のアプリ（ログの読み取り、設定、更新の仕組み、配布ファイル）
- スマホ向けの API（[spec/](spec/README.md)）と端末の登録
- Tailscale の補助プログラム（`sidecar/tsnet`）
- iPhone 版のアプリ

VRChat、Tailscale、Apple のサービスそのものの脆弱性は、それぞれの運営元に報告してください。
