---
title: 通知
description: アプリ内の通知ベルと通知履歴画面で、チケットの割り当てやステータス変更を把握する。
---

# 通知

アプリ内通知は、[Operator Workbench](./operator-workbench.md)（`/ops`）と [Requester Portal](./requester-portal.md)（`/portal`）の両方で、自分に関係するチケットの割り当てやステータス変更を知らせます。

## 通知が届く条件 {#when-you-receive-notifications}

### Operator Workbench {#operator-workbench}

`Admin` および `Operator` アカウントには次の通知が届きます。

| 種別 | 発生する条件 |
|---|---|
| **Assigned to you** | 自分を担当者としてチケットが作成または更新されたとき。 |
| **Group assigned** | 自分が所属するユーザーグループを割り当てグループとしてチケットが作成または更新されたとき。 |
| **Status changed** | 自分が担当しているチケット、所属グループに割り当てられているチケット、またはウォッチしているチケットのステータスが変わったとき（オペレーターによる更新、クローズ・アーカイブ済みチケットの再オープン、`Waiting on Requester` から作業を再開するリクエスターの返信、リクエスターによるキャンセルを含みます）。 |

### Requester Portal {#requester-portal}

`Requester` アカウントには次の通知が届きます。

| 種別 | 発生する条件 |
|---|---|
| **Status changed** | 自分が起票した Inquiry または Request、あるいは参加者として共有されたチケットのステータスが変わったとき。 |

### 重複の統合とプライバシー {#deduplication-and-privacy}

- **自分の操作は通知しない**: 自分自身の操作で自分に通知が届くことはありません。
- **1 回の更新につき 1 件**: 1 回の更新が複数の条件に当てはまる場合（たとえば、自分と自分のグループに割り当てながらステータスも変更した場合）、通知は 1 件に統合されます。優先順位は **Assigned to you**、**Group assigned**、**Status changed** の順です。
- **ユーザーごとの表示**: 通知は厳密にユーザー単位で管理され、自分の通知だけが表示されます。
- **Requester へのロール変更**: 管理者が `Admin` または `Operator` アカウントのロールを `Requester` に変更した場合、ワークベンチの割り当て通知や Requester Portal 対象外チケットの通知は自動的に削除されます。

## 通知ベルと未読ドロップダウン {#notification-bell-and-unread-dropdown}

通知ベルは Operator Workbench と Requester Portal のトップヘッダーに配置されています。

- **未読バッジ**: 未読通知の件数を表示します（99 件を超える場合は `99+`）。
- **自動更新**: ブラウザタブがアクティブなあいだ、約 10 秒ごとに自動で更新されます。バックグラウンドタブでは更新を一時停止し、タブに戻ったときにすぐ再取得します。

ベルをクリックするとドロップダウンが開き、**未読**の通知だけが新しい順に表示されます。

- **チケットを開く**: 通知の行をクリックすると既読になり、該当のチケットが開きます。Operator Workbench ではアクティブなチケットが **Ticket Detail** タブで、アーカイブ済みチケットが [Archive Search](./archive-search.md) で開きます。Requester Portal ではチケット詳細ページが開きます。
- **既読にする**: 行のチェックマークボタン（**Mark as read**）をクリックすると、画面を移動せずにその通知を既読にできます。
- **すべて既読にする**: ドロップダウン上部の **Mark all read** をクリックすると、未読通知をまとめて既読にできます。
- **すべての通知を見る**: ドロップダウン下部の **View all notifications** をクリックすると、[通知履歴](#notification-history) 画面が開きます。

ドロップダウンから通知が削除されることはありません。既読にすると未読一覧からは消えますが、通知履歴には残ります。

## 通知履歴 {#notification-history}

ベルのドロップダウンで **View all notifications** をクリックするか、Operator Workbench サイドバーの **History → `NTF` Notifications** を選択するか、Requester Portal で `/portal/notifications` を開くと、すべての通知履歴を確認できます。

通知履歴画面では、既読・未読を含むすべての通知をソート・フィルタ可能なテーブルで表示します。

- **列構成**: **Title**、**Type**、**Read**（`Yes`/`No`）、**Created**、**Actions** の各列が表示されます。列ヘッダーをクリックしてソートや絞り込みを行えます。
- **列表示ピッカー**: **Columns** をクリックして列の表示/非表示を切り替えられます。設定はワークスペースごとに保存されます。
- **ツールバー操作**: **Refresh** で一覧を再読み込みし、**Mark all read** で未読通知をすべて既読にできます。ページの移動には **Previous** / **Next** を使います。
- **行ごとの操作**:
  - 通知の **Title** をクリックすると該当チケットが開きます（未読の場合はあわせて既読になります）。
  - 未読行の **Mark as read** をクリックすると、通知履歴画面にとどまったまま既読にできます。
  - **Delete notification** をクリックして確認ダイアログで確定すると、通知を完全に削除できます。
