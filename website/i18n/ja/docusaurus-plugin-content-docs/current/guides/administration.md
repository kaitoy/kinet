---
title: 管理機能
description: ユーザー・ロール・パスワード・ユーザーグループ・チケットキュー・承認ポリシー・自動化ルール、実行時のカスタムチケット項目、およびメール配信キューの管理。
---

# 管理機能

管理者（`admin` ロール）は、Operator Workbench 左サイドバーの **Administration** 配下にある **Users**、**Security**、**User Groups**、**Queues**、**Approval Policies**、**Automation Rules**、**Ticket Fields**、**API Keys & Alerts**、**Delivery Queue** の 9 つの管理画面を利用できます。管理できるのは自分の[テナント](../concepts/tenants.md)だけです。テナントそのものとメールサーバーの管理は[プラットフォーム管理](./platform-administration.md)で行います。

## ユーザー管理 {#user-management}

**Administration → Users**（`USR`）から、3 つのロールすべてのアカウントを作成・管理できます。

### 絞り込み・ソートと一覧表示 {#filtering-sorting-and-browsing}

- 上部検索バーで表示名またはメールアドレスを検索し、**Reset filters** で検索・列フィルタ・ソート条件を一括クリア、**Columns** で表示列を切り替えられます。
- 各列ヘッダーをクリックしてサーバー側ソート（**Display Name**、**Email**、**Role**、**Status**、**2FA**、**Created**、**Updated**）や列ごとのフィルタ（**Display Name**・**Email** のテキスト絞り込み、**Role**・**Status**・**2FA** のドロップダウン）を設定できます。各行では表示名の横にそのユーザーの現在のアバターが表示されます。
- **2FA** 列には、認証アプリを登録済みのユーザーに **2FA** バッジ、二要素認証が有効またはテナントで必須化されているが未登録のユーザーに **Pending**、それ以外のユーザーに **Off** が表示されます。列フィルタでは **Enrolled** または **Not enrolled** で絞り込めます。
- ヘッダー右端のドラッグで列幅を調整でき、省略表示されたセルはホバーまたはフォーカス時にツールチップで全文を確認できます。
- 結果は 1 ページ 25 件でページネーション表示されます。

### ユーザーの作成・編集・無効化 {#creating-editing-and-deactivating-users}

- **New User**: **Display Name**（1〜200 文字）、**Email**（一意・小文字正規化）、**Role**、**Avatar Style**（**Kinet Emblem** または **Kinetic Critter**、ライブプレビュー付き）、**Initial Password**（12 文字以上、UTF-8 で 12〜1024 バイト）を入力します。一致するメールアドレスのシャドウリクエスターチケットがあれば自動紐づけされます。新規作成したアカウントのメールアドレスは通知メール送信上は未確認状態から始まり、SMTP と `APP_BASE_URL` が設定されている場合は確認リンク（有効期限 24 時間）が送信され、所有者が確認を完了すると通知メールが届くようになります。メール配信が後から有効化された場合やリンクの有効期限が切れた場合でも、ユーザーは自分の **Profile** ページで **Resend verification email** をクリックして新しいリンクを送信できます。
- **Edit**: 表示名、メールアドレス（一致するシャドウチケットを自動紐づけし、メール確認状態をリセットして旧アドレス宛ての未送信メールをキャンセルし、設定済みの場合は新しい確認リンクを送信します）、ロール、**Avatar Style**（ライブプレビュー付き。アバタースタイルのみの変更ではサインアウトされません）、または **Two-factor authentication** を更新します。**Two-factor authentication** をオンにすると次回のサインイン時に認証アプリの登録を求めます。オフにすると登録済み認証アプリを削除し、記憶済みブラウザを無効化します（有効なセッションはサインアウトされません）。テナント全体で MFA が必須化されている間はスイッチがオンに固定されるため、認証アプリを紛失した場合は **Reset 2FA** を使用してください。
- **Reset 2FA**: 認証アプリを登録済みのユーザーに表示されます。ユーザーが認証デバイスを紛失または機種変更した場合に使用します。確認すると登録済み認証アプリと記憶済みブラウザが削除され、そのユーザーの有効なセッションがすべて即座にサインアウトされます（自分自身に対して実行した場合も即座にサインアウトされます）。次回のサインイン時に新しい QR コードのスキャンによる再登録が求められます。
- **Deactivate / Activate**: 過去のチケット参照を保持したままサインインを無効化・再有効化します。
- **Reset Password**: ユーザーのパスワードを新しい Argon2id ハッシュで置き換えます。

### 組み込みの安全制御 {#built-in-safety-controls}

