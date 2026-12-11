# 端末の登録

PC の設定画面に表示した QR の登録コードを、この端末の合言葉と交換する。合言葉が不要な唯一の API。
認証と QR の中身は [README](../README.md) を参照。

## API Endpoint

- Method: `POST`
- Path: `/api/v1/pair`
- Content-Type: `application/json`（本文は最大 16 KiB）

## Request Parameters

### ヘッダー

| パラメータ名 | 型 | 必須 | 説明 |
|---|---|---|---|
| `Tailscale-User-Login` | string | ○ | 補助プログラムが付ける。アプリが送る必要はない |

### 本文

| パラメータ名 | 型 | 必須 | 説明 |
|---|---|---|---|
| `code` | string | ○ | QR の登録コード（64 文字以内）。`-` や空白、大文字小文字の違いは無視する |
| `name` | string | - | PC の設定画面に表示する端末名（前後の空白を除いて最大 60 文字）。省略時は `スマホ` |

```json
{ "code": "ABCD-EFGH-JKLM-NPQR", "name": "iPhone" }
```

## Response

### 成功時

- Response Status: `200`

```json
{ "token": "<この端末の合言葉>", "device": "iPhone" }
```

| 項目 | 型 | 説明 |
|---|---|---|
| `token` | string | この端末の合言葉（英小文字と数字の 64 文字）。以後の要求の `Authorization: Bearer` に使う |
| `device` | string | 登録した端末名 |

登録コードは一度使うと無効になる。

### エラー時

| Response Status | 条件 |
|---|---|
| `400` | 本文が JSON ではない、`code` が無い |
| `401` | `Tailscale-User-Login` が無い |
| `403` | 登録コードが違う・使用済み・期限切れ、または許可されていないアカウント |
| `413` / `415` | 本文が大きすぎる / `Content-Type` が違う |
| `429` | 登録の失敗が 1 分間に 20 回を超えた（`Retry-After: 60`） |

```json
{ "error": "invalid or expired code" }
```
