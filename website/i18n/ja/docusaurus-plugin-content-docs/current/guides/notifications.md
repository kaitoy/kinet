---
title: 通知
description: アプリ内通知、メール送信、メールスレッド化、およびユーザーごとのメール通知設定でチケットの更新を把握する。
---

# 通知

通知機能は、[Operator Workbench](./operator-workbench.md)（`/ops`）と [Requester Portal](./requester-portal.md)（`/portal`）の両方で、自分に関係するチケットの作成・割り当て・コメント・優先度引き上げ・ステータス変更を、アプリ内の通知ベルおよび（管理者が有効化している場合は）送信メールでお知らせします。

## 通知が届く条件 {#when-you-receive-notifications}

アプリ内通知と送信メールは同じ 10 種類のイベントを使用し、ロールとチケットの公開範囲によって厳密にフィルタされます。

### Operator Workbench {#operator-workbench}

`Admin` および `Operator` アカウントは次の 10 種類のイベントを受信できます。

| イベント | イベントキー | 発生する条件 |
|---|---|---|
| **Ticket created** | `ticket_created` | 担当者も割り当てグループも未設定の新規チケットが作成されたとき。作成時に担当者またはグループが設定されている場合は、それぞれの対象者に **Assigned to you** または **Group assigned** が届きます。 |
| **Assigned to you** | `ticket_assigned` | 自分を担当者としてチケットが作成または更新されたとき。 |
| **Group assigned** | `ticket_group_assigned` | 自分が所属するユーザーグループを割り当てグループとしてチケットが作成または更新されたとき。 |
| **Status changed** | `ticket_status_changed` | 自分が担当しているチケット、所属グループに割り当てられているチケット、またはウォッチしているチケットのステータスが変わったとき（オペレーターによる更新、クローズ・アーカイブ済みチケットの再オープン、`Waiting on Requester` から作業を再開するリクエスターの返信、リクエスターによるキャンセルを含みます）。 |
| **Public comment** | `public_comment_added` | 自分が担当しているチケット、所属グループに割り当てられているチケット、またはウォッチしているチケットに公開コメントが追加されたとき。 |
| **Internal note** | `internal_comment_added` | 自分が担当しているチケット、所属グループに割り当てられているチケット、またはウォッチしているチケットに内部メモが追加されたとき。 |
| **Priority escalated** | `priority_escalated` | 自分が担当しているチケット、所属グループに割り当てられているチケット、またはウォッチしているチケットの優先度がより高い緊急度へ引き上げられたとき（例: `Medium` から `High`、`High` から `Urgent`）。 |
| **Approval requested** | `approval_requested` | チケットが自分の[承認](./approvals.md)を待っているとき。 |
| **Approval decided** | `approval_decided` | 自分が担当している、または自分が承認を申請したチケットの承認ステップが承認または却下されたとき。 |
| **Automation alert** | `automation_alert` | [自動化ルール](./automation.md)が、自分または自分のユーザーグループにメッセージを送ったとき。 |

### Requester Portal {#requester-portal}

`Requester` アカウントが受信するのは次の 4 種類のみです。**Approval requested** を除き、対象は自分が起票者または登録済み参加者である `Inquiry` と `Request` チケット**のみ**に制限されます。

