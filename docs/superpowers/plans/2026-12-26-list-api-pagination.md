# 一覧APIのページネーション Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** 一覧API 7本にページネーション・フィルタ・ソートを付け、独自形式だった3本（`tickets/search`、`users`、`schema/audit-logs`）も同じ形式に揃え、今後の一覧APIでも必須にする。

**Architecture:** `query.rs` の `parse_list_query` に、カラム定義からSQLを組み立てる共通処理 `fetch_page` を足し、9本で使う。`tickets/search` は並び順がスキーマ次第なので、既存の並び替えSQLを残し、解析とフィルタだけ共通処理に載せる。`/platform` の表はソートと絞り込みをAPIに移す。OpenAPIを検査する単体テストで、今後の漏れを防ぐ。

**Tech Stack:** Rust (Axum, SQLx, utoipa)、React 19 + TypeScript、Vitest、Docusaurus

**Spec:** `docs/superpowers/specs/2026-12-26-list-api-pagination-design.md`

## Global Constraints

- `limit` は 1〜1000（デフォルト 20）、`offset` は 0 以上（デフォルト 0）。
- ソートは `s=-created_at,name`、フィルタは `q=field:op:value`。フィールド名は `snake_case` のみ。
- レスポンスの `data` は `{ items, total, limit, offset }`。
- 不明なパラメータ、フィールド、演算子、不正な値は `400`。
- 画面の1ページは 25 件。
- 業務データのクエリは必ず `tenant_id` で絞る。`web/src/ops/` を `portal`、`platform`、`shared`、`components/ui` から import しない。
- 公開シンボルには doc コメントを付ける。リポジトリのコード、コメント、コミットは英語（この計画書のみ日本語）。
- 新しい依存は追加しない。
- コミット前に `/verify` を実行する（docs とテストだけのコミットは除く）。コミット末尾に `Co-Authored-By: Claude Opus 5.6 <noreply@anthropic.com>` を付ける。

## Review Focus

- 最終ページの行が減って `offset` が範囲外になったとき、空の表で止まらず最後のページに戻る（Task 5、6）。
- 2ページ目でフィルタやソートを変えたら、1ページ目に戻る（Task 5）。
- 同じ値の行が並ぶソートでも、ページ間で重複や欠落が出ない（Task 1）。
- `%`、`_`、`:`、`&` を含む検索文字がそのまま検索される（Task 1、3、5）。
- 遅れて届いた古いページの応答が、新しいページを上書きしない（Task 6。Task 5 は `usePlatformResource` が対応済み）。

---

### Task 1: 共通処理と管理用一覧（user-groups、ticket-queues）

**Files:**
- Modify: `crates/kinet-api/src/query.rs`, `src/groups.rs`, `src/queues.rs`
- Test: `crates/kinet-api/tests/user_groups_test.rs`, `tests/ticket_queues_test.rs`, `tests/tenancy_test.rs:411`

**Interfaces:**
- Produces（すべて `crate::query`）:
  - `struct Page<T> { items: Vec<T>, total: i64, limit: i64, offset: i64 }`（`Serialize + ToSchema`）
  - `struct PageParams { limit: Option<i64>, offset: Option<i64>, s: Option<String>, q: Option<Vec<String>> }`（`IntoParams`、文書化専用。ハンドラは `RawQuery` で受ける）
  - `enum ColumnKind { Text, Enum(&'static [&'static str]), Uuid, Bool, Int, Timestamp }`
  - `struct ListColumn { name: &'static str, expr: &'static str, kind: ColumnKind, sort_expr: Option<&'static str> }`、`const fn ListColumn::new(name, expr, kind) -> Self`、`const fn sorted_by(self, expr: &'static str) -> Self`
  - `async fn fetch_page<T>(pool: &PgPool, raw_query: Option<&str>, columns: &[ListColumn], default_sort: &str, select: &str, push_from: impl Fn(&mut QueryBuilder<'_, Postgres>)) -> Result<Page<T>, ApiError>`

`select` は `SELECT` と `FROM` の間の文字列、`push_from` は ` FROM … WHERE …`（バインド込み）を足す関数。件数用と行用の2回呼ぶ。`default_sort` は `s` と同じ書式。

- [ ] **Step 1: `query.rs` に失敗する単体テストを書く**

