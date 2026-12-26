---
title: 管理機能
description: ユーザー・ロール・パスワード・ユーザーグループ・チケットキュー、実行時のカスタムチケット項目、およびメール通知設定・配信キューの管理。
---

# 管理機能

管理者（`admin` ロール）は、Operator Workbench 左サイドバーの **Administration** 配下にある **Users**、**User Groups**、**Queues**、**Ticket Fields**、**Notifications & Integrations** の 5 つの管理画面を利用できます。

## ユーザー管理 {#user-management}

**Administration → Users**（`USR`）から、3 つのロールすべてのアカウントを作成・管理できます。

### 絞り込み・ソートと一覧表示 {#filtering-sorting-and-browsing}

- 上部検索バーで表示名またはメールアドレスを検索し、**Reset filters** で検索・列フィルタ・ソート条件を一括クリア、**Columns** で表示列を切り替えられます。
- 各列ヘッダーをクリックしてサーバー側ソート（**Display Name**、**Email**、**Role**、**Status**、**Created**、**Updated**）や列ごとのフィルタ（**Display Name**・**Email** のテキスト絞り込み、**Role**・**Status** のドロップダウン）を設定できます。各行では表示名の横にそのユーザーの現在のアバターが表示されます。
- ヘッダー右端のドラッグで列幅を調整でき、省略表示されたセルはホバーまたはフォーカス時にツールチップで全文を確認できます。
- 結果は 1 ページ 25 件でページネーション表示されます。

### ユーザーの作成・編集・無効化 {#creating-editing-and-deactivating-users}

- **New User**: **Display Name**（1〜200 文字）、**Email**（一意・小文字正規化）、**Role**、**Avatar Style**（**Kinet Emblem** または **Kinetic Critter**、ライブプレビュー付き）、**Initial Password**（8 文字以上、UTF-8 で 8〜1024 バイト）を入力します。一致するメールアドレスのシャドウリクエスターチケットがあれば自動紐づけされます。
- **Edit**: 表示名、メールアドレス（一致するシャドウチケットを自動紐づけ）、ロール、または **Avatar Style**（ライブプレビュー付き。アバタースタイルのみの変更ではサインアウトされません）を更新します。
- **Deactivate / Activate**: 過去のチケット参照を保持したままサインインを無効化・再有効化します。
- **Reset Password**: ユーザーのパスワードを新しい Argon2id ハッシュで置き換えます。

### 組み込みの安全制御 {#built-in-safety-controls}

- **最後の管理者ロックアウト防止**: 最後に残った有効な `admin` ユーザーの無効化やロール降格は拒否され、管理者がゼロになる事態を防ぎます。
- **即時セッション失効**: ユーザーの無効化、ロール降格、パスワードリセットを実行すると、そのユーザーの有効なリフレッシュトークンがすべて即座に失効します。自分自身のセッションを失効させる操作を行った場合は、即座にサインアウトされます。
- **グループ所属の自動解除**: ユーザーのロールを `requester` に変更すると、そのユーザーはすべてのユーザーグループから外れます。

## ユーザーグループ {#user-groups}

**Administration → User Groups**（`GRP`）では、オペレーターを「Infrastructure」や「Service Desk」などのグループにまとめられます。オペレーターはチケットを個人の担当者に加えて、または個人の代わりにグループへ割り当てられます。

- **New Group**: **Name**（1〜200 文字）、一意の **Slug**（英小文字・数字・単独のハイフン、64 文字まで）、任意の **Description** を入力します。
- **Edit**: グループの名前、スラッグ、説明を変更します。
- **Add member / 削除**: メンバーにできるのは `operator` と `admin` のユーザーだけです。**Add member** で有効なオペレーターまたは管理者を選び、メンバー名の `×` で外します。
- **Deactivate / Activate**: 無効化したグループは、すでに割り当て済みのチケットはそのまま残りますが、新しい割り当て先の選択肢には表示されなくなります。

変更は同期が完了しだい、接続中のすべての Workbench に反映されます。

## キュー {#queues}