| イベント | イベントキー | 発生する条件 |
|---|---|---|
| **Ticket created** | `ticket_created` | 自分の代理として Inquiry または Request が作成されたとき（オペレーターによる起票など）。 |
| **Status changed** | `ticket_status_changed` | 自分が起票した Inquiry または Request、あるいは参加者として共有されたチケットのステータスが変わったとき。 |
| **Public comment** | `public_comment_added` | 自分が起票した、または参加している Inquiry や Request に新しい公開コメントが追加されたとき。 |
| **Approval requested** | `approval_requested` | チケットが自分の[承認](./requester-portal.md#my-approvals)を待っているとき。Change Request と、自分では開けない Request も対象です。 |

:::note Requester Portal の厳格な分離
リクエスター向けの通知とメールには、内部メモ（`internal_comment_added`）、割り当て通知（`ticket_assigned`、`ticket_group_assigned`）、優先度引き上げ（`priority_escalated`）、オペレーター専用チケット種別（`Incident`、`Problem`、`Change Request`、`Release`。Change Request の承認依頼を除く）、オペレーターのグループ名、およびリクエスター非公開のカスタム項目は一切含まれません。
:::

### 重複の統合とプライバシー {#deduplication-and-privacy}

- **自分の操作は通知しない**: 自分自身の操作で自分に通知やメールが届くことはありません。
- **1 回の更新につき 1 件**: 1 回の更新が複数の条件に当てはまる場合（たとえば、自分と自分のグループに割り当てながらステータスも変更した場合）、通知は 1 件、メールも最大 1 通に統合されます。優先順位は次のとおりです。
  1. **Assigned to you**（`ticket_assigned`）
  2. **Group assigned**（`ticket_group_assigned`）
  3. **Ticket created**（`ticket_created`）
  4. **Public comment** / **Internal note**（`public_comment_added` / `internal_comment_added`）
  5. **Priority escalated**（`priority_escalated`）
  6. **Status changed**（`ticket_status_changed`）
- **ユーザーごとの表示**: 通知は厳密にユーザー単位で管理され、自分の通知だけが表示されます。
- **確認済みアカウントのみへ送信**: 送信メールはメールアドレスの確認が完了している有効な登録済み kinet アカウントにのみ送信され、未確認のアドレスや任意のメールアドレスへ送信されることはありません。コマンドラインでシードされたアカウントやセルフサインアップで作成されたアカウントは自動的に確認済みになります。管理者がアカウントを新規作成したりメールアドレスを変更したりした場合、SMTP と `APP_BASE_URL` が設定されていれば確認リンク付きメール（有効期限 24 時間）が送信され、所有者が `/verify-email` で確認を完了するまで通知メールの送信は抑制されます（アプリ内通知はそのまま届きます）。**Profile** ページ（`/ops/profile` または `/portal/profile`）ではメールアドレスに **Verified** または **Unverified** バッジが表示され、確認がまだ完了していない場合（アカウント作成後にメール配信が有効化された場合や、最初の確認リンクの 24 時間の有効期限が切れた場合など）は、**Resend verification email** をクリックして新しい確認リンクを再送できます（再送は 1 分間に 1 回まで）。
- **ロール変更・アカウント無効化・メールアドレス変更**: 管理者が `Admin` または `Operator` アカウントのロールを `Requester` に変更した場合、ワークベンチ専用の通知や Requester Portal 対象外チケットの通知は自動的に削除され、該当する未送信メールもキャンセルされます。アカウントを無効化したりメールアドレスを差し替えたりした場合も、保留中の送信メールはキャンセルされ、無効化済みユーザーや旧メールアドレスへ誤送信されることはありません。

## 送信メール通知 {#outbound-email-notifications}

スーパー管理者が [プラットフォーム管理 → Email Delivery](./platform-administration.md#email-delivery) で SMTP 配信を有効にすると、対象イベントでプレーンテキスト形式のメール通知もキューに登録されます（[メール通知設定](#email-notification-preferences) で無効化しているイベントを除く）。

- **チケットキー付き件名**: すべてのメール件名は `[KEY]` で始まります（例: `[INQ-12] New comment: Password reset`）。メールクライアントでの振り分けや検索が容易です。
- **スレッド化**: 同一チケットに対する後続メールには標準のスレッドヘッダー（`Message-ID`、`In-Reply-To`、`References`）が付与され、メールクライアント上で 1 つのスレッドにまとめられます。
- **ロールに応じたディープリンク**: サーバーで `APP_BASE_URL` が設定されている場合、`Admin`・`Operator` 宛てには `/ops/tickets/{id}`、`Requester` 宛てには `/portal/tickets/{id}`（承認依頼では `/portal/approvals`）への直接リンクが含まれます。リンクからサインインすると、該当ワークスペース内の対象チケットへ直接移動します。`APP_BASE_URL` が未設定の場合、リンクは省略されます。
- **送信レート制御・公平な配信・クォータ・リトライ**: メールは永続的な送信キューを経由し、設定された送信レート（既定: 毎秒 5 通）で、テナント間のラウンドロビンにより公平に配信されるため、1 つのテナントの大量イベントが他テナントの通知を遅延させることはありません。テナントごと・宛先ごとの 1 日あたり送信上限とテナントごとの保留キュー上限により大量送信を防止し、上限に達した場合は超過分のメール送信のみをスキップしてアプリ内通知は継続します。一時的なリレーエラー・タイムアウト・認証エラーは指数バックオフ＋ジッター（15 秒〜最大 1 時間）で既定最大 9 回まで自動再試行されます。恒久的なエラー（無効なアドレスや受信拒否など）や最大試行回数に達したメールは **Delivery Queue** に **Failed**（デッドレター）として保持され、管理者が確認・再試行・削除できます。送信済み（`Sent`）レコードは既定で 30 日間保持されます。
- **有効化時の過去通知の一斉送信を防止**: SMTP 配信が有効なあいだだけメールがキューに登録されるため、後からメール通知を有効にしても過去の更新が一斉送信されることはありません。

サーバー側の SMTP 設定やキュー調整パラメータは [設定リファレンス](../operations/configuration.md#notification-email-smtp) を参照してください。

## メール通知設定 {#email-notification-preferences}

各ユーザーは、自分のロールで許可されているイベントごとにメール通知のオン・オフを切り替えられます。

1. **Profile**（Operator Workbench は `/ops/profile`、Requester Portal は `/portal/profile`）を開くか、[通知履歴](#notification-history) のツールバーから **Email Preferences** をクリックします。
2. **Email Notifications** カードで各イベントのスイッチを切り替えます。
   - `Admin`・`Operator` アカウントには 10 種類すべてのイベントが表示されます。
   - `Requester` アカウントにはポータル対象の 4 種類（`Ticket created`、`Status changed`、`Public comment`、`Approval requested`）だけが表示されます。
3. 変更は即座に保存されます。初期状態では許可された全イベントが**有効**です。

管理者がシステム全体のメール送信を無効にしている場合、その旨の案内が表示されますが、選択した設定は保存され、配信が有効になりしだい適用されます。また、**Profile** 上部で自分のメールアドレスが **Unverified** となっているあいだは通知メールの送信が一時停止されるため、**Resend verification email** で確認リンクを送信して確認を完了してください。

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

- **列構成**: **Title**、**Type**、**Read**（`Yes`/`No`）、**Created**、**Actions** の各列が表示されます。列ヘッダーをクリックしてソートや、ロールに応じたイベント種別での絞り込みを行えます。
- **列表示ピッカー**: **Columns** をクリックして列の表示/非表示を切り替えられます。設定はワークスペースごとに保存されます。
- **ツールバー操作**: **Refresh** で一覧を再読み込みし、**Mark all read** で未読通知をすべて既読にできます。**Email Preferences** で Profile の [メール通知設定](#email-notification-preferences) へ直接移動でき、ページの移動には **Previous** / **Next** を使います。
- **行ごとの操作**:
  - 通知の **Title** をクリックすると該当チケットが開きます（未読の場合はあわせて既読になります）。
  - 未読行の **Mark as read** をクリックすると、通知履歴画面にとどまったまま既読にできます。
  - **Delete notification** をクリックして確認ダイアログで確定すると、通知を完全に削除できます。
