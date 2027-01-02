---
title: 自動化ルール
description: チケットの作成、変更、コメント、リンクをきっかけに、担当の割り当て、項目の変更、コメントを自動で行うルールの設定方法を説明します。
---

# 自動化ルール

自動化ルールを使うと、新しい Incident を担当チームに割り当てるといった定型作業を kinet に任せられます。ルールには、**いつ**動くか、**どの条件**に合うときか、**何をする**かを設定します。管理者は **Administration → Automation Rules**（`AUT`）でルールを管理します。

## ルールを作成する {#creating-a-rule}

**New Rule** をクリックして次の項目を設定します。

- **Name**: ルールが変更したチケットの履歴に表示されます。リクエスターには表示されません。
- **Description**: ルールの目的（任意）。
- **When**: ルールが動くきっかけ。
- **If all of these match**: [条件](#conditions)。条件がなければ、すべてのチケットが対象です。
- **Then**: [アクション](#actions)。1 つ以上必要です。

チケットで[ルールを試して](#testing)から **Save Rule** をクリックします。ルールは保存した時点から有効です。既存のチケットは、ルールのきっかけになる操作があるまで変わりません。

| When | 動くタイミング |
|---|---|
| **A ticket is created** | Workbench、ポータル、API、アラートからチケットが作成された後 |
| **A ticket is changed** | ステータスを含む、いずれかの項目が変更された後 |
| **The status changes** | ステータスが変わった後（再オープンを含む） |
| **A comment is added** | 公開または内部コメントが追加された後 |
| **A link is added** | 別のチケットへのリンクが追加された後。リンクを追加した側のチケットが対象です |

### 条件 {#conditions}

条件では、チケットの項目を 1 つ以上の値と比べます。すべての条件に合う必要があります。「どれか 1 つ」にしたいときは、1 つの条件で値を複数選ぶか、ルールを分けてください。

| 項目 | 比較方法 |
|---|---|
| **Ticket type**、**Status**、**Priority**、**Assignee**、**Group** | is、is not、is empty、is not empty |
| **Requester email domain**（`example.com` など）、**Title**、**Description** | 上記と contains |
| 独自の[チケット項目](./administration.md#ticket-fields-customization) | 上記と同じ。**contains** は文字列の項目で使えます |
| **Comment author**（**Requester** または **Staff**）、**Comment visibility** | **A comment is added** を選んだときだけ使えます |

大文字と小文字は区別しません。文字列を複数指定するときは 1 行に 1 つずつ入力します。どれか 1 つに合えば一致です。

条件は、ルールが動く時点のチケットの値で判定します。その直前に誰かがチケットを変更した場合は、新しい値を使います。

### アクション {#actions}

- **Add Field Change**: ステータス、優先度、担当者、グループ、独自のチケット項目に値を設定するか、値を消します。1 つのルールの項目変更は、まとめて 1 回で行います。
- **Add Comment**: 項目を変更した後に、内部または公開コメントを追加します。公開コメントはリクエスターにも表示され、投稿者は **Automation** になります。

ルールにも、人の操作と同じ検査が適用されます。たとえば、[承認](./approvals.md)を待っているチケットをルールで先へ進めることはできません。[通知](./notifications.md)も通常どおり届きます。アクションが 1 つでも拒否されると、そのルールは何も変更しません。

## ルールを試す {#testing}

**Test on a ticket** にチケットキーを入力して **Test** をクリックします。どの条件に合うかと、今そのチケットに何をするかが表示されます。チケットは変更されず、通知も届きません。編集した内容は、保存しなくても試せます。

コメントをきっかけにするルールでは、そのチケットの最新のコメントで条件を判定します。

## 順序と連鎖 {#order}

ルールは変更の 1〜2 秒後に、上から順に動きます。順序は矢印ボタンで変えられます。下のルールは、上のルールが変更した後の値を見ます。

ルールによる変更が、別のルールのきっかけになることもあります。ルールが互いを動かし続けないように、人や連携ツールによる 1 回の変更につき、同じルールが同じチケットで動くのは 1 回までです。続けて動くルールは 5 つまでです。

一時的に止めるときは、スイッチでルールを無効にします。ルールはテナントごとに 100 個まで作成できます。

## ルールの動作を確認する {#history}

- **チケット**: ルールが追加したコメントには **Automation** バッジが付きます。[監査履歴](./tickets.md#inspecting-audit-history)にはルール名も表示され、ルールを削除した後も残ります。
- **Recent Runs**: ルールの一覧の下に、過去 90 日間に条件が合ったルールが表示されます。

| Result | 意味 |
|---|---|
| **Applied** | チケットを変更しました |
| **Skipped** | すでに同じ値だったか、同じ変更に対してルールがすでに動いていました |
| **Failed** | アクションが拒否されました。理由は **Details** に表示されます。チケットは変更されていません |

ルールを削除すると、この一覧からもそのルールの記録が消えます。

ルールで使っているステータス、項目、ユーザー、グループを削除または無効化すると、アクションは失敗します。ルールを編集して直してください。直すまでは、ルールを無効にする操作だけができます。

## 設定例 {#recipes}

**VPN の問題をネットワークチームへ回す**

- When: **A ticket is created**
- If: **Ticket type** が `Incident`、**Title** に `vpn` を含む
- Then: **Group** をネットワークチームに設定し、内部コメント `Routed by keyword.` を追加

**重大な Incident の優先度を上げる**

- When: **A ticket is changed**
- If: **Ticket type** が `Incident`、**Severity** が `Sev1`、**Priority** が `Urgent` 以外
- Then: **Priority** を `Urgent` に設定

**リクエスターが返信したら Inquiry の対応を再開する**

- When: **A comment is added**
- If: **Status** が `Answered`、**Comment author** が `Requester`
- Then: **Status** を `In Progress` に設定

**取引先からのチケットを決まった担当者に割り当てる**

- When: **A ticket is created**
- If: **Requester email domain** が `partner.example`
- Then: **Assignee** を設定
