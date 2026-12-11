# 登録の解除

要求した端末の登録を解除する。以後その合言葉は使えない（スマホのアプリで PC を削除したときに呼ぶ）。
その端末が `GET /api/v1/room` で変化を待っている要求も、すぐに `401` で終わる。

## API Endpoint

- Method: `POST`
- Path: `/api/v1/unpair`

## Request Parameters

### ヘッダー

| パラメータ名 | 型 | 必須 | 説明 |
|---|---|---|---|
| `Authorization` | string | ○ | `Bearer <端末の合言葉>` |

本文は不要。

## Response

### 成功時

- Response Status: `204`（本文なし）

### エラー時

| Response Status | 条件 |
|---|---|
| `401` | 合言葉が無い・違う・解除済み |
| `403` | 許可されていないアカウント |

```json
{ "error": "unauthorized" }
```
