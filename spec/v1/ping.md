# 接続確認

合言葉が有効で、PC のアプリにつながることを確かめる。

## API Endpoint

- Method: `GET`
- Path: `/api/v1/ping`

## Request Parameters

### ヘッダー

| パラメータ名 | 型 | 必須 | 説明 |
|---|---|---|---|
| `Authorization` | string | ○ | `Bearer <端末の合言葉>` |

## Response

### 成功時

- Response Status: `200`

```json
{ "app": "VRChat Room Monitor", "version": "0.3.0", "device": "iPhone" }
```

| 項目 | 型 | 説明 |
|---|---|---|
| `app` | string | 常に `VRChat Room Monitor` |
| `version` | string | PC のアプリの版 |
| `device` | string | 合言葉の端末名 |

### エラー時

| Response Status | 条件 |
|---|---|
| `401` | 合言葉が無い・違う・解除済み（`WWW-Authenticate: Bearer`） |
| `403` | 許可されていないアカウント |

```json
{ "error": "unauthorized" }
```