SQL組み立ては、DBなしで試せる内部関数 `push_filters(qb, columns, &[FilterSpec]) -> Result<(), ApiError>` と `push_order(qb, columns, &[SortSpec]) -> Result<(), ApiError>` に分ける（`push_filters` は Task 3 でも使うので `pub(crate)`）。`qb.sql()` を比較する。カラムは `new("id", "g.id", Uuid)`、`new("name", "g.name", Text).sorted_by("lower(g.name)")`、`new("is_active", "g.is_active", Bool)`、`new("role", "g.role", Enum(&["admin", "operator"]))`。

| テスト名 | 入力 | 期待値 |
|---|---|---|
| `order_appends_id_tie_breaker` | `s=-name` | ` ORDER BY lower(g.name) DESC, g.id DESC` |
| `order_keeps_explicit_id` | `s=name,id` | `g.id` は1回だけ |
| `filters_bind_values` | `q=name:like:50%25_a` | ` AND g.name ILIKE $1 ESCAPE '\'` |
| `filters_keep_colons_in_values` | `q=name:eq:a:b` | 成功し、値は `a:b` |
| `rejects_bad_filters` | `q=nope:eq:1`、`q=is_active:like:t`、`q=is_active:eq:yes`、`q=id:eq:x`、`q=role:eq:root`、`s=nope`、`field=x` | すべて `ApiError::Validation` |

型ごとの演算子: Text は `eq ne like in`、Enum は `eq ne in`（候補にない値は `400`）、Uuid は `eq ne in`、Bool は `eq ne`、Int と Timestamp は `like` 以外すべて。Text の `eq`、`ne`、`in` は大文字小文字を区別する。大文字小文字を無視するソートには `sorted_by` を使う。

- [ ] **Step 2: 失敗を確認する**

Run: `cd crates/kinet-api && cargo test --lib query::`
Expected: 未定義のためコンパイルエラー

- [ ] **Step 3: 実装する**

`push_order` は `sort_expr` があれば優先する。`id` カラムは必須で、タイブレークの向きは最後のソート項目に合わせる。ILIKE には既存の `escape_ilike_pattern` を使う。

- [ ] **Step 4: `list_groups` と `list_queues` の失敗する結合テストを書く**

`lists_are_paged_filtered_and_sorted` を両ファイルに追加する。3件作り、次を確認する。

- `?limit=2`: `items` 2件、`total` 3、`limit` 2、`offset` 0
- `?limit=2&offset=2`: 残り1件で、1ページ目と重複しない
- 同じ `display_order` のキュー3件を `limit=1` で3回取得すると、IDが3種類になる
- `?s=-name&q=name:like:<1件だけに一致する文字>`: その1件、`total` 1
- `?limit=0`、`?bogus=1`: `400`

`tenancy_test.rs:411` は `items` を読むように変え、`total` に他テナントの行が含まれないことも確認する。

- [ ] **Step 5: 2つのハンドラを `fetch_page` に移す**

`RawQuery` を受け、`params(PageParams)`、`body = ApiResponse<Page<…>>`、`400` を `#[utoipa::path]` に加える。使えるフィールドは spec の表のとおりで、description に列挙する。

- [ ] **Step 6: テストを通す**

Run: `docker compose up -d postgres && cargo test --lib query:: && cargo test --test user_groups_test --test ticket_queues_test --test tenancy_test`
Expected: PASS

- [ ] **Step 7: コミットする** — `feat(api): page, filter and sort user groups and ticket queues`

### Task 2: ポータルとプラットフォームのAPI

**Files:**
- Modify: `crates/kinet-api/src/portal/routes.rs`, `src/tenants.rs`
- Test: `crates/kinet-api/tests/portal_test.rs`, `tests/platform_test.rs`, `tests/watchers_test.rs`

**Interfaces:**
- Consumes: Task 1 の `fetch_page`、`Page`、`PageParams`、`ListColumn`
- Produces: 5本のGETが `Page<T>` を返す。`PortalTicketListResponse`、`PortalParticipantListResponse`、`ListTenantUsersQuery`、`MAX_ROWS` は削除する。

- [ ] **Step 1: 失敗するテストを書く**

