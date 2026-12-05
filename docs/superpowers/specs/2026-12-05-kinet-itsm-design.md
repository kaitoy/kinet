# kinet — 高速 ITSM チケット管理アプリ 設計ドキュメント

- **作成日**: 2026-12-05
- **ステータス**: Approved（承認済み）
- **対象スコープ**: コア機能（Phase 1・新規データスタート）

---

## 1. 背景・目的（Intent & Why）

既存のエンタープライズ向け ITSM ツールは画面遷移・一覧表示・ステータス変更のたびにネットワーク往復や重い画面描画が発生し、日常的にチケットを捌く IT システム運用者にとって強いストレスになりやすい。

**kinet** は、**日常操作の体感速度（待ち時間ゼロ感）を極めること**を最優先に設計する Rust 製 ITSM チケット管理アプリである。IT システム運用者が 6 種別のチケット（Incident / Change Request / Inquiry / Problem / Release / Request）を気持ちよく並列に操作でき、かつ一般利用者からの問い合わせ・リクエストも安全かつ軽快に受け付けられるシステムを目指す。

### ユーザー構成と規模感（ユーザー確定要件）
- **IT システム運用者（ヘビーユーザー）**: 最大数十人。日常的に全 6 種別のチケットを閲覧・検索・更新・関連付けする。
- **一般利用者（低頻度ユーザー）**: 数百〜数千人。Inquiry / Request の起票と、自分が起票したチケットの確認・返信のみを低頻度で行う。
- **総チケット件数**: 数年運用で **約 10 万件** 規模（Phase 1 は空データからの新規スタート）。
- **可用性要件**: **HA（高可用性）前提**（アプリ・同期・DB の単一障害点を排除し、無停止デプロイおよびフェイルオーバーに耐えるアーキテクチャを採用）。

---

## 2. ゴール・ノンゴール・アンチゴール

### ゴール（Goals）
1. **運用者の日常操作を体感 0ms に近づける**: 一覧表示・フィルタ・並び替え・チケット切替・ステータス更新・担当者変更がネットワーク待ちなしで即座に反応する。
2. **複数人による並列操作のリアルタイム同期と整合性**: ある運用者の更新が他の運用者の画面に数十〜数百 ms で自動反映され、同時編集でも意図しない上書き（Lost Update）を防ぐ。
3. **6 種別の ITSM チケット管理（コア）**: 共通項目＋種別ごとのステータス遷移と最小限の固有項目、チケット間リンク、コメント（公開／内部メモ）、操作履歴（監査ログ）、10 万件全体の過去検索を提供する。
4. **明確な権限分離**: 一般利用者が他の利用者のチケットや運用者専用チケット（Incident / Problem / Change / Release）および内部メモにアクセスできない構造にする。
5. **HA 構成での安定したデータ永続化**: PostgreSQL を唯一の正本（Source of Truth）とし、障害・フェイルオーバー時にもデータ欠損や不整合を起こさない設計にする。
6. **将来の外部 IdP（Keycloak OIDC）統合への滑らかな拡張性**: Phase 1 は Rust アプリ自身のローカル認証＋JWT 発行でシンプルに立ち上げ、将来的に既存 Keycloak 等へ相乗りする際も PowerSync や業務認可に手を加えずに差し替えられる構造にする。

### ノンゴール（Phase 1 の対象外）
- Change Request / Request の多段階承認ワークフロー（ユーザー確定）
- SLA タイマー計測・エスカレーション・アラート通知（ユーザー確定）
- 添付ファイル管理（オブジェクトストレージ連携等）（ユーザー確定）
- 外部 IdP（Keycloak OIDC）との実連携実装（後続フェーズで対応。Phase 1 では差し替え可能な認証境界のみ設計）（ユーザー確定）
- 本番 HA 環境向け IaC（Kubernetes マニフェスト / Helm / Terraform / Patroni 構築等）（ユーザー確定：Phase 1 成果物はアプリ本体・コンテナ定義・ローカル `docker compose`・本番 HA 構築ガイドまで）
- 既存 ITSM ツールからの過去データ一括移行パイプライン（ユーザー確定：空スタート）
- メール／Slack 等との外部通知・自動起票連携（設計提案）
- 管理画面による種別マスタ（サービス一覧・カテゴリ等）の動的マスタ管理（設計提案：Phase 1 は固定 Enum＋フリーテキスト）
- ネイティブデスクトップアプリ・CLI / TUI クライアント、マルチテナント対応（設計提案）

### アンチゴール（技術的に動いても失敗とみなす状態）
- 操作のたびにローディングスピナーが出て「結局普通の遅いチケット管理ツール」になること。
- 一般利用者のブラウザに全チケットや内部メモが同期・漏洩すること。
- 10 万件の蓄積に伴って運用者の初回起動や一覧操作が徐々に重くなること。
- PostgreSQL フェイルオーバーのたびに PowerSync の全データ再構築（フル再同期）が走り長時間停止すること。

