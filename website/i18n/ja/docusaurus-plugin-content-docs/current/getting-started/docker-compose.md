---
title: Docker Compose
description: docker-compose.yml に含まれるサービス構成、ホストポート、ボリューム、ローカル開発用オーバーライド。
---

# Docker Compose

リポジトリルートの `docker-compose.yml` は、ローカルでの評価・検証・開発向けに完結した 6 サービス構成を起動します。

## サービス構成 {#services}

| サービス | イメージ / ビルド元 | デフォルトホストポート（`127.0.0.1`） | 役割 |
|---|---|---|---|
| `postgres` | `postgres:17` | `127.0.0.1:5432` | `wal_level=logical`、`max_replication_slots=10`、`max_wal_senders=10` で構成されたプライマリアプリケーションデータベース。 |
| `postgres-powersync-storage` | `postgres:17` | *(内部通信のみ)* | PowerSync の同期バケット状態を保持する専用 PostgreSQL データベース（プライマリ DB から分離）。 |
| `kinet-api` | `crates/kinet-api` からビルド | `127.0.0.1:8080` | 認証、JWKS、同期アップロード、アーカイブ検索、ポータル REST API、日次アーカイブスケジューラーを担う Rust API サーバー。 |
| `object-storage` | `adobe/s3mock:latest` | *(内部のみ)* | チケットの添付ファイルを `kinet-attachments` バケットに保存するローカル S3 互換ストレージ。開発専用です。本番環境では AWS S3、Cloudflare R2、MinIO を使用してください（[設定リファレンス](../operations/configuration.md#attachment-storage-optional)を参照）。 |
| `powersync` | `journeyapps/powersync-service:latest` | `127.0.0.1:8081` | `postgres` の論理レプリケーションからアクティブな行を接続中の Operator Workbench ブラウザへ配信。 |
| `kinet-web` | `web/`（Nginx）からビルド | `127.0.0.1:3000` | SPA を配信し、`/api/*`、`/.well-known/*`、`/powersync/*` をプロキシする単一オリジン Nginx リバースプロキシ。 |

すべての公開ポートは `127.0.0.1` に限定してバインドされるため、デフォルト構成でローカルスタックが外部ネットワークインターフェースへ公開されることはありません。また、各コンテナのログは自動的にローテーションされます（`max-size: 10m`、`max-file: 3`）。

## ホストポートとデータベースパスワードの変更 {#overriding-host-ports-and-database-passwords}

デフォルトのホストポートがローカルの別サービスと競合する場合や、ローカルの PostgreSQL パスワードを変更したい場合は、環境変数で上書きして起動できます。

```bash
KINET_WEB_PORT=3100 \
KINET_API_PORT=8090 \
POWERSYNC_PORT=8091 \
POSTGRES_PORT=5433 \
POSTGRES_PASSWORD=local-strong-pw \
POWERSYNC_STORAGE_PASSWORD=local-storage-pw \
docker compose up -d
```

`POSTGRES_PASSWORD` と `POWERSYNC_STORAGE_PASSWORD` は `postgres`、`postgres-powersync-storage`、`kinet-api`、`powersync` の各サービスへ自動的に反映されます（PostgreSQL は新規データボリューム初期化時のみ `POSTGRES_PASSWORD` を適用するため、既存ボリュームのパスワードを変更する場合は事前に `docker compose down -v` を実行してください）。

`KINET_WEB_PORT` を変更した上で別ポートからクロスオリジンで API にアクセスする場合は、`CORS_ALLOWED_ORIGINS` もあわせて更新してください。通常のブラウザアクセスは `kinet-web` 経由の同一オリジン通信です。

## 永続ボリューム {#persistent-volumes}

Compose はデータベース状態を Docker ボリュームに保存するため、コンテナを再起動してもチケットやユーザーは維持されます。

- データを保持したままサービスを停止する:

```bash
docker compose down
```

- サービスを停止し、ローカルデータベース、添付ファイル、PowerSync バケット状態をすべて初期化してやり直す:

```bash
docker compose down -v
```

:::caution
デフォルトの Compose 設定では `JWT_PRIVATE_KEY_PEM` が未設定のため、`kinet-api` を再起動すると一時署名鍵が新しく生成され、アクティブなブラウザセッションはリフレッシュまたは再サインインが必要になります。再起動をまたいで鍵を維持するには、[設定リファレンス](../operations/configuration.md) を参考に `JWT_PRIVATE_KEY_PEM` を設定してください。
:::

## サービスヘルスの確認 {#checking-service-health}

すべてのサービスにヘルスチェックが設定されており、依存コンテナは前提サービスの準備完了を待機します。

- `kinet-api` は `postgres` の接続受付を待機します。
- `powersync` は `postgres`、`postgres-powersync-storage`、`kinet-api`（`/healthz` および `/.well-known/jwks.json`）を待機します。
- `kinet-web` は `kinet-api` と `powersync` を待機します。

個別サービスのログは次のコマンドで確認できます。

```bash
docker compose logs -f kinet-api
docker compose logs -f powersync
```