- `portal_test.rs::ticket_list_is_paged`: 自分のチケット3件と他人の1件で、`?limit=2` は `total` 3。`?limit=2&offset=2` は1件で重複なし。`?q=details:eq:x` は `400`。運用者専用の詳細フィールドが `items` に出ない。
- `portal_test.rs::participant_list_is_paged`: 2件で `?limit=1` は `total` 2。他人のチケットは `404`。
- `platform_test.rs::platform_lists_are_paged_filtered_and_sorted`:
  - `tenants?q=slug:eq:acme` は1件。`tenants?s=-user_count&limit=1` は最多のテナント
  - `tenants/{acme}/users?q=name_or_email:like:ADMIN@` は1件。一致なしは `200` で `total` 0。存在しないテナントは `404`
  - `impersonations?q=state:eq:in_progress` は進行中の行だけ。`impersonations?s=ended_at` は終了時刻なしが最後
- 既存テストの `events.as_array()` などは `["items"]` を読むように直す。

- [ ] **Step 2: 失敗を確認する**

Run: `cargo test --test portal_test --test platform_test --test watchers_test`
Expected: 追加したテストが FAIL

- [ ] **Step 3: 5つのハンドラを移す**

- `state` と `role` は `Enum`。`state` の式: `CASE WHEN e.ended_at IS NOT NULL THEN 'ended' WHEN <既存の EXISTS> THEN 'in_progress' ELSE 'expired' END`。`in_progress` フィールドは残す。
- `name_or_email`: `display_name || ' ' || email`。`target`: `u.display_name || ' ' || u.email`。
- 参加者一覧は、先に `lock_own_portal_ticket` で所有を確認する。`fetch_participants` が他で使われていなければ削除する。
- ユーザー一覧は、`total` が 0 のときだけ `fetch_tenant` で `404` を判定する。

- [ ] **Step 4: 全テストを通す**

Run: `cargo fmt --check && cargo clippy --all-targets -- -D warnings && cargo test`
Expected: PASS、警告なし

- [ ] **Step 5: コミットする** — `feat(api)!: page, filter and sort portal and platform lists`

### Task 3: 既存3本（tickets/search、users、schema/audit-logs）を揃える

APIと画面を同じコミットで変え、途中で画面が壊れないようにする。

**Files:**
- Create: `web/src/shared/listQuery.ts`, `web/src/shared/__tests__/listQuery.test.ts`
- Modify: `crates/kinet-api/src/users/routes.rs`, `src/schema/routes.rs`, `src/tickets/search.rs`
- Modify: `web/src/ops/components/UserManagementView.tsx`, `FieldCustomizationView.tsx`, `ArchiveSearchView.tsx`, `TicketAuditHistory.tsx`, `web/src/shared/types.ts`, `scripts/e2e-verify.mjs:1125`
- Test: `crates/kinet-api/tests/users_test.rs`, `schema_api_test.rs`, `archive_search_test.rs`, `user_groups_test.rs:251-270`
- Test: `web/src/ops/__tests__/user-management.test.tsx`, `field-customization.test.tsx`, `operator-ui.test.tsx`

**Interfaces:**
- Consumes: Task 1 の `fetch_page`、`push_filters`、`Page`、`PageParams`、`ListColumn`、`ColumnKind`
- Produces:
  - `interface Page<T> { items: T[]; total: number; limit: number; offset: number }`（`shared/types.ts`）
  - `type FilterOp = 'eq' | 'ne' | 'lt' | 'lte' | 'gt' | 'gte' | 'like' | 'in'`、`type ListFilter = readonly [field: string, op: FilterOp, value: string]`
  - `buildListQuery(options: { filters?: readonly ListFilter[]; sort?: { field: string; direction: 'asc' | 'desc' } | null; limit: number; offset: number }): string`（`shared/listQuery.ts`）。先頭の `?` なしで `q…&s&limit&offset` の順に返す。値は trim し、空の値のフィルタは省く

- [ ] **Step 1: 失敗するテストを書く（API）**

既存テストのURLを新形式に書き換える（例: `?role=operator&is_active=true` → `?q=role:eq:operator&q=is_active:eq:true`）。`tickets/search` は spec の対応表に従う。期待する行は変えない。値が変わるものと追加分は次のとおり。

