---
title: Requester Portal
description: Requester Portal での問い合わせ・申請の起票、進捗確認、公開コメントによる返信、キャンセル操作。
---

# Requester Portal

**Requester Portal**（`/portal`）は、従業員やエンドユーザーが自分の IT チケットを起票・確認するための、落ち着いて軽量なセルフサービス画面です。Operator Workbench とは厳格に分離されており、WebAssembly も PowerSync コードも一切読み込みません。

## サインイン {#signing-in}

`/login` を開き、`Requester` アカウントでサインインすると、自動的に **My Tickets**（`/portal`）へ移動します。

## 自分のチケットを確認する {#viewing-your-tickets}

**My Tickets** 画面には、自分のアカウントに紐づくすべての **Inquiry**（`INQ-`）および **Request**（`REQ-`）チケットが新しい順で一覧表示されます。各カードには次が表示されます。

- チケットキー（例: `REQ-000042`）
- チケット種別バッジ（`Inquiry` または `Request`）
- 現在のステータスと優先度バッジ
- タイトルと最終更新日

アカウント作成前に IT 部門へ連絡し、オペレーターがあなたのメールアドレスで代理起票していた場合、アカウント作成またはサインインと同時に該当の Inquiry と Request がここへ自動的に表示されます（[シャドウリクエスターの自動紐づけ](../concepts/roles-and-permissions.md#shadow-requester-linking) を参照）。

## 新しい申請・問い合わせを作成する {#submitting-a-new-request-or-inquiry}

1. **New Request / Inquiry**（一覧が空の場合は **Submit Your First Request / Inquiry**）をクリックして `/portal/new` を開きます。
2. **Ticket Type** で **Inquiry**（質問・相談）または **Request**（権限付与・機器手配などの標準申請）を選択します。
3. **Priority** を選び、**Title** と **Description** を入力します。
4. その種別でリクエスター向けに公開されている詳細項目（例: Inquiry の **Category**、Request の **Request Category**・**Target System**・**Requested Due At**）を入力します。
5. **Submit Ticket** をクリックします。

## 更新の確認と返信 {#reading-updates-and-replying}

チケットカードをクリックすると詳細画面（`/portal/tickets/<id>`）が開きます。

- バッジ、タイトル、説明、タイムスタンプ、リクエスター公開の詳細項目、および **Public Comments** のみが表示されます。オペレーターの内部メモはポータルには一切表示されません。
- オープン中のチケットでは、返信欄にメッセージを入力して **Send Reply** をクリックすると公開コメントを投稿できます。
- **ステータスの自動再開**: チケットが `Waiting on Requester` 状態のとき、返信欄には返信により対応が再開される旨の案内が表示され、返信を投稿するとステータスが自動的に `In Progress` へ戻ります。
- クローズ済みチケットは読み取り専用の案内が表示され、新しい返信は投稿できません。

## ファイルを添付する {#attaching-files}

組織で添付ファイルが有効になっている場合、チケット詳細ページに **Attachments** セクションが表示されます。

- オープン中のチケットでは、**Attach files** をクリックするか、点線の枠内にファイルをドロップするか、返信欄にスクリーンショットを貼り付けると（`Ctrl+V` / `Cmd+V`）ファイルをアップロードできます。アップロードしたファイルはサポート担当者と共有されます。
- サポート担当者が共有した添付ファイルも、自分の添付ファイルと同じ一覧に表示されます。画像のサムネイルをクリックするとプレビューを、ダウンロードアイコンをクリックするとファイルを保存できます。
- 大きなファイルでは転送済みサイズと進捗率を示すプログレスバーが表示され、一時的なネットワークエラーは自動的にリトライされます。ページを開いたままアップロードが中断された場合は、**Resume** をクリックして再開するか、**Cancel** をクリックして破棄できます。
- 上限サイズ（既定 1 GB）を超えるファイルや、HTML、SVG、JavaScript、実行ファイルなどのアクティブコンテンツは受け付けません。
- クローズ済みチケットの添付ファイルは引き続きダウンロードできますが、新しいファイルは追加できません。

## チケットをキャンセルする {#cancelling-a-ticket}

チケットが初期ステータス（デフォルトでは `New`）のあいだは、詳細画面に **Cancel Ticket** ボタンが表示されます。**Cancel Ticket** をクリックするとステータスが `Cancelled` となりクローズされます。オペレーターが対応を開始した後のキャンセルは、返信コメントで担当者へ連絡してください。