---

## 3. アーキテクチャ選定の経緯（Approaches Considered）

HA 前提のため単一ノード SQLite 構成は除外し、同時アクティブ数十人・10 万件規模に対して過剰なマイクロサービス／Kafka／Elasticsearch 多段構成も除外したうえで、以下の 3 案を比較した。

| 案 | 概要 | トレードオフ |
| :--- | :--- | :--- |
| **案 1: PostgreSQL + 自前軽量 Sync Engine** | Rust (Axum) + PG の 2 要素のみで `sync_events` + `PG NOTIFY` の差分同期を自作 | ⭕ HA 対象の可動部品が最小<br>🔺 差分同期・再接続・クライアント側永続化・リコンサイル層を自前実装・保守する必要がある |
| **案 2: PostgreSQL + 外部同期エンジン（PowerSync）+ Rust コマンド API** | 読み取り・ブラウザ同期を PowerSync に委譲し、Rust は認証・書き込み検証・過去検索に専念（CQRS） | ⭕ 差分同期・OPFS SQLite 永続化・オフラインキュー・再接続を実績ある仕組みに任せられる<br>🔺 PowerSync 自身の HA 運用と PG Logical Replication の管理が必要 |
| **案 3: Event Sourcing + 各 Rust ノードのインメモリ Read Model** | 全操作をイベント列として PG に保存し、各 Rust ノードが 10 万件の軽量インデックスを RAM 常駐 | ⭕ 10 万件横断集計や過去時点再現が超高速<br>🔺 イベントスキーマ進化・スナップショット・ノード間整合性復旧の実装負荷が最も高い |

### 採用した構成（ユーザー確定）
**案 2** を採用し、以下のスタックで構築する：
- **フロントエンド**: 軽量 TypeScript SPA（ローカル同期＋楽観的 UI）
- **同期エンジン**: **PowerSync**（Self-Hosted HA 対応構成）
- **バックエンド**: **Rust**（ローカル認証・JWT 発行・書き込みコマンド API・過去アーカイブ検索 API・一般利用者ポータル API）
- **DBMS**: **PostgreSQL**（HA 対応構成）
- **将来の外部認証**: **Keycloak** 等の既存外部 IdP（OIDC 連携で Rust のトークン発行層に接続する拡張構造）

---

## 4. システムアーキテクチャ

```text
   [kinet-web: 単一オリジン TS SPA（ロール別コード分割）]
      |                                            |
      | /ops/*（運用者向け）                        | /portal/*（一般利用者向け）
      | PowerSync Web SDK                          | 軽量 REST のみ
      | (SQLite WASM + OPFS)                       | (WASM ロードなし)
      |            ^                               |
      | 認証 /      | 差分同期 (Streaming)          | 認証 / 自分の
      | uploadData |                               | Inquiry・Request のみ
      v            |                               v
   [Rust API x N (Active/Active)] <--- JWKS --- [PowerSync API x N (Active/Active)]
   (Axum + SQLx / JWT Issuer)                         ^
      | 書込・検証・過去検索                            | Bucket 読取
      v                                    [PowerSync Sync x 2 (Active/Passive)]
   [PostgreSQL 17+ (HA)] ------ (Logical Replication / WAL) ------^
                                                      |
                                                      v
                                          [PowerSync Bucket Storage DB]
                                          (アプリ用 PG とは別インスタンス)

   ※ 将来拡張: [既存 Keycloak (外部 OIDC IdP)] ---> [Rust API OIDC 認証ルート]
               (OIDC 検証後に同一フォーマットの kinet JWT を発行)
```

### 4.1 読み取りパスと書き込みパスの分離（CQRS）
- **運用者の読み取り（0ms 体感）**:
  - ブラウザ内の **PowerSync Web SDK** が Web Worker 上で **SQLite (WASM) + OPFS（Origin Private File System）** を駆動する。
  - アクティブなチケット群（未完了＋クローズ後 90 日以内）を OPFS 上のローカル SQLite に同期保持し、一覧表示・フィルタ・並び替え・詳細表示・インクリメンタル検索をすべてローカル SQLite へのクエリで完結させる。
  - ブラウザ再起動・リロード時も OPFS 上の SQLite ファイルが残るため、差分同期のみで即座に起動する。