- 旧パラメータ（`users?role=admin`、`users?sort_by=email`、`tickets/search?include_archived=true`、`schema/audit-logs?actor=x`）は `400`
- `users?limit=101` は `200`、`limit=1001` は `400`。`tickets/search?limit=500` は `limit` 500 を返し、`limit=0` は `400`
- `users?q=role:eq:superadmin`、`schema/audit-logs?q=entity_type:eq:ticket`、`tickets/search?q=ticket_type:eq:bogus`、`q=priority:eq:critical`、`q=details.unknown_key:eq:x`、`s=details.regions`（複数選択）は `400`
- `tickets/search?q=details.regions:eq:eu&q=details.regions:eq:us` は両方を含むチケットだけ
- `tickets/search?q=status:in:new,closed` と `s=priority,-created_at` が動く
- `tickets/{id}/audit-logs?limit=2` は `items` 2件と全件数の `total` を返し、`field=` や `q=` で絞ると `total` も減る
- `%`、`_`、`\` を含む検索の既存テストは、`text:like:` と `name_or_email:like:` で同じ結果になる

- [ ] **Step 2: 失敗を確認する**

Run: `cargo test --test users_test --test schema_api_test --test archive_search_test --test user_groups_test`
Expected: 書き換えたテストが FAIL

- [ ] **Step 3: APIを移す**

- `users`、`schema/audit-logs`: `fetch_page` を使う。`role` と `entity_type` は `Enum`。`actor` は `u.display_name`。旧クエリ構造体、レスポンス構造体、ソート用 enum は削除する。
- `tickets/search`: `parse_list_query` で解析し、フィルタを2つに分ける。
  - `push_filters` に渡すもの: `id`、`ticket_key`、`title`、`ticket_type`（`Enum`）、`status`、`priority`、`is_archived`、`created_at`、`updated_at`
  - 専用の処理: `text` と `requester`（`like` のみ。索引を使うため既存の `OR` 条件を残す）、`assignee_id` と `assignee_group_id`（`eq` のみ。`unassigned` 可）、`details.<key>`（spec の対応表の演算子のみ）。他の演算子は `400`
  - `priority` の値は `schema.is_known_priority` で検査する。項目定義と状態の並び順に使うチケット種別は、`ticket_type:eq:` があればその値
  - `apply_search_order` は `SortSpec` を順に処理する形にし、項目ごとのSQLは変えない。最後に `t.id` を1回だけ付ける
  - `field=` は `400`
- `tickets/{id}/audit-logs`: パラメータ（`field` を含む）と絞り込みは変えず、`Page<AuditLogItem>` を返す。件数は同じ条件の `COUNT(*)`。`TicketAuditHistory.tsx` は `items` を読み、「Load more」の有無を `total` で決める。

- [ ] **Step 4: APIのテストを通す**

Run: `cargo fmt --check && cargo clippy --all-targets -- -D warnings && cargo test`
Expected: PASS、警告なし

- [ ] **Step 5: 失敗するテストを書く（画面）**

- `listQuery.test.ts::builds an encoded query`: フィルタ `['title', 'like', ' a&b:50% ']`、ソート `created_at` 降順、`limit` 25、`offset` 0 が `q=title%3Alike%3Aa%26b%3A50%25&s=-created_at&limit=25&offset=0` になる
- `listQuery.test.ts::skips blank filters`: 空白だけの値は出ない
- 画面の既存テストは期待URLを新形式に直す（例: `/api/v1/users?q=name_or_email%3Alike%3Aalice&q=role%3Aeq%3Aoperator&q=is_active%3Aeq%3Afalse&s=email&limit=25&offset=0`）
- アーカイブ検索: カスタム項目の絞り込みが `details.<key>`、ソートが `s=details.<key>` で送られる。アーカイブを除外したときだけ `is_archived:eq:false` を送る

- [ ] **Step 6: 3画面を `buildListQuery` に移す**

`ticketColumns.tsx` の `detail:<key>` はローカルの一覧でも使うため変えず、`ArchiveSearchView` で送信時に `details.<key>` に変換する。`TicketSearchResponse` などの手書き型は `Page<T>` に置き換える。 `.claude/skills/verify/SKILL.md:63-64` の `?q=INC-1` も `?q=ticket_key:like:INC-1` に直す。

Run: `cd web && pnpm run build && pnpm test --run`
Expected: PASS（ポータルと `/platform` の画面は Task 5、6 まで旧形式のモックで通る。実際のAPIとはそれまで噛み合わない）

- [ ] **Step 7: コミットする** — `feat!: give ticket search, users and schema audit logs the shared list parameters`

### Task 4: 今後のAPIのルールと検査

**Files:**
- Modify: `crates/kinet-api/src/openapi.rs`（テスト）, `AGENTS.md`, `crates/kinet-api/openapi.json`, `web/src/generated/api/`（後の2つは生成）

**Interfaces:**
- Consumes: Task 1〜3 のOpenAPI定義
- Produces: 生成済みのTypeScript型

- [ ] **Step 1: テスト `list_endpoints_share_paging_filter_and_sort_parameters` を書く**

全GETの `200` の `application/json` スキーマで `$ref` と `allOf` を解決し、`data` が配列、または `items` が配列のオブジェクトなら一覧とみなす。一覧には query パラメータ `limit`、`offset`、`s`、`q` を求め、不足していれば「メソッド、パス、不足名」を出して失敗させる。検出した一覧が 14 本であることも確認し、検出漏れで素通りしないようにする。

例外は定数 `(path, 理由)` に置き、`/api/v1/notifications/preferences`（固定の集合）だけを載せる。

- [ ] **Step 2: 検査が働くことを確かめる**

`list_groups` の `params(PageParams)` を一時的に外す。
Run: `cargo test --lib openapi::`
Expected: `/api/v1/user-groups` を挙げて FAIL。戻すと PASS

- [ ] **Step 3: `AGENTS.md` に `## List endpoints` を足す**（`## Keeping tests in sync` の前）

