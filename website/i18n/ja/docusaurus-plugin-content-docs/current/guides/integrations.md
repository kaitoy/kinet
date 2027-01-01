---
title: API キーと連携
description: スコープ付きの API キーでスクリプトから kinet のチケットを操作する方法と、Prometheus Alertmanager、Grafana、Datadog などから Incident を起票する方法。
---

# API キーと連携

スクリプトや監視ツールは、サインインの代わりに **API キー**で kinet の REST API を呼び出します。スクリプトには[スコープ付きのキー](#api-keys)を、監視ツールには `Incident` チケットを起票する[アラート連携](#alerts)を使います。どちらも管理者が **Administration → API Keys & Alerts**（`API`）で管理します。

## API キーの管理 {#api-keys}

- **Create Key**: **Name** を入力し、**スコープ**を 1 つ以上選びます。必要なら有効期限の日付も指定します。キーが表示されるのは **1 回だけ**です。kinet にはハッシュしか残らないため、その場でコピーしてください。
- **Rotate**: キーを新しいものに置き換えます。期限が切れる前の更新などに使います。古いキーはすぐに使えなくなります。有効期限も同時に変更できます。すでに期限が切れたキーでは、新しい日付を入力するか **Never expires** を選びます。
- **Revoke**: キーを無効にします。元には戻せません。
- **History** には、キーを作成・ローテーション・失効した人と、アラート連携を変更した人が表示されます。

各キーには、先頭の数文字、有効期限、最後に使われた日時（分単位）が表示されます。Super Admin があなたのアカウントになりすましている間は、キーの作成とローテーションはできません。

キーごとに、キーと同じ名前の**サービスアカウント**が作られます。チケット、コメント、チケットの **History** にはこの名前が表示されます。サービスアカウントでサインインすることも、サービスアカウントにチケットを割り当てたり、承認者に指定したりすることもできません。通知は届かず、ユーザー数の上限にも数えません。

### スコープ {#scopes}

| スコープ | できること |
|---|---|
| `tickets:read` | チケット項目の定義の参照、チケットの検索、チケットとそのコメント・リンク・ウォッチャー・履歴の参照 |
| `tickets:write` | チケットの作成、更新、再オープン、コメントの追加 |
| `alerts:ingest` | アラートの送信。[アラート連携](#alerts)のキーだけが持ち、ほかのスコープとは組み合わせられません |

キーからは、内部メモを含め、[テナント](../concepts/tenants.md)のすべてのチケットが見えます。`tickets:read` は、それらを見せてよいツールにだけ付けてください。`tickets:write` だけのキーでチケットを作成・変更すると、応答に含まれるのはそのチケットの `id`、`ticket_key`、`version` だけです。スコープ外の呼び出しには `403`、存在しないキーや期限切れ・失効済みのキーには `401` を返します。Operator Workbench が使うリアルタイム同期には、API キーでは接続できません。

## API の呼び出し {#rest-api}

キーは Bearer トークンとして送ります。チケットを作成する例です。

```bash
curl https://kinet.example.com/api/v1/tickets \
  -H "Authorization: Bearer $KINET_API_KEY" \
  -H "Content-Type: application/json" \
  -d '{ "ticket_type": "incident", "title": "Nightly backup failed", "priority": "high" }'
```

応答の `data` に、チケットの `id`、`ticket_key`、`version` が入ります。キーに `tickets:read` があれば、ほかの項目も入ります。`requester_id` と `requester_email` を省略すると、サービスアカウントが起票者になります。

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

## アラート連携 {#alerts}

アラート連携を作ると、監視ツールから `Incident` チケットを起票できます。**Administration → API Keys & Alerts** の **Alert Integrations** タブで **Name** を入力し、**Monitoring tool** を選んで **Create** をクリックします。アラートの送信先アドレスと API キーが 1 回だけ表示されます。このキーでできるのはアラートの送信だけです。ローテーションと失効は **API Keys** タブで行います。キーを失効させると連携も終わります。

### アラートが届いたときの動作 {#alert-lifecycle}

| ツールからの通知 | kinet の動作 |
|---|---|
| 新しいアラート | Incident を作成します。起票者は連携になります |
| 同じアラートの繰り返し | 回数を数えます。重大度が変わったときは内部コメントを追加します |
| アラートの解決 | 設定に応じて、内部コメントの追加、ステータスの変更、何もしない、のいずれか |
| 解決したアラートの再発火（Incident が未クローズ） | 内部コメントを追加します |
| Incident がクローズ済みのアラート | 新しい Incident を作成します。クローズ済みのチケットはそのままです |

同じアラートかどうかは、ツールが送る**フィンガープリント**で見分けます。優先度など、人がチケットで変更した内容を上書きすることはありません。Incident には、元のアラートのフィンガープリント、発生回数、ツールへのリンクが表示され、チケットを開いている間も最新の状態に保たれます。

新しい Incident には担当者がいないため、すべてのオペレーターに通知されます。ツールが複数のアラートを 1 通にまとめて送っても、Incident はアラートごとに作成されます。

### 設定 {#alert-settings}

連携の **Edit** をクリックすると、次の設定を変更できます。

- **When an alert is resolved**: **Add an internal comment**（内部コメントを追加、既定）、**Change the status**（指定したステータスに変更）、**Do nothing**（何もしない）から選びます。指定したステータスが後で無効になった場合は、代わりにコメントを追加し、**Recent Alerts** に問題を記録します。
- **Severities**: ツールが送る重大度ごとに、Incident の **Priority** と **Severity** を決めます。大文字と小文字は区別しません。一覧にない重大度では、優先度は既定値、Severity は空になります。

**Affected Service** と **Detected At** も、項目を無効にしていなければ自動で入ります。

### Recent Alerts {#recent-alerts}

**Recent Alerts** には、直近 30 日のアラートの処理結果と、失敗した場合の理由が表示されます。列見出しをクリックすると、**Result** などで並べ替えや絞り込みができます。たとえば、Incident に既定値のない必須のカスタム項目がある場合や、チケット数の上限に達した場合に失敗します。ツールが送った内容は秘密情報を含むことがあるため、保存しません。

### Prometheus Alertmanager {#alertmanager}

Alertmanager だけが読めるファイルにキーを保存し、receiver を追加します。

```yaml
receivers:
  - name: kinet
    webhook_configs:
      - url: https://kinet.example.com/api/v1/integrations/alerts
        send_resolved: true
        http_config:
          authorization:
            credentials_file: /etc/alertmanager/kinet-api-key
```

アノテーションの `summary` と `description`、ラベルの `severity` と `service`（`service` がなければ `job`）を使います。

### Grafana {#grafana}

**Webhook** のコンタクトポイントを追加し、**URL** に送信先アドレスを入力します。オプション設定の **Authentication Header Scheme** は `Bearer` のままにし、**Authentication Header Credentials** にキーを入力します。アノテーションとラベルの扱いは Alertmanager と同じです。

### Datadog {#datadog}

**Webhooks** インテグレーションに webhook を追加し、**URL** に送信先アドレスを入力します。**Payload** は次のとおりです。

```json
{
  "aggreg_key": "$AGGREG_KEY",
  "transition": "$ALERT_TRANSITION",
  "title": "$EVENT_TITLE",
  "message": "$TEXT_ONLY_MSG",
  "priority": "$ALERT_PRIORITY",
  "alert_type": "$ALERT_TYPE",
  "hostname": "$HOSTNAME",
  "tags": "$TAGS",
  "date": "$DATE",
  "link": "$LINK"
}
```

**Custom Headers** は次のとおりです。

```json
{ "Authorization": "Bearer <key>" }
```

そのうえで、モニターのメッセージに `@webhook-<name>` を記載します。重大度にはモニターの優先度（`P1`〜`P5`）を使い、未設定ならアラートの種類を使います。影響を受けるサービスには `service` タグ、なければホスト名が入ります。

### その他のツール {#generic}

Zabbix や自作のスクリプトなど、ほかのツールでは **Generic JSON** を選びます。

```bash
curl https://kinet.example.com/api/v1/integrations/alerts \
  -H "Authorization: Bearer $KINET_API_KEY" \
  -H "Content-Type: application/json" \
  -d '{
    "fingerprint": "db-1/disk-full",
    "status": "firing",
    "title": "Disk full on db-1",
    "description": "/var is at 97 %",
    "severity": "critical",
    "service": "orders-db",
    "detected_at": "2027-01-01T09:00:00Z",
    "url": "https://monitoring.example.com/alerts/42"
  }'
```

必須なのは `fingerprint` と、発火中のアラートの `title` だけです。`status` は `firing`（既定）または `resolved` です。複数のアラートをまとめて送るときは `alerts` 配列に入れます。応答には、アラートごとの処理結果が入ります。

AWS CloudWatch のアラームは SNS 経由で届きますが、SNS はキーを送れません。アラームをこの形式に変換する小さな Lambda 関数を使ってください。
