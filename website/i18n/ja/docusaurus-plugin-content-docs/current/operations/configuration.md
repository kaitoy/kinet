---
title: 設定リファレンス
description: kinet-api、オプションの Decision API 提案、Docker Compose、PowerSync の全環境変数と設定項目リファレンス。
---

# 設定リファレンス

このページでは、kinet 全体の環境変数と設定ファイル項目を網羅的にまとめています。

## `kinet-api` コア環境変数 {#kinet-api-core-environment-variables}

| 変数名 | デフォルト | 有効値・制約 | 説明 |
|---|---|---|---|
| `DATABASE_URL` | *(必須)* | 空でない PostgreSQL URI | プライマリ PostgreSQL 17 接続 URL（コネクションプール上限: 20）。 |
| `HOST` | `0.0.0.0` | IP アドレスまたはホスト名 | HTTP バインドアドレス。 |
| `PORT` | `8080` | `0`–`65535` | HTTP リッスンポート。 |
| `JWT_ISSUER` | `kinet-api` | 空でない文字列 | RS256 アクセストークンに付与する `iss` クレーム。 |
| `JWT_ACCESS_TTL_SECS` | `900` | `1`–`900` | アクセストークンの有効期間（秒、最大 15 分）。 |
| `REFRESH_TTL_DAYS` | `30` | `>= 1` | リフレッシュトークンおよび `kinet_refresh` Cookie の有効期間（日）。 |
| `ARCHIVE_AFTER_DAYS` | `90` | `>= 1` | クローズ日時（`closed_at`）から日次ジョブでアーカイブ対象となるまでの日数。 |
| `COOKIE_SECURE` | `false` | `true` または `false` | `kinet_refresh` Cookie に `Secure` 属性を付与。HTTPS 環境では `true` を指定。 |
| `CORS_ALLOWED_ORIGINS` | *(空 — 無効)* | カンマ区切りのオリジン（ワイルドカード `*` 不可） | 認証付き CORS で許可するオリジン。Compose では `http://localhost:3000,http://localhost:5173` を設定。 |
| `JWT_PRIVATE_KEY_PEM` | *(未設定 — 一時 2048 bit RSA 鍵ペア)* | RSA 2048 bit 以上の PKCS#8 または PKCS#1 PEM（`\n` エスケープ対応） | アクティブな RS256 署名秘密鍵。本番および複数レプリカ構成では必須。 |
| `JWT_PUBLIC_KEY_PEM` | *(未設定 — 秘密鍵から導出)* | SPKI または PKCS#1 PEM | 起動時に `JWT_PRIVATE_KEY_PEM` との整合を検証する任意の公開鍵。 |
| `JWT_SECONDARY_PUBLIC_KEY_PEM` | *(未設定)* | SPKI または PKCS#1 PEM | 無停止鍵ローテーション時に `/.well-known/jwks.json` へ併記する旧公開鍵。 |
| `RUST_LOG` | `kinet_api=info,tower_http=info` | Tracing フィルタ構文 | 構造化ログの出力レベルを制御。 |

## Decision API（任意） {#decision-api-optional}

AI トリアージ提案（Priority、単一選択詳細項目、Suggested Links）は、`DECISION_API_PROVIDER` と `DECISION_API_BASE_URL` の両方が未設定または空の場合、**デフォルトで無効** です。

| 変数名 | デフォルト | 有効値・制約 | 説明 |
|---|---|---|---|
| `DECISION_API_PROVIDER` | URL/モデルから推測（既定 `jev`） | `jev`, `microsoft`, `gemini`（大文字小文字不問） | 既定 URL・パス・モデル・認証ヘッダー・コンテキスト項目名のプリセットを選択。 |
| `DECISION_API_BASE_URL` | `jev`: `https://api.typesafe.ai`、`gemini`: `https://generativelanguage.googleapis.com`、`microsoft`: **必須** | `http://` または `https://` URL | ベース URL または完全なエンドポイント URL。 |
| `DECISION_API_PATH` | `jev`: `/v1/systemone`、`microsoft`: `/providers/microsoft/v1/systemone`、`gemini`: `/v1beta/decisions` | URL パス | ベース URL に結合するエンドポイントパスを上書き。 |
| `DECISION_API_KEY` | *(未設定)* | シークレット文字列 | `DECISION_API_AUTH_HEADER` で送信する API キーまたはトークン（ログでは秘匿）。 |
| `DECISION_API_MODEL` | `jev`: `jev-latest`、`microsoft`: `Decision-1.1`、`gemini`: `gemini-decision-1` | モデル識別子 | 提案リクエストで指定するモデル名。 |
| `DECISION_API_TIMEOUT_MS` | `5000` | `100`–`60000` | 上流 HTTP タイムアウト（ミリ秒）。 |
| `DECISION_API_AUTH_HEADER` | `jev`: `Authorization`、`microsoft`: `api-key`、`gemini`: `x-goog-api-key` | HTTP ヘッダー名 | `DECISION_API_KEY` を送るヘッダー（`Authorization` で接頭辞がない場合は `Bearer ` を自動付与）。 |
| `DECISION_API_CONTEXT_FIELD` | `jev`/`microsoft`: `state`、`gemini`: `input` | `state` または `input` | 評価ペイロードを格納する JSON フィールド名。 |

## 添付ファイルストレージ（任意） {#attachment-storage-optional}

チケットとコメントの添付ファイルは S3 互換オブジェクトストレージ（AWS S3、Cloudflare R2、MinIO など）に保存されます。PostgreSQL に保存してオペレーターのブラウザへ同期するのはファイルのメタデータだけです。`STORAGE_BUCKET` が未設定または空の場合、添付ファイルは**無効**になり、両ワークスペースで添付操作が表示されなくなります。

