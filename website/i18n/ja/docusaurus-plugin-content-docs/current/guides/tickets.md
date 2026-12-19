---
title: チケットの管理
description: Operator Workbench でのチケット作成、編集、カスタム詳細項目、リンク、公開・内部コメント、監査履歴の確認方法。
---

# チケットの管理

このガイドでは、Operator Workbench での日常的なチケット操作（作成、メタデータ・詳細項目の編集、関連チケットのリンク、公開・内部コメントの投稿、監査履歴の確認）を解説します。

## チケットを作成する {#creating-a-ticket}

ヘッダーの **New Ticket** をクリック（または `c` を押下）します。モーダルでは現在表示中のキューのチケット種別（**All Tickets** 表示時は **Incident**）が初期選択されます。

1. **Ticket Type**、**Status**、**Priority**、および必要に応じて **Assignee** を選択します。
2. **Title** と **Description** を入力します。
3. **Requester** を指定します。
   - **Registered User** から既存アカウントを選択する、または
   - **Unregistered / External Requester** にチェックを入れて **Requester Email**（および任意の **Requester Name**）を入力し、後日アカウント作成時に自動紐づけされるシャドウリクエスターチケットを作成します。
4. **`<Type> Details`** セクションの種別別項目を入力します（必須項目には `*` が表示されます）。
5. 送信すると楽観的にチケットが作成され、チケットキーが採番されて PostgreSQL および他オペレーターへ即時同期されます。

## チケットを編集する {#editing-a-ticket}

任意のチケットを **Ticket Detail** タブで開きます。

- **Status、Priority、Assignee**: ドロップダウンを変更すると保存ボタンなしで即座に楽観適用されます。
- **Title**: インライン編集して **Save Title**（変更破棄は **Reset**）をクリックします。
- **Description**: **Overview** タブ内で編集し、**Save Description** をクリックします。
- **`<Type> Details`**: 種別別項目やカスタム項目を更新し、**Save Details** をクリックします。
- **クローズ済みチケットの再オープン**: クローズ状態のチケットではヘッダーに **Reopen Ticket** が表示され、クリックすると種別の **Reopen Target** ステータスへ戻ります。

操作欄の下のメタデータ行には **Requester**、**Created**、**Updated**、**Closed**（クローズ時）、および現在の楽観ロック **Version**（`v1`、`v2`、…）が表示されます。

:::tip
別のオペレーターが同時に同じチケットの異なる項目を編集した場合、kinet は両方の変更を自動的にマージします。同一項目を同時に編集した場合は **Sync Conflict (409)** トーストでサーバー側の値と自分の変更内容が通知されます。詳細は [同期・競合解決・アーカイブ](../concepts/sync-and-conflicts.md#concurrent-edits-3-way-merge--409-conflicts) を参照してください。
:::

## チケットをリンクする {#linking-tickets}

**Overview** タブ内の **Linked Tickets** セクションで操作します。

1. **Link Type**（`Caused By`、`Resolved By`、`Included In`、`Duplicates`、`Related To`）を選択します。
2. **Filter Target** でアクティブチケットをキーやタイトルで絞り込み、**Target Ticket** を選択します。
3. **Add Link** をクリックします。

既存のリンクには方向バッジ、リレーション種別、クリックで開ける相手チケットキー、最新のステータスバッジが表示されます。リンクを削除するには **Remove** をクリックします。

## コメントを投稿・編集する {#posting-and-editing-comments}

**Overview** タブ内の **Comments** セクションで操作します。

1. **Visibility** を選択します。
   - **Public** — オペレーターおよび Requester Portal のリクエスター双方に表示されます。
   - **Internal** — オペレーター専用。Requester Portal には一切返されません。
2. 本文を入力して **Post Comment** をクリックします。

自分が投稿したコメントは **Edit** で本文を編集できます（編集済みコメントには `(edited)` が表示されます）。コメントの公開範囲（`Public` / `Internal`）は投稿後に変更できません。

## ファイルを添付する {#attaching-files}

管理者が添付ファイル用ストレージを設定している場合、チケットやコメントにスクリーンショット、エラーログ、手順書などの証跡ファイルを添付できます。設定されていない場合、添付操作は表示されません。

- **チケットへの添付**: **Description** の下で添付ファイルの公開範囲（既定は **Internal**、または **Public**）を選び、**Attach files** をクリックするか、点線の枠内にファイルをドロップするか、説明欄にスクリーンショットを貼り付けます（`Ctrl+V` / `Cmd+V`）。ファイルはすぐにアップロードされます。
- **コメントへの添付**: 新規コメントのフォームで **Attach files** をクリックするか、ファイルをドロップするか、コメント欄にスクリーンショットを貼り付けます。ファイルは **Files to attach** に一覧表示され（**×** で取り除けます）、**Post Comment** をクリックしたときにコメントと同じ公開範囲でアップロードされます。
- 各添付ファイルにはファイル名、サイズ、**Public** / **Internal** バッジが表示されます。画像ファイル（PNG、JPEG、GIF、WebP）はサムネイルで表示され、クリックすると拡大プレビューを開きます。ダウンロードアイコンでファイルを保存できます。
- **Public** の添付ファイルは Requester Portal の依頼者にも表示されますが、**Internal** の添付ファイルは表示されません。公開範囲はアップロード後に変更できません。
- ゴミ箱アイコンをクリックして確認すると、添付ファイルを完全に削除します。
- アップロードと削除は、チケットの監査履歴に **Attachment Added** / **Attachment Removed** として記録されます。
- 上限サイズ（既定 25 MB）を超えるファイルや、HTML、SVG、JavaScript、実行ファイルなどのアクティブコンテンツは受け付けません。

## 監査履歴を確認する {#inspecting-audit-history}

Ticket Detail 画面（[アーカイブ検索](archive-search.md) の読み取り専用プレビューを含む）の **Audit History** タブに切り替えると、PostgreSQL からオンデマンドで取得した変更履歴を確認できます。

- **読みやすい差分表示**: 各エントリには整形された操作バッジ、実行ユーザー、タイムスタンプ、および項目単位の `before → after` 差分が表示されます。項目名には現在のチケットスキーマのラベルが適用され、ステータス・優先度の表示名や、参照ユーザー（無効化済みアカウントを含む）・リンク先チケット（アーカイブ済みを含む）も表示名やチケットキーへ自動解決されます。
- **絞り込みと並び替え**: **Action** ドロップダウンでの操作種別フィルタ、**Field** 入力での変更項目フィルタ（例: `status`、`assignee_id`、`details.severity`）、**Order**（**Newest first** / **Oldest first**）の切り替え、**Refresh** による再読み込み、**Reset** による条件初期化が可能です。
- **段階的な読み込み**: 履歴は 20 件ずつ読み込まれ、末尾の **Load more** をクリックして続きの履歴を追加表示できます。
- 監査履歴は追記専用であり、改変や削除は行われません。