- **運用者の書き込み（楽観的 UI ＋ サーバー権威検証）**:
  1. 運用者がチケットを作成・更新すると、即座にローカル SQLite に書き込まれ UI が 0ms で更新される。
  2. PowerSync SDK が変更をアップロードキューに積み、`uploadData()` コールバック経由で **Rust Command API** へ順次送信する。
  3. Rust API が kinet JWT の検証・権限チェック・種別ごとの状態遷移検証・競合チェックを行い、PostgreSQL へ 1 トランザクションで書き込む（同時に監査ログを追記）。
  4. PostgreSQL の WAL が PowerSync Sync 経由で全運用者のブラウザへ数ミリ秒〜数百ミリ秒で配信され、全画面が正本状態に収束する。
- **過去アーカイブ検索（10 万件対応）**:
  - ローカル同期対象外（クローズ後 90 日超でアーカイブ済み）を含む 10 万件全体の検索・閲覧は、Rust API の検索エンドポイント経由で PostgreSQL を直接クエリする。
- **単一オリジン＋ロール別コード分割（設計提案）**:
  - 運用者 UI（`/ops/*`）と一般利用者ポータル（`/portal/*`）は単一の `kinet-web` コンテナ・同一オリジンから配信し、ルート／ロール単位の動的インポート（コード分割）により、一般利用者アクセス時には `@powersync/web` および SQLite WASM を一切ダウンロードさせない。
  - 一般利用者は軽量 REST API のみを使用するため、初回表示の軽さと運用者データとの物理的な同期境界の分離を両立する。

### 4.2 認証・認可アーキテクチャ（Phase 1 ローカル認証 → 将来 Keycloak OIDC 拡張）
- **Rust API による統一 JWT 発行（Broker パターン）**:
  - Rust API 自身が非対称鍵（**RS256**）で署名した短命アクセストークン（JWT、TTL 例：15 分）と、ローテーション付きリフレッシュトークン（HttpOnly / Secure / SameSite Cookie、DB にハッシュ保存）を発行する。
  - Rust API は公開鍵エンドポイント `GET /.well-known/jwks.json` を提供し、**PowerSync はこの JWKS を参照して kinet JWT を直接検証**する。
  - JWT クレーム仕様：
    - `sub`: `users.id`（UUID）
    - `iss`: kinet API 識別子
    - `aud`: `["kinet-api", "kinet-powersync"]`
    - `kinet_role`: `'operator'` または `'requester'`
    - `exp` / `iat` / `jti`
- **Phase 1（ローカル認証）**:
  - `users` テーブル（または分離した `user_credentials` テーブル）に **Argon2id** でハッシュ化したパスワードを保持し、`POST /api/v1/auth/login` で検証して kinet JWT + リフレッシュトークンを発行する。
  - 初期運用者アカウントは起動時シード／CLI コマンドで作成し、運用者によるローカルユーザー作成（またはセルフサインアップによる `requester` 登録）をサポートする。
- **将来フェーズ（既存 Keycloak 等の外部 OIDC IdP 統合）**:
  - 既存 Keycloak に相乗りする際は、Rust API に OIDC ログイン／コールバック（Authorization Code + PKCE）を追加し、Keycloak のトークン検証＋グループ／ロールから `kinet_role` へのマッピングを Rust 側で吸収したうえで、**Phase 1 と完全に同じフォーマットの kinet JWT を発行**する。
  - これにより、Keycloak 側のカスタムクレーム設定可否に左右されず、PowerSync Sync Rules や業務 API の認可コードを一切変更せずに外部 IdP へ移行できる。
- **ロールと権限定義**:
  - **`operator`（IT 運用者）**: 全 6 種別のチケットの閲覧・作成・更新・リンク操作、公開コメントおよび内部メモの閲覧・投稿、全 10 万件アーカイブ検索・監査ログ閲覧が可能。
  - **`requester`（一般利用者）**: `inquiry` および `request` の新規起票、自分が `requester_id` のチケットの閲覧、対象チケットへの公開コメント投稿、未着手（`new`）チケットのキャンセルのみ可能。他人のチケット・他 4 種別・内部メモは閲覧・操作不可。
- **未ログイン一般利用者の代理起票と自動紐付け（ユーザー確定：案 A）**:
  - 運用者が電話・メール等を受けて、kinet に未登録／未ログインの一般利用者の代わりに Inquiry / Request を起票する場合、`requester_id` は `NULL` のまま `requester_email`（小文字正規化）と `requester_name` を記録して即座に 0ms 起票できる。
  - 当該ユーザーが後からアカウント作成・初回ログイン（将来の OIDC 初回ログイン含む）したタイミングで、Rust API が同一トランザクション内で `WHERE requester_id IS NULL AND lower(requester_email) = lower($email)` の既存チケットに `requester_id` を自動紐付けする。