```markdown
## List endpoints

Every `GET` that returns a collection must be paged, filtered and sorted the same way:

- Build it with `fetch_page` and a `ListColumn` table (`crates/kinet-api/src/query.rs`), document it with `PageParams`, and return `Page<T>` (`{ items, total, limit, offset }`).
- Parameters: `limit` (1 to 1000, default 20), `offset`, `s=-created_at,name` to sort, and repeatable `q=field:op:value` to filter. Do not add `sort_by`, `sort_dir` or one-off filter parameters.
- Screens showing a page must sort and filter through the API, not over the loaded rows.
- `list_endpoints_share_paging_filter_and_sort_parameters` in `openapi.rs` enforces this. Exempt an endpoint there only when its size is fixed, and give the reason.
```

- [ ] **Step 4: 生成物を更新する**

Run: `cd crates/kinet-api && cargo run --bin export_openapi -- --output openapi.json && cd ../../web && pnpm run generate:api`
Expected: `git diff --stat` に `openapi.json` と `web/src/generated/api/` が出る

- [ ] **Step 5: コミットする** — `test(api): require paging, filters and sorting on list endpoints`

### Task 5: プラットフォーム画面

**Files:**
- Create: `web/src/components/ui/list-pager.tsx`, `web/src/platform/usePlatformList.ts`
- Modify: `web/src/platform/PlatformTable.tsx`, `TenantsView.tsx`, `TenantDetailView.tsx`, `ImpersonationsView.tsx`, `web/src/shared/TenantSwitcher.tsx`, `web/src/shared/types.ts`
- Test: `web/src/platform/__tests__/platform.test.tsx`

**Interfaces:**
- Consumes: Task 3 の `Page<T>`、`ListFilter`、`buildListQuery`
- Produces:
  - `ListPager({ page, disabled, onOffsetChange }: { page: { items: readonly unknown[]; total: number; limit: number; offset: number }; disabled?: boolean; onOffsetChange: (offset: number) => void })`。`total` が 0 なら何も描画しない
  - `usePlatformList<T>(path: string, search?: string): PlatformList<T>`。`PlatformResource<Page<T>>` に `sort`、`setSort`、`filters`、`setFilter`、`setOffset` を加えたもの。`search` は `name_or_email` の `like` で送る文字列
  - `PlatformColumn<T>` は `value` と `filterValue` をやめ、`sortField?: string` と `filterField?: string` を持つ

- [ ] **Step 1: 失敗するテストを書く**

