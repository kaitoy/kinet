---
title: 初期セットアップとシード
description: CLI による管理者・オペレーター・スーパー管理者アカウントの作成、サインイン、セルフサービスサインアップの設定方法。
---

# 初期セットアップとシード

kinet にはハードコードされたユーザー認証情報が一切含まれていません。データベースと API サーバーを起動した後、コマンドラインから少なくとも 1 名の管理者アカウントを作成し、残りのアカウントは Operator Workbench から管理します。

## 管理者アカウントを作成する {#seeding-an-administrator}

`kinet-api` コンテナで `seed-admin` サブコマンドを実行します。

```bash
docker compose exec kinet-api kinet-api seed-admin \
  --email admin@kinet.local \
  --name "Kinet Admin" \
  --password "change-me-local-pw"
```

### `seed-admin` の動作 {#what-seed-admin-does}

1. ユーザーレコードを変更する前に、未適用のデータベースマイグレーションを自動実行します。
2. 正規化（小文字化・前後空白除去）したメールアドレスと Argon2id ハッシュ化パスワードで、有効な `admin` アカウントを [`default` テナント](../concepts/tenants.md#default-tenant)に作成します。
3. 同一メールアドレスのアカウントが既に存在する場合は、表示名・ロール・有効状態・パスワードを冪等に更新します。
4. そのメールアドレスで作成済みのシャドウリクエスターチケットがあれば自動的に紐づけます（[ロールと権限](../concepts/roles-and-permissions.md#shadow-requester-linking) を参照）。

## 非管理者のオペレーターを作成する {#seeding-a-non-admin-operator}

管理者権限を持たないオペレーターアカウントを CLI から直接作成する場合は `seed-operator` を使用します。

```bash
docker compose exec kinet-api kinet-api seed-operator \
  --email operator@kinet.local \
  --name "On-Call Operator" \
  --password "change-me-operator-pw"
```

## スーパー管理者の作成 {#seeding-a-super-admin}

テナントを追加したり、送信メールを画面から設定したりするには、プラットフォーム全体を管理するアカウントを作成します。

```bash
docker compose exec kinet-api kinet-api seed-super-admin \
  --email root@kinet.local \
  --name "Platform Admin" \
  --password "change-me-root-pw"
```

このアカウントはどのテナントにも所属しません。サインイン時は **Tenant** を空欄のままにします。詳しくは[プラットフォーム管理](../guides/platform-administration.md)を参照してください。

パスワードを再設定するには、同じメールアドレスと新しいパスワードでコマンドをもう一度実行します。このとき、そのアカウントの既存のセッションもすべて終了します。

3 つのコマンドはいずれも `--flag value` と `--flag=value` の両方の書式に対応しています。

## アカウントのバリデーション要件 {#account-validation-rules}

| 項目 | 要件 |
|---|---|
| `--email` | 有効なメールアドレス（小文字に正規化されます）。 |
| `--name` | 空でない表示名（1〜200 文字）。 |
| `--password` | 12 文字以上、UTF-8 で 12〜1024 バイト。 |

## 追加ユーザーのプロビジョニング {#provisioning-additional-users}

最初の管理者でサインインした後は、次の方法でユーザーを追加できます。

- Operator Workbench 左サイドバーの **Administration → Users** を開き、`Admin`、`Operator`、`Requester` アカウントの作成、ロール変更、無効化、パスワードリセットを行います。詳細は [管理機能](../guides/administration.md#user-management) を参照してください。
- 自動プロビジョニングスクリプトからは、管理者権限で `/api/v1/users` REST エンドポイント（`GET`、`POST`、`PATCH /api/v1/users/{id}`、`POST /api/v1/users/{id}/reset-password`）を呼び出すこともできます。

## 組織によるサインアップを受け付ける {#sign-up}

テナントを 1 つずつ追加する代わりに、訪問者自身に作成してもらうには、次のように設定します。

1. `APP_BASE_URL` にメインの公開アドレス、`SIGNUP_ENABLED` に `true` を設定します。一般公開する環境では `MAX_TENANTS` で上限も設定します。設定後、`kinet-api` を再起動します。
2. 確認リンクを届けるため、[送信メールを設定](../guides/platform-administration.md#email-delivery)します。
3. *(一般公開する環境で推奨)* 確認メール送信前に自動ボットの申請を遮断するため、[サインアップ CAPTCHA](../guides/platform-administration.md#sign-up-captcha)（Cloudflare Turnstile・hCaptcha・Google Cloud reCAPTCHA Enterprise）を有効にします。

kinet にはサインアップのレート制限が組み込まれています。確認メールは正規化メールアドレス（`+tag` プラスエイリアスを除去）ごとに 1 分に 1 通まで、サインアップ完了は正規化メールアドレスごとに 24 時間の上限（`SIGNUP_MAX_COMPLETED_PER_EMAIL_PER_DAY`、既定 `3`）まで、リクエスト数はクライアント IP ごとに 1 時間の上限（`SIGNUP_MAX_PER_IP_PER_HOUR`、既定 `10`）および環境全体で 1 時間の上限（`SIGNUP_MAX_EMAILS_PER_HOUR`、既定 `60`）までに制限されます。未使用の有効なリンクが 10 件に達している場合、新しいリクエストは最も古い未使用リンクを置き換えるため、第三者によるロックアウトを防ぎます。さらに、同梱の `kinet-web` Nginx プロキシも `/api/v1/auth/`（`/api/v1/auth/signup` を含む）に対してクライアント IP ごとのレート制限と同時接続数制限を適用します。CDN や外部ロードバランサーの配下で一般公開する場合は、クライアント IP が正しく引き継がれるよう[リバースプロキシのレート・接続数・ボディサイズ制限](../operations/deployment.md#proxy-limits)を確認し、多層防御として前段 WAF でも制限を重ねてください。訪問者側の手順は[サインアップでテナントを作成する](../concepts/tenants.md#sign-up)を参照してください。