### 4.3 本番 HA（高可用性）構築ガイドライン（※Phase 1 成果物に IaC は含めず、設計指針として定義）
| コンポーネント | 推奨 HA 構成 | 重要な設計・運用ポイント |
| :--- | :--- | :--- |
| **PostgreSQL（正本 DB）** | **PostgreSQL 17+** Primary / Standby（Multi-AZ または Patroni 等） | Logical Replication Slot のフェイルオーバー同期（`failover = true`）を有効化。DB フェイルオーバー時にスロットが消失して PowerSync が全バケット再構築になる事故を防ぐ。 |
| **Rust API** | Stateless Active/Active × 2 台以上（LB 配下） | JWT 署名鍵（RS256 秘密鍵）はシークレットストア経由で全ノード共有し、鍵ローテーション時は新旧両方の公開鍵を `/.well-known/jwks.json` に併記する。定期アーカイブジョブは PG Advisory Lock で単一実行を保証。 |
| **PowerSync API** | Active/Active × 2 台以上（LB 配下） | `start -r api`。LB のレスポンスバッファリングを無効化してストリーミング接続を維持する。 |
| **PowerSync Sync** | Active/Passive × 2 台 | `start -r sync`。同時に 1 プロセスのみが WAL を消費し、障害時は待機系がロックを取得して自動引き継ぎ。 |
| **PowerSync Bucket Storage** | 専用 PostgreSQL インスタンス（HA） | アプリ正本 PostgreSQL とは必ずインスタンスを分離し、レプリケーションやコンパクション負荷が業務クエリを圧迫しないようにする。 |

---

## 5. 機能仕様（コア機能）

### 5.1 6 種別のチケットとワークフロー（設計提案）

全 6 種別で共通のライフサイクル構造（Open 系／Closed 系）を持ち、種別ごとに許可されるステータス値と `details` JSONB スキーマを Rust バックエンドのドメインモデルで厳密に検証する。

| 種別 (`ticket_type`) | 採番プレフィックス | 主な起票者 | Open ステータス | Closed ステータス | 種別固有フィールド（`details` JSONB：Phase 1 は固定 Enum ＋フリーテキスト） |
| :--- | :--- | :--- | :--- | :--- | :--- |
| **Incident** (`incident`) | `INC-` | Operator | `new`, `triaged`, `in_progress`, `mitigated`, `resolved` | `closed`, `cancelled` | `severity` (`sev1`–`sev4`), `impact` (text), `affected_service` (text), `detected_at`, `mitigated_at`, `resolved_at` |
| **Change Request** (`change_request`) | `CHG-` | Operator | `draft`, `submitted`, `scheduled`, `in_progress`, `completed` | `closed`, `rolled_back`, `cancelled` | `change_type` (`standard`/`normal`/`emergency`), `risk_level` (`low`/`medium`/`high`), `planned_start_at`, `planned_end_at`, `rollback_plan` (text) |
| **Inquiry** (`inquiry`) | `INQ-` | Requester / Operator | `new`, `in_progress`, `waiting_on_requester`, `answered` | `closed`, `cancelled` | `category` (text), `channel` (`portal`/`email`/`chat`/`phone`) |
| **Problem** (`problem`) | `PRB-` | Operator | `new`, `investigating`, `root_cause_identified`, `known_error`, `resolved` | `closed`, `cancelled` | `root_cause` (text), `workaround` (text), `affected_service` (text) |
| **Release** (`release`) | `REL-` | Operator | `planned`, `building`, `ready`, `deploying`, `deployed` | `closed`, `rolled_back`, `cancelled` | `version_tag` (text), `environment` (text), `planned_release_at`, `released_at`, `release_notes` (text) |
| **Request** (`request`) | `REQ-` | Requester / Operator | `new`, `triaged`, `in_progress`, `waiting_on_requester`, `fulfilled` | `closed`, `rejected`, `cancelled` | `request_category` (text), `target_system` (text), `requested_due_at` |

### 5.2 ステータス遷移・再オープン・不変性ルール（設計提案）
- **運用者のステータス遷移**:
  - 同一種別の Open ステータス間は、運用スピードを損なわないよう**柔軟に前後・スキップ遷移可能**とする（Rust 側で「その `ticket_type` に属する妥当なステータスか」を検証）。
  - Open → Closed 遷移時に `closed_at = NOW()` を記録する。
  - Closed → Open（再オープン）はどの Closed ステータスからでも運用者が実行可能とし、遷移先の既定 Open ステータス（Incident/Inquiry/Request は `in_progress`、Problem は `investigating`、Change Request は `draft`、Release は `planned`）へ戻し、`closed_at = NULL`・`is_archived = false` に更新して監査ログに `reopened` を記録する。
