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

- **上部検索バー**: 全体の **Keyword**（チケットキー・タイトル・説明に部分一致）を入力し、**Include archived**（デフォルトでチェック済み）を切り替えて **Search Archive** をクリックします。**Reset** ですべての検索・フィルタ・ソート条件を初期化できます。
- **列ヘッダーメニュー**: 各列ヘッダー（**Key**、**Type**、**Title**、**Priority**、**Status**、**Assignee**、**Archived**、**Updated**、および表示中のオプション・カスタム列）をクリックして、サーバー側でのソートや列ごとの絞り込みを行えます。**Status**・**Priority** およびカスタム選択項目のフィルタには無効化された過去オプションも含まれるため、アーカイブ済みレコードも確実に検索できます。
- **Columns ピッカーと列幅リサイズ**: **Columns** から **Requester**・**Created** やカスタム詳細項目を列として追加表示でき、ヘッダー右端のドラッグで列幅も調整できます。

結果は **1 ページ 25 件** でページネーション表示され、**Previous** / **Next** で移動できます。**Back to Active Queue** をクリックするといつでもアクティブキューへ戻れます。

## アーカイブ済みチケットの確認と再オープン {#previewing-and-reopening-an-archived-ticket}

1. 全幅の検索結果テーブルで行（またはチケットキー）をクリックすると、テーブル下部に読み取り専用の詳細ペイン（説明、詳細項目、リンク、コメント、ダウンロード可能な添付ファイル、およびフィルタ・ページネーション・参照解決に対応した **Audit History** タブ）が表示されます。コメント、チケットの添付ファイル、リンク、ウォッチャーは 25 件ずつ読み込まれます。続きは **Show older comments**、**Show more attachments**、**Show more links**、**Show more watchers** をクリックすると表示されます。
2. クローズ済みまたはアーカイブ済みのチケットで追加対応が必要な場合は、**Reopen Ticket** をクリックします。
3. kinet は PostgreSQL 上で次をアトミックに実行します。
   - チケットの `is_archived` と `closed_at` を解除します。
   - その種別に設定された **Reopen Target** ステータス（例: Incident は `In Progress`、Problem は `Investigating`、Change Request は `Draft`）へ遷移させます。
   - 関連コメント、添付ファイル、および対象リンクをアクティブ同期へ復元します。
   - 監査履歴に再オープン記録を追記します。
4. PowerSync が再オープンされたチケットを接続中のオペレーターへ配信し、ワークベンチはそのままアクティブな **Ticket Detail** タブで開くため、即座に編集を開始できます。
