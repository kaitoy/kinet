---
title: CQRS と PowerSync 同期フロー
description: Operator Workbench における読み書き経路の分離、PowerSync 同期ルールによるアクティブデータ制御、オフライン変更の整合。
---

# CQRS と PowerSync 同期フロー

Operator Workbench では読み取り経路と書き込み経路を分離（CQRS）することで、PostgreSQL を権威ある情報源として維持しつつ、日常トリアージのネットワーク待ちをゼロにしています。

## 読み取り経路（0ms ローカル SQLite） {#read-path-0ms-local-sqlite}

1. PostgreSQL 17 が `powersync` 論理レプリケーションパブリケーションを通じて対象テーブルのコミット済み変更を公開します。
2. PowerSync Service が WAL ストリームを読み取り、同期ルールを評価して `postgres-powersync-storage` のバケットスナップショットを更新します。
3. 管理者またはオペレーターが `/ops` にサインインすると、ブラウザは短命の RS256 アクセストークンを提示して `/powersync/` ストリームへ接続します。
4. PowerSync は `kinet-api` の JWKS エンドポイントでトークンを検証し、増分デルタをブラウザの OPFS SQLite データベースへストリーミングします。
5. キュー件数、チケット一覧、ローカル検索、フィルタ、詳細表示はすべてローカル SQLite から直接読み取られます。

## 書き込み経路（楽観的アップロードと検証） {#write-path-optimistic-upload--validation}

1. オペレーターがチケットの編集、リンク追加、ウォッチ、コメント投稿を行うと、ローカル SQLite に楽観適用され、PowerSync のクライアントアップロードキューに入ります。
2. ワークベンチのコネクタがキュー内の操作を `POST /api/v1/sync/upload` へ送信します。
3. `kinet-api` は JWT 認証、ロール権限、動的項目スキーマ、楽観ロックバージョンを検証し、別項目の同時編集があれば 3-way マージを行ったうえで PostgreSQL へ書き込み、`ticket_audit_logs` に追記します。
4. コミットされた PostgreSQL トランザクションは論理レプリケーションと PowerSync 経由で返送され、送信元クライアントの整合と他の接続中オペレーターへの配信が完了します。
5. 同一項目の衝突時は `kinet-api` が項目別の詳細付きで `409 Conflict` を返し、クライアントはサーバー値へロールバックして **Sync Conflict (409)** トーストを表示します。

```mermaid
flowchart LR
  UI["Operator Workbench\n(ブラウザ OPFS SQLite)"] -->|"1. 楽観的書き込み\nPOST /api/v1/sync/upload"| API["kinet-api"]
  API -->|"2. 検証 + 3-way マージ\n+ 監査ログ"| PG["PostgreSQL 17\n(プライマリ)"]
  PG -->|"3. 論理レプリケーション\n(publication: powersync)"| PS["PowerSync Service"]
  PS <-->|"バケット状態"| Storage["PostgreSQL 17\n(powersync_storage)"]
  PS -->|"4. ライブ差分ストリーム\n(/powersync/)"| UI
```

## 同期ルールとアクティブバケットの範囲 {#sync-rules-and-active-bucket-scope}

PowerSync は JWT の `kinet_role` クレーム（`operator` または `admin`）で保護されたオペレーターバケット（`operator_active`）を定義します。リクエスターが直接接続を試みても同期境界で拒否されます。全員向けでないカスタムキューは別の 2 つのバケットで同期します。`operator_group_queues` には所属グループごとのキューが入り、`admin_queues` は管理者にすべてのキューを渡します。どのバケットも JWT の `kinet_tenant` クレームのテナントに限定されるため、ブラウザが受け取るのは自分のテナントの行だけです。

| テーブル | オペレーター OPFS への同期 | フィルタ・備考 |
|---|---|---|
| `tickets` | アクティブ行のみ | `is_archived = false` |
| `ticket_comments` | アクティブ行のみ | `is_archived = false` |
| `ticket_links` | アクティブ行のみ | `is_archived = false` |
| `ticket_watchers` | アクティブ行のみ | `is_archived = false`。ウォッチャー（オペレーターと管理者）と参加者（チケットを共有されたメールアドレス）です。ウォッチャーを外すと行を削除し、チケットをアーカイブすると行もアーカイブします。 |
| `ticket_approvals`、`ticket_approval_decisions` | アクティブ行のみ | `is_archived = false`。Workbench では読み取り専用です。判定などの変更は REST で送るため、サーバーが受け付けた承認だけが表示されます。 |
| `ticket_external_refs` | アクティブ行のみ | `is_archived = false`。Incident を開いた監視アラートです。Workbench では読み取り専用です。 |
| `automation_rules`、`automation_executions` | 同期しない | 管理者が REST で管理します。ルールは `kinet-api` が適用し、チケットの変更は通常どおり同期されます。 |
| `approval_policies` | 同期しない | 管理者が REST で管理し、`kinet-api` が適用します。 |
| `ticket_attachments` | アクティブ行のメタデータのみ | `is_archived = false`。ファイル本体はオブジェクトストレージに残り、必要なときに `kinet-api` 経由でダウンロードします。 |
| `users` | ディレクトリ項目のみ | 非機密カラム（`id`、`display_name`、`email`、`role`、`is_active`、`updated_at`）のみ。パスワードハッシュは同期されません。 |
| `ticket_field_definitions` | 全行 | 実行時カスタム項目スキーマをオフラインでも利用可能にします。 |
| `ticket_field_options` | 全行 | ステータス・優先度・選択肢をオフラインでも利用可能にします。 |
| `user_groups` | 全行 | 無効化したグループも含めるため、既存の割り当て先の名前を表示できます。 |
| `user_group_members` | 全行 | オペレーターと管理者のグループ所属です。 |
| `ticket_queues` | グループ指定のないキュー | グループ指定のあるキューは、そのグループのメンバー（`operator_group_queues`）と管理者（`admin_queues`）にだけ同期します。無効なキューは Workbench 側で非表示にします。 |
| `ticket_audit_logs` | 同期しない | **Audit History** タブ表示時に REST でオンデマンド取得します。 |

## オンデマンド REST 経路 {#on-demand-rest-paths}

履歴データや管理状態を扱う操作はローカル SQLite を介さず、`kinet-api` へ直接問い合わせます。

- **アーカイブ検索**（`GET /api/v1/tickets/search`）および **再オープン**（`POST /api/v1/tickets/{id}/reopen`）
- **監査履歴**（`GET /api/v1/tickets/{id}/audit-logs`）
- **AI トリアージ提案**（`POST /api/v1/tickets/{id}/suggestions`）
- **ユーザー管理**（`/api/v1/users/*`）および **チケット項目管理**（`/api/v1/admin/ticket-fields/*`）
- **Requester Portal**（`/api/v1/portal/*`）