- **一般利用者（Requester）による状態変更**:
  - 自身の `inquiry` / `request` が `waiting_on_requester` の状態で公開コメントを投稿した場合、自動的に `in_progress` へ遷移する（運用者の作業キューに即座に復帰させる）。
  - 自身のチケットが `new`（未着手）の間のみ、`POST /api/v1/portal/tickets/{id}/cancel` で `cancelled` へキャンセル可能。それ以外のステータス変更は運用者のみ。
- **削除・編集・種別変更のルール**:
  - **`tickets` の物理削除は禁止**: 監査証跡と参照整合性を保つため `DELETE` は Rust API で拒否し、不要チケットは `cancelled` へ遷移させる。
  - **`ticket_type` は作成後不変**: `ticket_key`（`INQ-123` 等）の恒久性と `details` スキーマ・ポータル公開境界を守るため、種別のインプレース変更は行わない（例：Inquiry が実は Incident だった場合はリンク付きで Incident を新規作成する）。
  - **`ticket_links` は運用者による物理削除を許可**: 誤リンクの解除を想定し、追加・削除ともに `ticket_audit_logs` へ記録する。
  - **`ticket_comments` の編集と公開範囲**: 投稿者本人のみ本文の編集が可能（`updated_at` 更新＋監査ログ記録）。物理削除は禁止。また内部メモの誤公開事故を防ぐため、**`visibility`（`public` / `internal`）は投稿後不変**とする。

### 5.3 チケット間リンク（ITSM トレーサビリティ）
運用者は任意のチケット同士に以下のリンクを張れる：
- `caused_by`（例：Incident → Problem）
- `resolved_by`（例：Incident / Problem → Change Request）
- `included_in`（例：Change Request → Release）
- `duplicates`（重複チケット）
- `related_to`（一般関連）

### 5.4 コメント・操作履歴・検索 UX
- **コメント**: Markdown テキスト。`visibility`（`public` / `internal`）を厳密分離。
- **操作履歴（監査ログ）**: チケット作成・項目更新・ステータス変更・再オープン・コメント編集・リンク追加/削除を不変の `ticket_audit_logs` に記録し、チケット詳細画面の履歴タブからオンデマンド参照。
- **アクティブ一覧（0ms）**: ローカル SQLite 上の未完了＋直近 90 日分を対象に、種別・ステータス・担当者・優先度・キーワードによる即座のフィルタリングと仮想スクロール描画を行う。
- **アーカイブ検索（10 万件全体）**: 「アーカイブを含めて検索」トグルまたは専用検索画面から Rust API 経由で PostgreSQL 全文検索（`pg_trgm` / `PGroonga`）を実行。
- **キーボードファースト操作（設計提案）**: コマンドパレット（`Ctrl+K` / `Cmd+K`）、上下移動（`j`/`k`）、ステータス変更・担当者アサインのショートカットを備える。

---

## 6. データモデル・PowerSync 設計

### 6.1 PowerSync 制約を踏まえたスキーマ原則
1. **単一主キー `id UUID`**: 同期対象テーブルはすべて単一の `id`（UUID）主キーを持つ（複合主キーは使わない）。クライアント側で **UUIDv7** を生成し、楽観的新規作成時でも ID 衝突ゼロかつ B-Tree 局所性を保つ。
2. **人間可読キー `ticket_key` のサーバー採番**: `INC-1042` 等の連番キーは Rust API 永続化時に PostgreSQL の種別別シーケンスから確定採番し、PowerSync 経由でクライアントへ返す（同期完了までの数十 ms は UI 上で `INC-...` 等を表示）。
3. **JSONB の同期**: 種別固有項目 `details`（PostgreSQL `JSONB`）は SQLite に `TEXT`（JSON 文字列）として同期され、クライアント側でも `json_extract()` で参照可能。
4. **O(1) バケット設計と明示的アーカイブフラグ**: PowerSync Sync Rules では `NOW()` による動的期限切れ評価ができないため、**`is_archived BOOLEAN`** を明示的に持たせる。日次バックグラウンドジョブが「クローズ後 90 日経過」のチケットおよび紐づくコメント・リンクの `is_archived` を 1 トランザクションで `true` に更新すると、WAL 経由で全運用者のローカル SQLite から自動的に退避される。

### 6.2 PostgreSQL コアテーブル定義（論理設計）

#### `users`（同期対象：軽量ディレクトリ ※パスワードハッシュ等は別テーブルへ分離）
| カラム | 型 | 説明 |
| :--- | :--- | :--- |
| `id` | `UUID PRIMARY KEY` | ユーザー ID（UUIDv7） |
| `display_name` | `TEXT NOT NULL` | 表示名 |
| `email` | `TEXT UNIQUE NOT NULL` | メールアドレス（小文字正規化） |
| `role` | `TEXT NOT NULL` | `'operator'` / `'requester'` |
| `is_active` | `BOOLEAN NOT NULL DEFAULT TRUE` | 有効フラグ |
| `created_at` | `TIMESTAMPTZ NOT NULL` | 作成日時 |
| `updated_at` | `TIMESTAMPTZ NOT NULL` | 最終更新日時 |

