---
title: AI エージェント (MCP)
description: Claude Code や Claude などの MCP クライアントを kinet に接続し、自分の権限でチケットの検索・作成・更新・リンク・コメントや添付ファイルの操作、通知への対応を任せる方法。
---

# AI エージェント (MCP)

kinet には [Model Context Protocol](https://modelcontextprotocol.io/)（MCP）サーバーが組み込まれています。Claude Code や Claude などの AI アプリを接続すると、アプリは **あなたとして** チケットを操作します。見える範囲もできる操作もあなたのロールと同じで、変更はチケットの **History** にあなたの名前で残ります。変更は開いているすべての Operator Workbench にすぐ反映され、通知も通常どおり送られます。

MCP サーバーのアドレスは、kinet のメインアドレスの末尾に `/mcp` を付けたものです（例: `https://kinet.example.com/mcp`）。全テナント共通で、どのテナントで動くかはサインインしたアカウントで決まります。

:::note
MCP サーバーは、サーバーに [`APP_BASE_URL`](../operations/configuration.md) が設定されていると有効になります。テナントごとのサブドメインではなく、そこに設定されたアドレスをそのまま入力してください。
:::

## Claude Code を接続する {#claude-code}

1. サーバーを追加します。

   ```bash
   claude mcp add --transport http kinet https://kinet.example.com/mcp
   ```

2. Claude Code で `/mcp` を実行し、**kinet** を選んで認証します。ブラウザで kinet が開きます。
3. 必要ならサインインし、表示されたアカウントとテナントを確認して **Allow** をクリックします。

## Web 版の Claude を接続する {#claude-web}

1. Claude のコネクタ設定を開き、カスタムコネクタを追加します。
2. URL に `https://kinet.example.com/mcp` を入力して接続します。
3. 必要なら kinet にサインインし、表示されたアカウントとテナントを確認して **Allow** をクリックします。

Web 版の Claude は Anthropic のサーバーから kinet に接続するため、インターネットから HTTPS で到達できる必要があります。Claude Code は手元のコンピューターから接続するので、社内ネットワークの kinet でも使えます。

## エージェントができること {#tools}

| ツール | オペレーター・管理者 | リクエスター |
|---|---|---|
| `get_current_user` | アプリが使っているアカウント | 同じ |
| `get_ticket_schema` | 組織のステータス、優先度、カスタムフィールド | ポータルに表示されるフィールドのみ |
| `search_tickets` | アーカイブ済みを含む全チケット | 自分のチケットと共有されたチケット |
| `get_ticket` | チケットと、最新 50 件ずつのコメント・リンク・添付ファイル。求めに応じて履歴も | チケットと、最新 50 件ずつの公開コメント・公開添付ファイル |
| `read_attachment` | すべての添付ファイルの内容 | 公開添付ファイルの内容 |
| `find_assignees` | チケットを割り当てられるユーザーとグループ（1 回の検索でそれぞれ最大 50 件） | — |
| `create_ticket` | すべてのチケット種別。自分用にも、ほかのリクエスター用にも作成可能 | `Inquiry` と `Request` |
| `update_ticket` | タイトル、説明、ステータス、優先度、割り当て、カスタムフィールド | — |
| `add_comment` | 公開コメントと内部メモ | オープンなチケットへの公開コメント |
| `upload_attachment` | チケットやコメントへの公開ファイルと内部ファイル | オープンなチケットへの公開ファイル |
| `add_link`, `remove_link` | チケット間のリンク | — |
| `list_notifications`, `mark_notifications_read` | 自分宛ての[通知](./notifications.md) | 同じ |

必須フィールド、チケット数の上限、[承認](./approvals.md)など、Web アプリの規則はそのまま適用されます。エージェントがチケットを読んだ後にほかの人が同じフィールドを変更していた場合、更新は拒否され、現在の値がエージェントに伝えられます。

### 添付ファイル {#attachments}

添付ファイルのツールを使うには、[添付ファイルストレージ](../operations/configuration.md#attachment-storage-optional)の設定が必要です。ファイルの種類、サイズ、保存容量の制限は Web アプリと同じです。

- **読み取り**: エージェントは、100 KiB までの UTF-8 テキストファイルの内容と、3 MiB までの PNG、JPEG、GIF、WebP 画像を読み取れます。それ以外のファイルについては、60 秒間有効なダウンロードリンクを受け取ります。
- **アップロード**: 小さなテキストファイルは、エージェントが内容を直接渡します。それ以外のファイルでは、エージェントがアップロードリンクを受け取り、`curl` などでそこへファイルを送ります。そのため、Claude Code のようにコマンドを実行でき、kinet に接続できるエージェントが必要です。

どちらのリンクもサインインなしで使えるため、ほかの人に共有しないでください。アップロードリンクで送れるのは、エージェントが事前に申告した 1 ファイルだけです。アップロードは 10 分以内に始める必要があります。

### ロールが変わったとき {#role-changes}

接続したアプリの権限は、**Allow** をクリックしたときに表示されていたロールではなく、常に **現在の** ロールに従います。管理者があなたのロールをリクエスターからオペレーターなどの上位のロールに変えると、接続済みのアプリもすぐにその権限を持ち、確認画面は再表示されません。その権限を持たせたくないアプリは、接続を解除してください。下位のロールに変わったときは、すべてのアプリの接続が解除されます。

:::caution
チケット、コメント、添付ファイル、通知はほかの人が作成したもので、AI エージェントを誤った操作へ誘導する文章が含まれている可能性があります。変更の前に確認を求めるようアプリを設定し、これから行う操作の内容を確認してください。席を外している間にエージェントを[イベントに反応](#events)させる場合は、特に注意が必要です。
:::

## 通知に反応させる {#events}

エージェントは、あなた宛ての通知を購読し、届いたらすぐに作業を始められます。たとえば、割り当てられたチケットの一次調査や、新しいコメントへの返信の下書きを任せられます。kinet は [MCP Events](https://modelcontextprotocol.io/extensions/events/overview) 拡張のプッシュ配信とポーリング配信に対応しています。Webhook でしかイベントを受け取れないアプリは購読できません。

エージェントに届くのは、ロールとテナントに応じて[あなたに届く通知](./notifications.md#when-you-receive-notifications)と同じものです。あなたやあなたのエージェント自身の操作は、イベントになりません。

### Claude Code で購読する {#events-claude-code}

Claude Code の MCP イベントはベータ版です。[利用条件](https://code.claude.com/docs/en/mcp#mcp-events)を確認してください。

1. `claude mcp add` で [Claude Code を接続](#claude-code)します。claude.ai のコネクタは、まだイベントに対応していません。
2. 環境変数 `CLAUDE_CODE_EXPERIMENTAL_MCP_EVENTS=1` を設定して Claude Code を起動します。
3. 何を購読して何をするかを Claude に伝え、購読を承認します。例:

   > kinet の通知のうち `ticket_assigned` と `public_comment_added` を購読して。届いたらチケットを読み、似たチケットを探して、わかったことを内部メモに書いて。チケットの変更やリクエスターへの返信はしないこと。終わったら通知を既読にして。

購読は、停止するか Claude Code を終了するまで続きます。

### イベントを絞り込む {#event-filters}

イベントは `notification.created` の 1 種類です。引数を指定しなければ、自分宛ての通知がすべて対象になります。

| 引数 | 効果 |
|---|---|
| `notification_types` | 指定した[イベントキー](./notifications.md#when-you-receive-notifications)のみ（例: `["ticket_assigned", "approval_requested"]`） |
| `ticket` | キーまたは UUID で指定した 1 件のチケットのみ。自分が開けるチケットに限ります。 |
| `unread_only` | 配信前に既読になった通知を除く |

### イベントの内容 {#event-payload}

```json
{
  "eventId": "019b7a52-6c1e-7d30-9a51-0f4f3c2b1a10",
  "name": "notification.created",
  "timestamp": "2027-01-01T09:30:00Z",
  "cursor": "…",
  "data": {
    "notification_id": "019b7a52-6c1e-7d30-9a51-0f4f3c2b1a10",
    "notification_type": "ticket_assigned",
    "ticket_id": "019b7a52-5f00-7a11-8c22-3d4e5f607182",
    "ticket_key": "INC-42",
    "actor_id": "019b0000-1111-7222-8333-444455556666",
    "title": "INC-42 assigned to you",
    "body": "VPN is down",
    "payload": { "ticket_key": "INC-42", "ticket_type": "incident", "ticket_title": "VPN is down" },
    "read": false,
    "url": "https://kinet.example.com/ops/tickets/019b7a52-5f00-7a11-8c22-3d4e5f607182",
    "created_at": "2027-01-01T09:30:00Z"
  }
}
```

`payload` には、種類によって変更前後のステータスや優先度、割り当て先のグループも入ります。`body` に入るコメントは先頭の 200 文字までなので、エージェントは作業の前に `get_ticket` でチケットを読む必要があります。

`approval_requested` はあなたの承認が必要なことを知らせますが、エージェントは承認も却下もできません。`url` を開いて自分で判断してください。

### 通知を一度だけ処理する {#event-acknowledgement}

- **接続が切れた後**、アプリは最後に受け取ったイベントの `cursor` から再開し、kinet はその間の通知を送ります。通知の保存期間は 90 日です（`NOTIFICATION_RETENTION_DAYS`）。抜けがあるかもしれないときは `truncated: true` がアプリに伝わります。未読のものは `list_notifications` で確認できます。
- **同じイベントが 2 回届くこと** が、接続が切れた前後にあります。`eventId` は通知の ID で、変わることがないため、アプリは重複を見分けられます。
- **通知の処理を終えたら**、エージェントは `mark_notifications_read` を呼び出す必要があります。既読の状態は Web アプリと共通です。エージェントが既読にした通知は通知ベルの未読数から除かれ、あなたが Web アプリで読んだ通知はエージェントにとっても既読になります。

同時に開けるプッシュ購読は、`kinet-api` の 1 インスタンスにつき、ユーザーごとに 5 本、テナントごとに 50 本です。種類ごとに購読を分けず、1 つの購読に複数の種類を指定してください。

## アプリの接続を解除する {#disconnecting}

**Profile** ページを開きます。**Connected apps** に、あなたとして操作できるアプリがすべて表示されます。**Disconnect** をクリックすると、アクセスはすぐに終了します。ただし、アプリがすでに受け取っているアップロードリンクだけは例外で、作成から最長 10 分の期限が切れるまで、申告済みの 1 ファイルを送れます。自分のパスワードを変更したとき、および管理者がパスワードをリセットしたとき、ロールを下位に変えたとき、アカウントを無効化したときは、すべてのアプリの接続が解除されます。30 日間（`REFRESH_TTL_DAYS`）使われなかったアプリは、プッシュ購読が終了し、接続し直す必要があります。

プラットフォーム管理者はアプリを接続できません。ほかのユーザーになりすましている間も接続できません。

## ほかの MCP クライアントを許可する {#other-clients}

初期設定で接続できるのは、`claude.ai` が公開しているアプリ（Claude と Claude Code）だけです。ほかのアプリを許可するには、サーバーの運用者が、そのアプリの OAuth クライアントメタデータ文書を置いているホストを [`MCP_CLIENT_HOSTS`](../operations/configuration.md) に追加します。アプリは Client ID Metadata Document で自身を識別できる必要があります。動的クライアント登録には対応していません。
