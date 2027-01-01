---
title: API キーと連携
description: スコープ付きの API キーを使って、スクリプトや監視ツールから kinet のチケットを参照・作成・更新する方法。
---

# API キーと連携

スクリプトや監視ツールは、サインインの代わりに **API キー**で kinet の REST API を呼び出します。キーは管理者が **Administration → API Keys & Alerts**（`API`）で管理します。

## API キーの管理 {#api-keys}

- **Create Key**: **Name** を入力し、**スコープ**を 1 つ以上選びます。必要なら有効期限の日付も指定します。キーが表示されるのは **1 回だけ**です。kinet にはハッシュしか残らないため、その場でコピーしてください。
- **Rotate**: キーを新しいものに置き換えます。期限が切れる前の更新などに使います。古いキーはすぐに使えなくなります。有効期限も同時に変更できます。
- **Revoke**: キーを無効にします。元には戻せません。
- **History** には、キーを作成・ローテーション・失効した人が表示されます。

各キーには、先頭の数文字、有効期限、最後に使われた日時（分単位）が表示されます。Super Admin があなたのアカウントになりすましている間は、キーの作成とローテーションはできません。

キーごとに、キーと同じ名前の**サービスアカウント**が作られます。チケット、コメント、チケットの **History** にはこの名前が表示されます。サービスアカウントでサインインしたり、チケットを割り当てたりすることはできません。通知は届かず、ユーザー数の上限にも数えません。

### スコープ {#scopes}

| スコープ | できること |
|---|---|
| `tickets:read` | チケット項目の定義の参照、チケットの検索、チケットとそのコメント・リンク・ウォッチャー・履歴の参照 |
| `tickets:write` | チケットの作成、更新、再オープン、コメントの追加 |

キーからは、内部メモを含め、[テナント](../concepts/tenants.md)のすべてのチケットが見えます。`tickets:read` は、それらを見せてよいツールにだけ付けてください。スコープ外の呼び出しには `403`、存在しないキーや期限切れ・失効済みのキーには `401` を返します。Operator Workbench が使うリアルタイム同期には、API キーでは接続できません。

## API の呼び出し {#rest-api}

キーは Bearer トークンとして送ります。チケットを作成する例です。

```bash
curl https://kinet.example.com/api/v1/tickets \
  -H "Authorization: Bearer $KINET_API_KEY" \
  -H "Content-Type: application/json" \
  -d '{ "ticket_type": "incident", "title": "Nightly backup failed", "priority": "high" }'
```

応答の `data` にチケットが入ります。`id`、`ticket_key`、`version` もここにあります。`requester_id` と `requester_email` を省略すると、サービスアカウントが起票者になります。

更新とコメントの追加は次のとおりです。

```bash
curl -X PATCH https://kinet.example.com/api/v1/tickets/$TICKET_ID \
  -H "Authorization: Bearer $KINET_API_KEY" \
  -H "Content-Type: application/json" \
  -d '{ "status": "in_progress", "expected_version": 1 }'

curl https://kinet.example.com/api/v1/tickets/$TICKET_ID/comments \
  -H "Authorization: Bearer $KINET_API_KEY" \
  -H "Content-Type: application/json" \
  -d '{ "body": "Retrying the backup.", "visibility": "internal" }'
```

`expected_version` を付けると、読み取った後に誰かがチケットを変更していた場合、更新は `409` で拒否されます。付けなければ、現在の値を上書きします。必須項目、チケット数の上限、[承認](./approvals.md)、通知は Operator Workbench と同じように働き、変更はすぐに Workbench へ反映されます。

すべてのエンドポイントは、オペレーターと管理者が使える対話型 API リファレンス（`/api-doc`）で確認できます。