ファイルのアップロードとダウンロードは常に `kinet-api` を経由します。そのため、バケットを公開したりブラウザから到達可能にしたりする必要はなく、CORS 設定も不要です。

| 変数名 | デフォルト | 有効な値 / 制約 | 説明 |
|---|---|---|---|
| `STORAGE_BUCKET` | *(未設定)* | バケット名 | 添付ファイルを有効にし、使用するバケットを指定します。バケットは事前に作成しておく必要があります。 |
| `STORAGE_ENDPOINT` | *(未設定: AWS S3)* | `http://` または `https://` の URL | S3 互換エンドポイント（例: `https://<account>.r2.cloudflarestorage.com`、`http://minio:9000`）。パススタイルのリクエストを使用します。 |
| `STORAGE_REGION` | `us-east-1` | リージョン名 | バケットのリージョン（Cloudflare R2 では `auto`）。 |
| `STORAGE_ACCESS_KEY_ID` | *(未設定)* | アクセスキー ID | バケットの認証情報。未設定の場合は標準の `AWS_*` 環境変数またはインスタンスロールを使用します。 |
| `STORAGE_SECRET_ACCESS_KEY` | *(未設定)* | シークレット文字列 | `STORAGE_ACCESS_KEY_ID` のシークレット（ログではマスクされます）。 |
| `ATTACHMENT_MAX_BYTES` | `1073741824`（1 GiB） | `1`–`52428800000`（最大 10,000 × 5 MiB パート） | 受け付けるファイルの最大サイズ（バイト）。5 MiB を超えるファイルは 5 MiB チャンクに分割してアップロードされるため、Nginx の `client_max_body_size` を小さく保てます（同梱の `kinet-web` では通常アップロードが `10m`、パートアップロードはリクエストバッファリング無効の `6m`）。 |
| `ATTACHMENT_UPLOAD_CONCURRENCY` | `4` | 整数 `1`–`32` | 同時にメモリ上に保持して処理するアップロードパート数の上限。 |

認証情報には、対象バケットに対する `s3:PutObject`、`s3:GetObject`、`s3:DeleteObject`、`s3:AbortMultipartUpload` の権限が必要です。HTML、SVG、JavaScript、実行ファイルは常に拒否されます。ダウンロード時には `Content-Disposition`、`X-Content-Type-Options: nosniff`、およびサンドボックス化する `Content-Security-Policy` ヘッダーが付与されます。

:::tip
放棄されたアップロードパートを確実に削除するための多層防御として、バケットに `AbortIncompleteMultipartUpload` ライフサイクルルール（例: 1 日後に未完了のマルチパートアップロードを破棄）を設定することを推奨します。
:::

ダウンロードアイコンをクリックすると、ブラウザは 60 秒間だけ有効なダウンロード用リンクを受け取り、ブラウザ標準のダウンロード機能で開きます。そのため、非常に大きなファイルでも進捗を表示しながらディスクへ直接保存されます。このリンクには `token` クエリパラメーターが含まれるため、リバースプロキシやロードバランサーが URL 全体をログに記録する場合、そのログには短命のダウンロードトークンが残ります。また、ダウンロードの応答には `X-Accel-Buffering: no` が付与され、Nginx は一時ファイルに溜めずにそのまま中継します。

## Docker Compose 環境変数 {#docker-compose-variables}

| 変数名 | デフォルト | 説明 |
|---|---|---|
| `KINET_WEB_PORT` | `3000` | `kinet-web`（Nginx）に割り当てるホストポート。 |
| `KINET_API_PORT` | `8080` | `kinet-api` に割り当てるホストポート。 |
| `POWERSYNC_PORT` | `8081` | `powersync` に割り当てるホストポート。 |
| `POSTGRES_PORT` | `5432` | プライマリ `postgres` に割り当てるホストポート。 |
| `KINET_DATABASE_URL` | `postgres://kinet:kinet@postgres:5432/kinet` | Compose 内で `kinet-api` に渡す `DATABASE_URL` を上書き。 |
| `STORAGE_*`、`ATTACHMENT_MAX_BYTES`、`ATTACHMENT_UPLOAD_CONCURRENCY` | 同梱の `object-storage` サービス | ローカル環境で別のバケットを使う場合に上書き。`STORAGE_BUCKET=`（空）で添付ファイルを無効化。 |

## PowerSync 設定 (`powersync.yaml`) {#powersync-configuration-powersyncyaml}

PowerSync は `POWERSYNC_CONFIG_PATH`（Compose では `/config/powersync.yaml`）から YAML 設定を読み込みます。

| キー | ローカル Compose 値 | 用途 |
|---|---|---|
| `replication.connections[0]` | `postgresql://kinet:kinet@postgres:5432/kinet` | プライマリ PostgreSQL 17 論理レプリケーション元。 |
| `storage` | `postgresql://powersync:powersync@postgres-powersync-storage:5432/powersync_storage` | PowerSync バケットストレージ用の専用 PostgreSQL DB。 |
| `port` | `8080` | 内部 HTTP / WebSocket リッスンポート。 |
| `sync_config.path` | `/config/sync-rules.yaml` | PowerSync 同期ルールファイルのパス。 |
| `client_auth.jwks_uri` | `http://kinet-api:8080/.well-known/jwks.json` | オペレーターの RS256 トークン検証用 JWKS URL。 |
| `client_auth.audience` | `["kinet-powersync"]` | 必須の JWT `aud` クレーム。 |
| `system.logging.level` | `info` | PowerSync のログレベル。 |
