---
title: データベースとレプリケーション
description: PostgreSQL 17 論理レプリケーション要件、分離された PowerSync ストレージ、トライグラム検索インデックス、日次アーカイブスケジューラー。
---

# データベースとレプリケーション

kinet は、権威あるアプリケーションデータベースおよび PowerSync の分離バケットストレージの双方に **PostgreSQL 17** を使用します。

## 分離された2つのデータベース {#two-isolated-databases}

| データベース | 用途 | バックアップ優先度 |
|---|---|---|
| **プライマリ (`kinet`)** | 権威データ: ユーザー、外部 ID、リフレッシュトークン、接続中の AI アプリ、確認待ちのサインアップ、チケット、コメント、リンク、監査ログ、カスタム項目定義・選択肢。 | **最重要** — 継続的なバックアップが必須。 |
| **PowerSync ストレージ (`powersync_storage`)** | PowerSync Service が維持する派生的な同期バケット状態。 | **再構築可能** — 喪失してもプライマリ DB から再同期可能。 |

`powersync_storage` を別データベース（本番では専用の PostgreSQL インスタンス推奨）に分離することで、PowerSync のバケットコンパクションやチェックポイント書き込みが業務チケットトランザクションの I/O やロックと競合するのを防ぎます。

## 論理レプリケーション要件 {#logical-replication-requirements}

プライマリの PostgreSQL 17 インスタンスでは論理レプリケーションを有効にする必要があります。

| 設定項目 | 最小値 | 用途 |
|---|---|---|
| `wal_level` | `logical` | PowerSync 向けの行レベル変更レコードを出力。 |
| `max_replication_slots` | `10` 以上 | PowerSync が使用するレプリケーションスロット（フェイルオーバー・保守用の余裕を含む）。 |
| `max_wal_senders` | `10` 以上 | PowerSync およびリードレプリカ向けの WAL 送信接続を処理。 |

初期化時に `pg_trgm` 拡張および `powersync` パブリケーションが必要です。`kinet-api` 起動時に自動マイグレーションが実行され、アクティブ対象テーブル（`users`、`tickets`、`ticket_comments`、`ticket_links`、`ticket_watchers`、`ticket_attachments`、`user_groups`、`user_group_members`、`ticket_queues`、`ticket_field_definitions`、`ticket_field_options`）が `powersync` パブリケーションへ登録されます。

## 全履歴検索インデックス {#full-history-search-indexing}

アクティブキューはローカル SQLite 上で動作しますが、**Archive Search**（`GET /api/v1/tickets/search`）は 10 万件超のチケットを保持する PostgreSQL へ直接問い合わせます。PostgreSQL のトライグラム（`pg_trgm`）GIN インデックスがチケットキー・タイトル・説明の部分一致検索を高速化し、種別・ステータス・優先度・担当者・アーカイブ状態のインデックスと組み合わせて応答します。

## 日次アーカイブスケジューラー {#daily-archive-scheduler}

`kinet-api` は **24 時間ごと** に内部バックグラウンドスケジューラーを実行します。

1. 非ブロッキングの PostgreSQL トランザクションアドバイザリロック（`pg_try_advisory_xact_lock`）を取得し、複数レプリカ稼働時でも 1 サイクルにつき 1 レプリカのみがアーカイブ処理を実行します。
2. `closed_at < NOW() - ARCHIVE_AFTER_DAYS`（デフォルト 90 日）のチケットに `is_archived = TRUE` を設定します。
3. 新たにアーカイブされたチケットに属するコメント、ウォッチャー、承認、添付ファイルへ `is_archived = TRUE` を設定します（添付ファイル本体はオブジェクトストレージに残り、Archive Search から引き続きダウンロードできます）。
4. **両端** のチケットがアーカイブ済みとなったリンクに `is_archived = TRUE` を設定します（アクティブチケットとアーカイブチケットを結ぶリンクは可視状態を維持）。
5. PostgreSQL での `is_archived` 更新がコミットされると、論理レプリケーション経由で PowerSync が各オペレーターのローカルキャッシュから該当行を自動削除します。