#### `user_credentials` / `user_identities` / `refresh_tokens`（非同期：PostgreSQL のみ保持）
- `user_credentials (user_id PK FK, password_hash TEXT NOT NULL, updated_at)`: Phase 1 ローカル認証用の Argon2id ハッシュ（同期対象 `users` と物理分離し、ブラウザへ絶対流出させない）。
- `user_identities (id PK, user_id FK, provider TEXT, subject TEXT, UNIQUE(provider, subject))`: 将来の Keycloak OIDC 連携用の外部 ID マッピング受け皿。
- `refresh_tokens (id PK, user_id FK, token_hash TEXT UNIQUE, expires_at, revoked_at, created_at)`: リフレッシュトークン管理・強制失効用。

#### `tickets`（同期対象：`is_archived = false`）
| カラム | 型 | 説明 |
| :--- | :--- | :--- |
| `id` | `UUID PRIMARY KEY` | クライアント生成 UUIDv7 |
| `ticket_key` | `TEXT UNIQUE NOT NULL` | サーバー採番（例：`INC-1042`） |
| `ticket_type` | `TEXT NOT NULL` | `incident` / `change_request` / `inquiry` / `problem` / `release` / `request` |
| `title` | `TEXT NOT NULL` | タイトル |
| `description` | `TEXT NOT NULL DEFAULT ''` | 本文（Markdown） |
| `status` | `TEXT NOT NULL` | 種別ごとのステータス値 |
| `priority` | `TEXT NOT NULL DEFAULT 'medium'` | `urgent` / `high` / `medium` / `low` |
| `requester_id` | `UUID REFERENCES users(id)` | 起票者／依頼者（未ログイン代理起票時は `NULL` 可） |
| `requester_email` | `TEXT` | 代理起票時の外部メール（小文字正規化・初回ログイン時自動紐付けキー） |
| `requester_name` | `TEXT` | 代理起票時の依頼者氏名 |
| `assignee_id` | `UUID REFERENCES users(id)` | 担当運用者（未割当可） |
| `details` | `JSONB NOT NULL DEFAULT '{}'` | 種別固有フィールド（Rust 側で型検証） |
| `version` | `INTEGER NOT NULL DEFAULT 1` | 楽観ロック用バージョン（更新ごとに +1） |
| `is_archived` | `BOOLEAN NOT NULL DEFAULT FALSE` | PowerSync 同期制御フラグ |
| `created_at` | `TIMESTAMPTZ NOT NULL` | 作成日時 |
| `updated_at` | `TIMESTAMPTZ NOT NULL` | 更新日時 |
| `closed_at` | `TIMESTAMPTZ` | クローズ系ステータス遷移日時 |
| — | `CHECK (requester_id IS NOT NULL OR requester_email IS NOT NULL)` | 起票者情報の最低限保証 |

**主要インデックス（PostgreSQL）**:
- `(is_archived, updated_at DESC)` — アクティブ一覧・日次アーカイブジョブ用
- `(requester_id, ticket_type, created_at DESC)` — 一般利用者ポータル用
- `(lower(requester_email)) WHERE requester_id IS NULL` — 未ログイン代理起票チケットの初回ログイン時自動紐付け用
- `(ticket_type, status, priority)` — アーカイブ絞り込み用
- `GIN (title gin_trgm_ops, description gin_trgm_ops)`（または `PGroonga`）— 10 万件全文検索用

#### `ticket_comments`（同期対象：`is_archived = false`）
| カラム | 型 | 説明 |
| :--- | :--- | :--- |
| `id` | `UUID PRIMARY KEY` | クライアント生成 UUIDv7 |
| `ticket_id` | `UUID NOT NULL REFERENCES tickets(id)` | 対象チケット |
| `author_id` | `UUID NOT NULL REFERENCES users(id)` | 投稿者 |
| `visibility` | `TEXT NOT NULL` | `'public'` / `'internal'`（投稿後不変） |
| `body` | `TEXT NOT NULL` | 本文（Markdown） |
| `is_archived` | `BOOLEAN NOT NULL DEFAULT FALSE` | 親チケットと連動する同期制御フラグ |
| `created_at` | `TIMESTAMPTZ NOT NULL` | 作成日時 |
| `updated_at` | `TIMESTAMPTZ NOT NULL` | 更新日時 |