**Administration → Queues**（`QUE`）では、チケット一覧のフィルタに名前を付けてキューとして保存できます。有効なキューは、各オペレーターのサイドバーの **Views** に、組み込みの **Assigned to Me**、**My Groups**、**Unassigned** に続いて表示されます。どのキューにもリアルタイムの件数が付きます。

- **New Queue**: **Name**（1〜200 文字）と任意の **Description** を入力し、次を選びます。
  - **Visible to**: **Everyone** か、ユーザーグループ 1 つを選びます。グループを選んだキューは、そのグループのメンバーのサイドバーにだけ表示されます。
  - **Order**: キューはこの数値の小さい順に並び、同じ値なら名前順になります。
  - **Type**、**Status**、**Priority**、**Assignee**、**Group**: キューで絞り込む条件です。**Any** はその条件を使いません。**Unassigned** と **No group** は、担当者やグループが未設定のチケットに一致します。
- **Edit**: 上の設定を変更します。
- **Deactivate / Activate**: 無効化したキューはサイドバーから消えますが、設定は残ります。
- **Delete**: キューを削除します。チケットには影響しません。

変更は同期が完了しだい、接続中のすべての Workbench に反映されます。

## チケット項目のカスタマイズ {#ticket-fields-customization}

**Administration → Ticket Fields**（`FLD`）では、kinet を再起動・再デプロイすることなく、ステータス・優先度・カスタム詳細項目を実行時にカスタマイズできます。

画面には **Fields & Options** タブと **Audit Log** タブ（1 ページ 50 件、全スキーマ変更を記録。**Action**・**Entity Type**・**Actor**・**Timestamp** の列ヘッダーによるソート・フィルタ、列幅リサイズ、オプションの **Entity ID** 列を切り替える **Columns** ピッカーに対応）があります。

### スコープと項目タイプ {#scopes-and-field-kinds}

上部でスコープを選択します。**Global**（**Priority** を含む全種別共通項目）または 6 種類のチケット種別（**Incident**、**Change Request**、**Inquiry**、**Problem**、**Release**、**Request**）から選べます。

**Add Custom Field** をクリックすると、次の 7 種類からカスタム項目を追加できます。

| 項目タイプ | 入力コントロール |
|---|---|
| **Text** | 1 行テキスト入力 |
| **Long Text** | リサイズ可能な複数行テキストエリア |
| **Single Select** | カスタマイズ可能な選択肢ドロップダウン |
| **Multi Select** | 複数選択用のチェックボックスグループ |
| **Number** | 数値入力 |
| **Date / Time** | ISO-8601 タイムスタンプ入力 |
| **Boolean (Yes / No)** | 3 状態セレクト（`Not set`、`Yes`、`No`） |

各カスタム項目には `snake_case` の `field_key`（`^[a-z][a-z0-9_]{0,63}$`、予約済みチケットカラム `id`、`ticket_key`、`status`、`priority` などと重複不可）を指定します。表示ラベル、**Required**（必須）、デフォルト値、プレースホルダー、表示順、および **Requester-visible**（Inquiry/Request で Requester Portal へ公開するか）を設定できます。

### ステータス・優先度・選択肢のカスタマイズ {#customizing-statuses-priorities-and-select-options}

システムの **Priority** 項目および各種別の **Status** 項目を含むすべての `Single Select` / `Multi Select` 項目では、次を操作できます。

- 選択肢の追加、ラベル変更、並び替え、無効化、未使用選択肢の削除。
- システム項目（**Priority** および種別別 **Status**）自体は削除・無効化できませんが、選択肢は組織の運用に合わせて調整できます。
- **Status** 選択肢には動作を制御する 3 つのライフサイクルフラグがあります。
  - **Closed** (`is_closed`): クローズ状態として扱います（`closed_at` を記録し、将来のアーカイブ対象になります）。
  - **Initial** (`is_initial`): チケット種別ごとに有効かつ非クローズの 1 つだけが新規作成時の初期ステータスになります。
  - **Reopen Target** (`is_reopen_target`): チケット種別ごとに有効かつ非クローズの 1 つだけが **Reopen Ticket** 押下時の遷移先になります。

### 非破壊の無効化 {#non-destructive-deactivation}

