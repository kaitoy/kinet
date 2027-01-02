---
title: アーキテクチャ概要
description: kinet の全体システム構成、単一オリジン Nginx ルーティング、厳格なワークスペース分離の仕組み。
---

# アーキテクチャ概要

kinet は、IT オペレーター向けのローカルファースト **CQRS（コマンドクエリ責務分離）** 構成と、エンドユーザー向けの軽量な REST パスを単一の Web オリジン背後で統合しています。

![kinet システムアーキテクチャ図](/img/readme-architecture.svg#gh-light-mode-only)
![kinet システムアーキテクチャ図](/img/readme-architecture-dark.svg#gh-dark-mode-only)

## コアコンポーネント {#core-components}

| コンポーネント | 技術スタック | 責務 |
|---|---|---|
| **Web プロキシ & SPA (`kinet-web`)** | Nginx + React / TypeScript SPA (Tailwind CSS・shadcn/ui) | ルート単位のコード分割（`/ops/*` と `/portal/*`）で静的アセットを配信し、API および PowerSync 通信を単一オリジンでリバースプロキシ。 |
| **API サーバー (`kinet-api`)** | ステートレス Rust (Axum + SQLx) | 認証、JWKS 公開、楽観的同期アップロード、3-way 競合マージ、アーカイブ検索、ポータル REST API、AI エージェント向け MCP サーバー、管理機能、オプションの Decision API 提案、日次アーカイブスケジューラーを担当。 |
| **同期エンジン (`powersync`)** | PowerSync Service | PostgreSQL 17 論理レプリケーション WAL を購読し、分離ストレージ上にバケット状態を維持しつつ、JWKS で検証したオペレーターへアクティブ差分をストリーミング。 |
| **プライマリ DB (`postgres`)** | PostgreSQL 17 (`wal_level=logical`) | ユーザー、チケット、コメント、リンク、カスタム項目スキーマ、監査ログ、および全履歴 `pg_trgm` 検索の唯一の信頼できる情報源。 |
| **添付ファイルストレージ** | S3 互換オブジェクトストレージ（AWS S3、Cloudflare R2、MinIO。ローカル Compose では `adobe/s3mock`） | チケットとコメントの添付ファイルを保存。PostgreSQL に保存してブラウザへ同期するのはメタデータのみで、ファイル本体はリクエストごとの認可を経て `kinet-api` が中継します。 |
| **PowerSync バケットストレージ (`postgres-powersync-storage`)** | PostgreSQL 17 | PowerSync 内部の同期バケット状態を保存する専用 DB。同期メタデータと業務クエリの競合を防止。 |

## 単一オリジン Nginx ルーティング {#single-origin-nginx-routing}

すべてを単一オリジンから配信することで、Cookie 認証（`SameSite=Lax`）をシンプルに保ち、クロスオリジンのオーバーヘッドを避けています。

| パス | 転送先 | 備考 |
|---|---|---|
| `/assets/` | 静的ファイル | ハッシュ付き Vite バンドルを `max-age=31536000, immutable` でキャッシュ。 |
| `/healthz`, `/readyz` | `kinet-api:8080` | ライブネスおよび PostgreSQL レディネスプローブ。 |
| `/openapi.json`, `/api-doc`, `/api-doc/scalar.js` | `kinet-api:8080` | オペレーター・管理者限定の OpenAPI 仕様とセルフホスト Scalar API リファレンス。 |
| `/.well-known/` | `kinet-api:8080` | 公開 RFC 7517 JWKS エンドポイント（`/.well-known/jwks.json`）と、MCP クライアント向けの OAuth ディスカバリー。 |
| `/mcp`, `/oauth/token` | `kinet-api:8080` | AI エージェント向けの [MCP サーバー](../guides/ai-agents.md)（バッファリングなしのイベントストリームを含む）と、その OAuth フローの[トークンエンドポイント](./authentication.md#mcp-oauth)。 |
| `/api/` | `kinet-api:8080` | REST エンドポイント（認証、同期アップロード、アーカイブ検索、ポータル、管理、AI 提案、添付ファイル。リクエストボディは最大 `30m`）。 |
| `/powersync/` | `powersync:8080/` | バッファリング無効・タイムアウト `3600s` のストリーミング NDJSON / WebSocket プロキシ。 |
| `/` | 静的 SPA フォールバック | クライアントサイドルート（`/login`、`/ops/*`、`/portal/*`）向けに `/index.html` を配信。 |

## ゼロ WASM リクエスターポータル境界 {#zero-wasm-requester-portal-boundary}

ルート単位の遅延読み込みにより、`/portal/*` は Operator Workbench から完全に分離されています。

- `/ops/*` を開くオペレーターは PowerSync Web SDK と WA-SQLite WebAssembly モジュールを読み込み、ローカル OPFS キャッシュを維持します。
- `/portal/*` を開くリクエスターは `@powersync/web`、SQLite WASM、ワークベンチコードを一切ダウンロードせず、同期ストリームも開きません。この分離はビルドごとにバンドル分離テストで自動検証されます。