#### `ticket_links`（同期対象：`is_archived = false`）
| カラム | 型 | 説明 |
| :--- | :--- | :--- |
| `id` | `UUID PRIMARY KEY` | PowerSync 単一主キー要件対応（UUIDv7） |
| `source_ticket_id` | `UUID NOT NULL REFERENCES tickets(id)` | リンク元チケット |
| `target_ticket_id` | `UUID NOT NULL REFERENCES tickets(id)` | リンク先チケット |
| `link_type` | `TEXT NOT NULL` | `caused_by` / `resolved_by` / `included_in` / `duplicates` / `related_to` |
| `created_by` | `UUID NOT NULL REFERENCES users(id)` | 作成者 |
| `is_archived` | `BOOLEAN NOT NULL DEFAULT FALSE` | 両端チケットが両方アーカイブ時に `true` |
| `created_at` | `TIMESTAMPTZ NOT NULL` | 作成日時 |
| — | `UNIQUE (source_ticket_id, target_ticket_id, link_type)` | 重複リンク防止 |

#### `ticket_audit_logs`（非同期：PostgreSQL のみ保持、オンデマンド取得）
| カラム | 型 | 説明 |
| :--- | :--- | :--- |
| `id` | `UUID PRIMARY KEY` | UUIDv7 |
| `ticket_id` | `UUID NOT NULL REFERENCES tickets(id)` | 対象チケット |
| `actor_id` | `UUID NOT NULL REFERENCES users(id)` | 操作ユーザー |
| `action` | `TEXT NOT NULL` | `created` / `updated` / `status_changed` / `reopened` / `comment_edited` / `link_added` / `link_removed` 等 |
| `diffs` | `JSONB NOT NULL` | `{ "field": { "before": ..., "after": ... } }` |
| `request_id` | `TEXT` | 冪等性キー／トレーシング ID |
| `created_at` | `TIMESTAMPTZ NOT NULL` | 発生日時 |

### 6.3 PowerSync Sync Rules 設計イメージ

全運用者（最大数十人）が同一の 1 バケットを共有する **O(1) バケット設計** とすることで、PowerSync サーバー側の計算・ストレージ効率を最大化する。

```yaml
bucket_definitions:
  operator_active:
    # Rust API が発行する kinet JWT のロールクレームが operator のユーザーのみ購読可能
    parameters: |
      SELECT 'global' AS scope
      WHERE auth.parameters()->>'kinet_role' = 'operator'
    data:
      - SELECT id, ticket_key, ticket_type, title, description, status, priority,
               requester_id, requester_email, requester_name, assignee_id,
               details, version, created_at, updated_at, closed_at
        FROM tickets
        WHERE is_archived = false
      - SELECT id, ticket_id, author_id, visibility, body, created_at, updated_at
        FROM ticket_comments
        WHERE is_archived = false
      - SELECT id, source_ticket_id, target_ticket_id, link_type, created_by, created_at
        FROM ticket_links
        WHERE is_archived = false
      - SELECT id, display_name, email, role, is_active, updated_at
        FROM users
```

---

## 7. Rust バックエンド API と並列競合制御

### 7.1 エンドポイント構成
1. **認証・JWKS（Phase 1 ローカル認証）**
   - `GET /.well-known/jwks.json`: RS256 公開鍵セット（PowerSync のトークン検証先）。
   - `POST /api/v1/auth/login`: メール＋パスワード認証 → kinet JWT（JSON）＋リフレッシュトークン（HttpOnly Cookie）発行。初回ログイン時に `requester_email` 一致の代理起票チケットを自動紐付け。
   - `POST /api/v1/auth/refresh`: リフレッシュトークンローテーション＆新 JWT 発行。
   - `POST /api/v1/auth/logout`: リフレッシュトークン失効。
   - `GET /api/v1/auth/me`: ログイン中ユーザー情報取得。
   - `POST /api/v1/admin/users`: 運用者によるローカルユーザー作成（Phase 1 運用用）。
2. **PowerSync 書き込み用エンドポイント（運用者）**
   - `POST /api/v1/sync/upload`: PowerSync の `uploadData()` から送られるトランザクションバッチ（`PUT` / `PATCH` / `DELETE`）を処理。`DELETE` は `ticket_links` のみ許可。
3. **運用者向けオンデマンド API**
   - `GET /api/v1/tickets/search`: 10 万件全体（アーカイブ含む）の検索・ページネーション。
   - `GET /api/v1/tickets/{id}`: アーカイブ済みチケットの詳細・コメント・リンク取得。
   - `GET /api/v1/tickets/{id}/audit-logs`: 操作履歴の取得。
   - `POST /api/v1/tickets/{id}/reopen`: アーカイブ済み（またはクローズ済み）チケットの再オープン（`is_archived = false` へ戻し同期復帰）。