項目や選択肢を無効化すると新規作成フォームからは隠れますが、既存チケットに保存済みの値は `(Inactive)` 表示付きで保持されるため、過去チケットの閲覧や非破壊編集を維持できます。未使用のカスタム項目や選択肢は完全に削除できます。

スキーマ変更は PowerSync を通じて接続中の全 Operator Workbench ブラウザへ自動同期され、Requester Portal にも次回のスキーマ取得時に反映されます。

## 通知と連携 {#notifications-and-integrations}

**Administration → Notifications & Integrations**（`INT`）から、送信メール（SMTP）通知の設定、テストメール送信、および配信キューの管理を行えます。この画面は `admin` アカウントのみ利用でき、**SMTP Settings** と **Delivery Queue** の 2 つのタブがあります。

### SMTP 設定 {#smtp-settings}

**SMTP Settings** タブ（**Outbound SMTP Relay**）で SMTP サーバー接続を構成します。

- **Enable email notifications**: メール通知のキュー登録と送信を切り替えるマスタースイッチです。無効にしてもアプリ内通知はそのまま動作し、メールのキュー登録と送信のみ停止します。
- **SMTP Host**・**SMTP Port**: リレーサーバーのホスト名または IP アドレスと TCP ポート（`1`〜`65535`、既定値 `587`）。
- **Security**: `STARTTLS`（既定）、`SSL/TLS`、`None` から選択します。
- **SMTP Username**・**SMTP Password**: 任意の SMTP 認証情報です。保存済みパスワードは暗号化されて保管され、ブラウザには返却されません。設定済みの場合は入力欄に `Saved` プレースホルダーが表示され、空欄のまま保存すると既存パスワードが維持されます。認証なしのリレーへ切り替える場合などは **Clear saved password** にチェックを入れて削除します。
- **From Address**・**From Name**: 送信元メールアドレス（有効時は必須）と任意の送信者表示名。
- **`APP_BASE_URL` の案内**: サーバーで `APP_BASE_URL` が未設定の場合、設定されるまで通知メールからチケットへの直接リンクが省略される旨の案内が表示されます。
- **Save Settings**: 入力内容を検証して即座に保存します。有効時は **SMTP Host**・**From Address** に加え、**SMTP Username** を指定している場合はパスワードが必須です。
- **Send Test Email**: **保存済み**の SMTP 設定のみを使用し（未保存の編集内容は反映されません）、サインイン中の管理者自身のメールアドレス宛てに固定のテストメールを送信します。

サーバー側で環境変数（`SMTP_*`）が設定されている場合は起動のたびに再適用されます。優先順位やバリデーションの詳細は [設定リファレンス](../operations/configuration.md#notification-email-smtp) を参照してください。

### 配信キュー {#delivery-queue}

**Delivery Queue** タブでは送信メールの配信状況を確認し、デッドレター（失敗した配信）を操作できます。表示されるのは自分のテナントのメールだけです。

- **ステータス絞り込み**: 件数付きの **All**、**Failed**、**Pending**、**Sending**、**Sent** ボタンをクリックして一覧を絞り込めます。
- **列とフィルタ**: **Status**、**Event Type**、**Recipient**、**Subject**、**Attempts**（`試行回数 / 最大回数`）、**Created / Sent**、**Actions** を表示します。列ヘッダーでソートし、**Event Type** や **Recipient** で絞り込めます。
- **Inspect**: **Delivery Record Details** ダイアログを開き、メタデータ、エラー詳細（発生時）、**Headers & Links**（`Message-ID`、`In-Reply-To`、`References`、**Deep Link**）、およびプレーンテキストの **Message Body** を確認できます。
- **Retry**: **Failed**（デッドレター）の行に表示されます。試行回数をリセットして **Pending** へ戻します。宛先アカウントが削除・無効化されている場合、またはそのイベント・チケットを受信する権限がなくなった場合、内部情報の漏えいを防ぐため再試行は拒否されます。
- **Delete**: **Sent** および **Failed** の行に表示されます。確認ダイアログで確定すると配信レコードを完全に削除します。**Pending** および **Sending** の処理中レコードは削除できません。

イベント種別・スレッド化・リトライ・ユーザー設定の詳細は [通知](./notifications.md#outbound-email-notifications) を参照してください。
