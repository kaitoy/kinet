---
title: アーカイブ検索と再オープン
description: PostgreSQL 上の 10 万件超の過去チケットを検索し、アーカイブ済みチケットをアクティブ同期へ再オープンする手順。
---

# アーカイブ検索と再オープン

アクティブキューはローカル SQLite を高速に保つため、オープン中のチケットと最近クローズされたチケット（`ARCHIVE_AFTER_DAYS` 以内、デフォルト 90 日）のみを保持します。過去のインシデント調査や監査、再発問題の追跡には **Archive Search** を使用します。

## Archive Search を開く {#opening-archive-search}

- 左サイドバーの **History** 配下にある `ARC` **Archive Search** をクリックする、または
- コマンドパレット（`Ctrl+K` / `Cmd+K`）を開き、**Search Archive (all historical tickets)** を選択します。

## 過去チケットを検索する {#searching-historical-tickets}

アクティブな Ticket List とは異なり、**Archive Search** はトライグラム（`pg_trgm`）インデックスを用いて PostgreSQL 上のアクティブおよびアーカイブ済み全チケットを直接検索します。

| フィルタ | 動作 |
|---|---|
| **Keyword** | 全履歴に対してチケットキー、タイトル、説明を部分一致検索します。 |
| **Type** | 6 種類の ITSM チケット種別で絞り込みます。 |
| **Status** | 無効化された過去ステータスを含め、任意のステータスで絞り込みます。 |
| **Priority** | 無効化された過去優先度を含め、任意の優先度で絞り込みます。 |
| **Assignee** | 担当オペレーターで絞り込みます。 |
| **Include archived** | デフォルトでチェック済み。外すと未アーカイブのチケットのみを対象にします。 |

**Search Archive** をクリックして検索を実行します。結果は **1 ページ 25 件** でページネーション表示され、**Previous** / **Next** で移動できます。**Back to Active Queue** をクリックするといつでもアクティブキューへ戻れます。

## アーカイブ済みチケットの確認と再オープン {#previewing-and-reopening-an-archived-ticket}

1. 検索結果の行をクリックすると、右側のペインに読み取り専用の詳細（説明、詳細項目、リンク、コメント）が表示されます。
2. クローズ済みまたはアーカイブ済みのチケットで追加対応が必要な場合は、**Reopen Ticket** をクリックします。
3. kinet は PostgreSQL 上で次をアトミックに実行します。
   - チケットの `is_archived` と `closed_at` を解除します。
   - その種別に設定された **Reopen Target** ステータス（例: Incident は `In Progress`、Problem は `Investigating`、Change Request は `Draft`）へ遷移させます。
   - 関連コメントおよび対象リンクをアクティブ同期へ復元します。
   - 監査履歴に再オープン記録を追記します。
4. PowerSync が再オープンされたチケットを接続中のオペレーターへ配信し、ワークベンチはそのままアクティブな **Ticket Detail** タブで開くため、即座に編集を開始できます。