4. **一般利用者ポータル API（`requester` 専用・軽量 REST）**
   - `GET /api/v1/portal/tickets`: 自分が `requester_id` の `inquiry` / `request` 一覧。
   - `POST /api/v1/portal/tickets`: `inquiry` / `request` の新規起票。
   - `GET /api/v1/portal/tickets/{id}`: 自分のチケット詳細＋`visibility = 'public'` のコメントのみ返却。
   - `POST /api/v1/portal/tickets/{id}/comments`: 自分のチケットへの `public` コメント投稿（`waiting_on_requester` 時は自動的に `in_progress` へ遷移）。
   - `POST /api/v1/portal/tickets/{id}/cancel`: 自分の `new` チケットを `cancelled` へ変更。
5. **ヘルスチェック・運用**
   - `GET /healthz`（Liveness）, `GET /readyz`（PostgreSQL 接続確認・Readiness）。

### 7.2 並列操作と競合解決ルール（設計提案）
複数運用者が同じチケットを並列編集した場合、以下の **フィールド単位マージ＋同一フィールド楽観ロック** 戦略をとる：

1. PowerSync SDK の `trackPrevious` を有効化し、`PATCH` 送信時に「変更したフィールドの新値」に加えて「クライアントが見ていた旧値（`previousValues`）」と操作時の `expected_version` を Rust API へ渡す。
2. Rust API は PostgreSQL 内で対象行を `SELECT ... FOR UPDATE` でロックして現在値を確認する：
   - **ケース A（バージョン一致）**: そのまま更新、`version = version + 1`、監査ログ追記 → `200 OK`。
   - **ケース B（バージョン不一致だが、変更対象フィールドの現在値がクライアントの `previousValues` と一致＝別人が別フィールドを変更した）**:
     - 競合なしと判定し、変更対象フィールドのみを**自動マージ**して `version = version + 1`、監査ログ追記 → `200 OK`。
   - **ケース C（バージョン不一致かつ、変更対象フィールドの現在値が既に別値へ変わっている＝同一フィールド衝突）**:
     - `409 Conflict`（衝突フィールドと現在値を返却）を返す。
     - クライアントの `uploadData()` は `409` を受け取ったらそのミューテーションをキューから完了破棄（`transaction.complete()`）し、ユーザーにトースト通知（「他の運用者が先にステータスを更新しました」）を表示。PowerSync の同期により数瞬でサーバー正本状態へローカル SQLite が自動収束する。
3. **冪等性**: `PUT` はクライアント生成の UUIDv7 `id` による `ON CONFLICT DO NOTHING`（または同一 payload の冪等返却）で二重作成を防止。
4. **リトライ分類**:
   - `5xx` / ネットワークエラー → `uploadData()` が例外を投げ、PowerSync SDK が指数バックオフで自動リトライ。
   - `400` / `403` / `405` / `409`（バリデーション違反・権限エラー・削除禁止・競合） → 業務エラーとしてキューを詰まらせないよう `transaction.complete()` で消化し、UI へフィードバックを表示。

---

## 8. Phase 1 成果物とローカル検証環境

Phase 1 では本番 IaC を含めず、以下をリポジトリの成果物とする：
- Rust バックエンド（`kinet-api`）ソースコードおよび本番ビルド用 `Dockerfile`
- TypeScript フロントエンド（`kinet-web`）ソースコードおよび本番ビルド用 `Dockerfile`
- PowerSync 設定ファイル（`sync-rules.yaml`, `powersync.yaml`）および PostgreSQL マイグレーション SQL
- ローカル検証用 `docker compose`（以下の構成を一括起動）：
  - `postgres`（PostgreSQL 17+, `wal_level=logical`）
  - `postgres-powersync-storage`（PowerSync Bucket Storage 用）
  - `powersync`（Self-hosted PowerSync Service）
  - `kinet-api`（Rust / Axum）
  - `kinet-web`（Vite + TypeScript SPA）

---

## 9. 実装者（Builder）に委ねる事項

以下はアーキテクチャ方針に影響しない実装詳細として、後続の実装計画・実装フェーズで選定する：
- TS フロントエンドの UI フレームワーク選定（React / SolidJS 等）、仮想スクロールライブラリ、CSS 設計
- Rust 内のクレート細部（`axum` / `sqlx` / `jsonwebtoken` / `argon2` / `tracing` / `uuid` のバージョンやモジュール分割）
- 画面ワイヤーフレーム・デザインシステム・具体的なショートカットキー割り当て
- PostgreSQL 全文検索のインデックス実装（`pg_trgm` vs `PGroonga`：日本語検索要件に応じて選択）
- 日次アーカイブジョブの実行方式（Rust プロセス内スケジューラ＋PG Advisory Lock vs 外部トリガ）
- テスト戦略の詳細（Rust 統合テスト、PowerSync 同期 E2E テスト等）
