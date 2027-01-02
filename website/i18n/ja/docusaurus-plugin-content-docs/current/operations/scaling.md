---
title: 高可用性とスケーリング
description: ステートレスな kinet-api の水平スケール、PostgreSQL 17 HA フェイルオーバー、PowerSync ストレージ分離、リバースプロキシ設計。
---

# 高可用性とスケーリング

kinet は API ノード上のスティッキーセッションや共有ローカルディスクを必要とせず、各レイヤーを独立してスケールできるよう設計されています。

## `kinet-api` の水平スケーリング {#scaling-kinet-api-horizontally}

`kinet-api` は完全にステートレスです。

- **署名鍵の共有**: すべてのレプリカに同一の `JWT_PRIVATE_KEY_PEM`（ローテーション中は `JWT_SECONDARY_PUBLIC_KEY_PEM` も）を設定してください。
- **スティッキーセッション不要**: アクセストークンは RSA 公開鍵でローカル検証され、リフレッシュトークン検証および楽観ロック・3-way 競合マージは PostgreSQL トランザクション内で完結します。
- **アーカイブジョブの排他制御**: 各レプリカが 24 時間ごとのアーカイブタスクをスケジュールしますが、PostgreSQL トランザクションアドバイザリロック（`pg_try_advisory_xact_lock`）により 1 サイクルにつき 1 レプリカのみが実行されます。
- **自動化ルール**: どのレプリカも、[自動化ルール](../guides/automation.md)が未処理の変更を探しますが、トランザクションアドバイザリロックにより、同時に処理するのは 1 レプリカだけです。そのレプリカが停止すると別のレプリカが引き継ぎ、同じ変更が二重に処理されることはありません。
- **コネクションプール見積り**: 各 `kinet-api` レプリカは最大 20 本の PostgreSQL 接続を開きます。レプリカ数に応じて `max_connections` を調整するか、非レプリケーション通信の前段にトランザクションモードの PgBouncer を配置してください。
- **AI エージェント向けのイベント**: [イベントストリーム](../guides/ai-agents.md#events)はどのレプリカでも開け、別のレプリカで再開できます。レプリカは新しい通知を PostgreSQL の `LISTEN`/`NOTIFY` で伝え合い、そのために接続を 1 本ずつ使います。`LISTEN` はトランザクションモードの PgBouncer 経由では機能しません。その場合、イベントは最大 30 秒遅れますが、失われることはありません。

## `kinet-web` とリバースプロキシのスケーリング {#scaling-kinet-web-and-reverse-proxies}

`kinet-web` は不変の静的アセットを配信し、`/api/*`、`/mcp`、`/.well-known/*`、`/powersync/*` をプロキシします。

- `/healthz` と `/readyz` のヘルスチェックを設定したロードバランサー配下で複数の `kinet-web` レプリカを稼働できます。
- 前段のロードバランサーや Ingress コントローラーでは、`/powersync/*` 向けに長時間ストリーミング接続（アイドルタイムアウト 3600 秒以上、レスポンスバッファリング無効、HTTP/1.1 WebSocket アップグレードヘッダー維持）を許可してください。
- `/mcp` で開かれる AI エージェントのイベントストリームも、長時間の接続です。レスポンスバッファリングを無効にし、アイドルタイムアウトを 60 秒以上にしてください。kinet は少なくとも 30 秒ごとにデータを送ります。

## PostgreSQL 17 HA と論理レプリケーションのフェイルオーバー {#postgresql-17-ha-and-logical-replication-failover}

PostgreSQL 17 は **フェイルオーバー論理レプリケーションスロット**（`sync_replication_slots`）を標準サポートしており、プライマリからスタンバイへの切り替え後も WAL 位置を失わずに PowerSync がストリーミングを再開できます。

- プライマリ・スタンバイ双方で `wal_level=logical`、`max_replication_slots >= 10`、`max_wal_senders >= 10` を有効にしてください。
- `powersync_storage` は別データベースまたは専用 PostgreSQL インスタンスに分離し、バケット書き込みがプライマリのチケット応答性能へ影響しないようにします。
- PowerSync の長時間停止によるプライマリ DB の WAL ディスク肥大化を防ぐため、`pg_replication_slots` のレプリケーション遅延と WAL 保持量を監視してください。

## PowerSync のスケーリング {#scaling-powersync}

- Operator Workbench はアクティブチケットをローカル OPFS SQLite にキャッシュし、`ARCHIVE_AFTER_DAYS`（デフォルト 90 日）超過のクローズ済みチケットをアーカイブするため、定常時の同期トラフィックは総チケット数ではなく **アクティブな更新量** に比例します。
- 各オペレーターブラウザが同期する対象を適切に保つよう、`ARCHIVE_AFTER_DAYS` を運用ウィンドウに合わせて調整してください。
- 同時接続オペレーター数が多い環境では、十分な性能を持つ `powersync_storage` PostgreSQL インスタンスの背後にストリーミング対応ロードバランサー経由で PowerSync を配置します。
