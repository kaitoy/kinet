---
title: Operator Workbench
description: Operator Workbench のキュー、タブ、ローカルフィルタ、同期ステータス表示、AI トリアージ提案の使い方。
---

# Operator Workbench

**Operator Workbench**（`/ops`）は `Admin` と `Operator` アカウント向けのメインワークスペースです。キュー切替、アクティブチケットの検索、絞り込み、詳細表示といった日常の読み取り操作はすべてブラウザ内の OPFS SQLite データベースに対してローカル実行されます。

## 画面構成 {#layout-overview}

### トップヘッダー {#top-header}

- **ワークスペース名とロールバッジ**: `Operator Workbench` と自身のロールバッジ（`Admin` または `Operator`）を表示します。
- **同期ステータスバッジ**: ブラウザと PowerSync 間のリアルタイム同期状態を示します。
- **New Ticket**: チケット作成モーダルを開きます（ショートカット: `c`）。
- **Commands (Ctrl+K)**: コマンドパレットを開きます（ショートカット: `Ctrl+K` / `Cmd+K`）。
- **アカウントとテーマ切替**: 表示名・メールアドレス、カラーテーマ切替（`Light`、`Dark`、`System`）、サインアウトボタンを配置しています。

### 同期ステータスバッジ {#sync-status-badge}

各バッジはモノクロのステータスアイコンと明示的なラベルを組み合わせており、色だけに頼らず接続状態を判別できます。

| バッジ | アイコン | 状態 | 意味 |
|---|---|---|---|
| **Connected** | チェックマーク付き円アイコン | 接続済み | PowerSync に接続され、待機状態です。 |
| **Syncing** | 回転する同期矢印アイコン | 同期中 | ローカル変更のアップロードまたは更新のダウンロードを実行中（同期に 200ms 以上かかった場合に表示）。 |
| **Connecting** | 回転するスピナーアイコン | 接続中 | サインイン直後や再接続時に PowerSync ストリームを確立中。 |
| **Offline Ready** | クラウド切断アイコン | オフライン | ネットワーク切断中。ローカルの閲覧とキューイングされた書き込みはそのまま継続できます。 |

### 左サイドバー {#left-sidebar}

- **Queues**:
  - `ALL` **All Tickets** — 全種別のアクティブ（未アーカイブ）チケット一覧とリアルタイム件数。
  - `INC-` **Incident**、`CHG-` **Change Request**、`INQ-` **Inquiry**、`PRB-` **Problem**、`REL-` **Release**、`REQ-` **Request** — 種別ごとのキューとリアルタイム件数。
- **History**:
  - `ARC` **Archive Search** — アクティブおよびアーカイブ済みチケットを横断する PostgreSQL 全履歴検索。
- **Administration** *(Admin ロールのみ表示)*:
  - `USR` **Users** — ユーザー作成、ロール変更、無効化、パスワードリセット。
  - `FLD` **Ticket Fields** — カスタム項目、ステータスワークフロー、優先度選択肢の管理。

## ワークスペースタブ {#workspace-tabs}

メインキャンバスはマルチタブ構成になっており、一覧の位置を失わずに複数のチケットを並行してトリアージできます。

- **Ticket List** は常に先頭タブとして固定されます。
- チケットをクリックする（または選択行で `Enter` を押す）と、`<ticket_key> · <title>` の **Ticket Detail** タブが開きます。
- 詳細タブを閉じるには、`×` ボタンのクリック、タブの中クリック、またはアクティブ時の `Alt+W` を使用します。
- タブバーにフォーカスがあるときは、`ArrowLeft`、`ArrowRight`、`Home`、`End` でタブ間を移動し、`Delete` または `Backspace` でフォーカス中の詳細タブを閉じられます。

## アクティブキューの検索と絞り込み {#searching-and-filtering-active-queues}

**Ticket List** タブ上部で次を操作できます。

- **検索バー**（ショートカット: `/`）: チケットキー、タイトル、リクエスター名・メールアドレスをローカル SQLite で即座に検索します。
- **ドロップダウンフィルタ**: **Status**、**Priority**、**Assignee** で仮想スクロール一覧を絞り込みます。
- **Clear**: 適用中の検索条件・フィルタをワンクリックで解除します。

一覧は仮想化されているため、数千件のアクティブチケットがあっても滑らかにスクロールできます。

## AI トリアージ提案（任意） {#ai-triage-suggestions-optional}

管理者が Decision API プロバイダーを設定している場合（[設定リファレンス](../operations/configuration.md#decision-api-optional) を参照）、編集可能なチケットを開くとバックグラウンドで自動的に提案が評価されます。

- **優先度と単一選択の詳細項目**: 信頼度 50% 以上かつ現在値と異なる場合、**Priority** や単一選択の詳細項目（Incident Severity、Change Type、Risk Level、カスタム選択項目など）の横に **Suggested: `<value>` `<confidence>%`** チップが表示されます。**Accept** で楽観的に適用し、**Dismiss** で非表示にできます。
- **Suggested Links**: 信頼度 55% 以上の関連アクティブチケットが最大 5 件、**Linked Tickets** の上に **Suggested Links** として表示され、ワンクリックで関連付けられます。

Decision API プロバイダーが未設定の場合、提案機能は静かに無効のままとなり UI には表示されません。