- **最後の管理者ロックアウト防止**: 最後に残った有効な `admin` ユーザーの無効化やロール降格は拒否され、管理者がゼロになる事態を防ぎます。
- **即時セッション失効**: ユーザーの無効化、ロール降格、パスワードリセット、または 2FA のリセットを実行すると、そのユーザーの有効なリフレッシュトークンとセッションがすべて即座に失効します。自分自身のセッションを失効させる操作を行った場合は、即座にサインアウトされます。
- **グループ所属の自動解除**: ユーザーのロールを `requester` に変更すると、そのユーザーはすべてのユーザーグループから外れます。

## セキュリティ {#security}

**Administration → Security**（`SEC`）では、テナント全体のサインインセキュリティポリシーを構成できます。

- **Require multi-factor authentication**: スイッチをオンにして **Save** をクリックすると、テナント内のすべてのメンバーに対して TOTP 二要素認証を必須化できます。現在サインイン中のセッションは維持されます。認証アプリが未登録のメンバーには次回のパスワードサインイン時に登録画面が表示され、必須化されている間はメンバー自身が **Profile** ページで二要素認証を無効化できなくなります。
- **読み取り専用の閲覧**: スーパー管理者がプラットフォーム管理からテナントを読み取り専用で閲覧している間、この設定は編集コントロールなしで表示され、変更できません。

サインイン手順・リプレイ防止・記憶済みブラウザの詳細は[二要素認証（TOTP MFA）](../architecture/authentication.md#two-factor-authentication)を参照してください。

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

## 承認ポリシー {#approval-policies}

**Administration → Approval Policies**（`POL`）では、Change Request と Request が特定のステータスへ進む前に承認を必須にできます。設定項目は[承認](./approvals.md#policies)を参照してください。

## 自動化ルール {#automation-rules}

**Administration → Automation Rules**（`AUT`）では、チケットの割り当て、変更、コメントを自動化できます。きっかけ、条件、アクションの説明と設定例は[自動化ルール](./automation.md)を参照してください。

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

各カスタム項目には `snake_case` の `field_key`（`^[a-z][a-z0-9_]{0,63}$`、予約済みチケットカラム `id`、`ticket_key`、`status`、`priority` などと重複不可）を指定します。表示ラベル、**Required**（必須）、デフォルト値、プレースホルダー、表示順、および **Requester-visible**（Inquiry/Request で Requester Portal へ公開するか。Change Request では[ポータルの承認者](./approvals.md#policies)に表示するか）を設定できます。

各テナントで定義できるチケット項目は組み込み項目を含めて合計 **100** 個まで、単一選択・複数選択項目の選択肢は 1 項目あたり **200** 個までです。デフォルト値は **Text** が 500 文字以内、**Long Text** が 4,000 文字以内、JSON 全体で 4 KiB 以内に制限されています。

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

## API Keys & Alerts {#api-keys}

**Administration → API Keys & Alerts**（`API`）では、スクリプトが kinet を呼び出すためのキーと、監視ツールから Incident を起票するアラート連携を管理します。[API キーと連携](./integrations.md)を参照してください。

## 配信キュー {#delivery-queue}

**Administration → Delivery Queue**（`EML`）では、自分のテナントの送信メールの配信状況を確認し、デッドレター（失敗した配信）を操作できます。メールサーバーの設定は[プラットフォーム管理](./platform-administration.md#email-delivery)で行います。

- **ステータス絞り込み**: 件数付きの **All**、**Failed**、**Pending**、**Sending**、**Sent** ボタンをクリックして一覧を絞り込めます。
- **列とフィルタ**: **Status**、**Event Type**、**Recipient**、**Subject**、**Attempts**（`試行回数 / 最大回数`）、**Created / Sent**、**Actions** を表示します。列ヘッダーでソートし、**Event Type** や **Recipient** で絞り込めます。
- **Inspect**: **Delivery Record Details** ダイアログを開き、メタデータ、エラー詳細（発生時）、**Headers & Links**（`Message-ID`、`In-Reply-To`、`References`、**Deep Link**）、およびプレーンテキストの **Message Body** を確認できます。
- **Retry**: **Failed**（デッドレター）の行に表示されます。試行回数をリセットして **Pending** へ戻します。宛先アカウントが削除・無効化されている場合、メールアドレスが未確認または差し替え済みの場合、あるいはそのイベント・チケットを受信する権限がなくなった場合、内部情報の漏えいを防ぐため再試行は拒否されます。
- **Delete**: **Sent** および **Failed** の行に表示されます。確認ダイアログで確定すると配信レコードを完全に削除します。**Pending** および **Sending** の処理中レコードは削除できません。

イベント種別・スレッド化・リトライ・ユーザー設定の詳細は [通知](./notifications.md#outbound-email-notifications) を参照してください。