- `pages through tenants`: `total: 30` で `Showing 1–25 of 30`。Next で `offset=25` を要求し、Previous で `offset=0` に戻る
- `returns to the first page when a filter or sort changes`: 2ページ目で絞り込むと `offset=0` と `q=display_name:like:ac` を要求する。ソートは `s=-display_name`
- `encodes filter text`: `a&b:50%` が、デコード後に `display_name:like:a&b:50%` になる
- `steps back when the page no longer exists`: `offset=25` に `items: []`、`total: 25` を返すと、`offset=0` を要求する
- `TenantSwitcher` が `limit=1000` を要求する
- 既存のモックは `Page` 形式に直す

- [ ] **Step 2: 失敗を確認する**

Run: `cd web && pnpm test --run src/platform`
Expected: 追加したテストが FAIL

- [ ] **Step 3: 実装する**

- `ListPager` の見た目は `UserManagementView.tsx:565-597` に合わせる（`Showing {start}–{end} of {total}`、Previous / Next）。`ops` の既存3画面は変えない。
- テキストの絞り込みは `like`、選択式は `eq`。テキストは 250ms 遅らせてから送る。クエリは `buildListQuery` で作る。
- 絞り込み、ソート、`search`、`path` の変更で `offset` を 0 に戻す。空ページで `total > 0` なら `floor((total - 1) / 25) * 25` に移る。
- なりすまし履歴の「Ended」は、ソートが `ended_at`、絞り込みが `state`。
- テナント件数の表示は `total` を使う。「The 200 most recent entries are shown.」と `MAX_USERS` の案内は削除する。`PlatformTable` の `ponytail:` コメントも削除する。
- `TenantSwitcher` には `// ponytail: first 1000 tenants; add a search box beyond that.` を付ける。

- [ ] **Step 4: テストを通す**

Run: `pnpm run build && pnpm test --run`
Expected: PASS（`bundle-isolation.test.ts` を含む）

- [ ] **Step 5: コミットする** — `feat(web): page, filter and sort platform lists through the API`

### Task 6: ポータル画面、マニュアル、全体確認

**Files:**
- Modify: `web/src/portal/PortalApp.tsx`, `PortalTicketList.tsx`, `PortalParticipants.tsx`, `DESIGN.md`
- Modify: `website/docs/guides/requester-portal.md`, `platform-administration.md` と `website/i18n/ja/docusaurus-plugin-content-docs/current/guides/` の同名ファイル
- Test: `web/src/portal/__tests__/`（一覧を扱う既存ファイル）、`notifications-portal.test.tsx`

**Interfaces:**
- Consumes: Task 3 の `Page<T>`、`buildListQuery` と Task 5 の `ListPager`
- Produces: `PortalTicketList` は `tickets` の代わりに `page: Page<TicketRecord> | null` と `onOffsetChange` を受ける

- [ ] **Step 1: 失敗するテストを書く**

- `pages through tickets`: `total: 30` で件数表示は `30 tickets`、Next で `limit=25&offset=25` を要求する
- `keeps the page after returning from a ticket`: 2ページ目からチケットを開いて戻ると `offset=25` を要求する
- `steps back when the page no longer exists`: Task 5 と同じ条件
- `ignores a stale page`: Next、Previous と続けて押し、Next の応答が後から届いても1ページ目のまま
- 参加者一覧が `limit=1000` を要求する

- [ ] **Step 2: 失敗を確認する**

Run: `pnpm test --run src/portal`
Expected: 追加したテストが FAIL

- [ ] **Step 3: 実装する**

既存の `AbortController` を使い続ける。チケット作成後は `offset` を 0 に戻し、一覧に戻ったときの再取得に任せる。読み込み中は前のページを表示したまま `ListPager` を無効にする。

- [ ] **Step 4: 文書を更新する**

- ポータル（英日）: 一覧は1ページ25件で、Previous / Next で移動する
- プラットフォーム（英日）: 200件の制限の記述を消し、1ページ25件で、列の絞り込みとソートは全件が対象と書く
- `DESIGN.md`: 共通部品として `ListPager` を載せる

Run: `cd website && pnpm run build`
Expected: 両ロケールで成功

- [ ] **Step 5: 全体を確認する**

Run: `docker compose up -d --build && node scripts/e2e-verify.mjs`、続けて `/verify`
Expected: E2Eがすべて PASS。ポータル、`/platform` の表、アーカイブ検索、ユーザー管理、スキーマ監査ログで、ページ移動、絞り込み、ソートが動く

- [ ] **Step 6: コミットする** — `feat(portal): page the ticket list`
