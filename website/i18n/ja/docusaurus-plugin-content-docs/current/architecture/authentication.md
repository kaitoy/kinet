---
title: 認証と JWKS
description: Argon2id ローカル認証、短命 RS256 JWT、リフレッシュトークンローテーション、無停止鍵ローテーション、OIDC 拡張性。
---

# 認証と JWKS

kinet は標準的な RFC 7517 JWKS エンドポイント（`/.well-known/jwks.json`）で公開する非対称 **RS256** JWT を採用しています。`kinet-api` と PowerSync Service の双方が同じ公開鍵でトークンを検証するため、認証はステートレスに保たれ、ドメイン認可ともクリーンに分離されています。

## トークン構成 {#token-architecture}

| トークン | 保管・送信方式 | 有効期限 | 用途 |
|---|---|---|---|
| **アクセストークン (RS256 JWT)** | ブラウザメモリに保持、`Authorization: Bearer <token>` で送信 | 最大 15 分（`JWT_ACCESS_TTL_SECS`、デフォルト `900`） | API リクエスト（`aud: kinet-api`）と、`operator`・`admin`・`super_admin` セッションに限り PowerSync 同期ストリーム（`aud: kinet-powersync`）を認証。`requester` のトークンには `aud: kinet-api` のみが付与され、PowerSync では拒否される。`sub`、`iss`、`aud`、`exp`、`kinet_role`、`kinet_tenant` およびユーザー単位のトークンバージョン（`tv`）を含む。API リクエストごとにアカウントとテナントが有効であること、ロールとトークンバージョンが一致すること、および `kinet_impersonation` が進行中であることを検証する。 |
| **リフレッシュトークン (不透明)** | `kinet_refresh` `HttpOnly; SameSite=Lax; Path=/api/v1/auth` Cookie（`COOKIE_SECURE=true` 時は `Secure` 付与） | 30 日（`REFRESH_TTL_DAYS`、デフォルト `30`） | リフレッシュごとにローテーション。サーバー側では SHA-256 ハッシュのみを保存。 |
| **MCP トークン (不透明)** | 接続した AI アプリが保持し、`Authorization: Bearer <token>` で `/mcp` に送信 | アクセス: JWT と同じ。リフレッシュ: `REFRESH_TTL_DAYS`（使用のたびに更新） | [AI エージェント](../guides/ai-agents.md)がユーザーとして操作するためのトークン。`/mcp` 専用で、REST API と PowerSync では拒否される。SHA-256 ハッシュのみを保存。 |

ローカルアカウントのパスワードは **Argon2id** でハッシュ化されます。

## ブルートフォース対策とハッシュ同時実行制限 {#brute-force-protection}

オンラインでのパスワード総当たり攻撃からアカウントを保護し、未認証のサインイン集中によるメモリ枯渇を防ぐため、次の保護を備えています。

- **サインイン失敗による段階的ロックアウト**: `kinet-api` はアカウント単位（テナントとメールアドレス）およびクライアント IP 単位でサインイン失敗回数を記録します。しきい値（デフォルトでは 15 分間にアカウント単位 5 回、IP 単位 20 回）に達すると、以降の試行は `Retry-After` ヘッダー付きの HTTP `429 Too Many Requests` で一時的にブロックされます。ウィンドウ内でさらに失敗が続くと、ロックアウト時間は設定上限（デフォルト 1 時間）まで段階的に倍増します。サインインに成功すると、そのアカウントの失敗カウントはクリアされます。自分のパスワードを変更するときに現在のパスワードを間違えた場合も、サインインの失敗として数えます。存在しないアカウントやテナントに対しても同一のロックアウトを適用し、アカウントの有無が推測されないようにしています。
- **Argon2id 同時実行数の制限**: 同時に実行できる Argon2id のハッシュ化・検証処理数を制限しています（デフォルト `4`）。すべての処理枠が待機タイムアウトを超えて使用中の場合、リクエストは `Retry-After` ヘッダー付きの HTTP `503 Service Unavailable` で即座に失敗します。

リバースプロキシや CDN 配下で使用する `TRUSTED_PROXY_HOPS` を含む各調整パラメータについては、[サインインのレート制限とパスワードハッシュ](../operations/configuration.md#sign-in-rate-limiting)を参照してください。

## セルフサインアップ {#sign-up}

[サインアップ](../concepts/tenants.md#sign-up)が有効な場合、送信されたフォームは、メールアドレスが確認されるまで保管されます。フォームにパスワードは含まれません。パスワードを決められるのは確認リンクを開いた人だけなので、他人のアドレスで用意したアカウントに後から入り込むことはできません。確認リンクには、24 時間以内に 1 回だけ使えるランダムなトークンが含まれ、サーバーには SHA-256 ハッシュだけが保存されます。トークンはリンクの `#` より後ろにあり、ブラウザがサーバーへ送信しない部分なので、アクセスログには残りません。サインアップを完了すると、テナントとその管理者が同時に作成され、通常のセッションが始まります。そのブラウザで開いていたセッションは失効し、なりすまし中だった場合はそれも終了します。

## リフレッシュトークンのローテーションと再利用検知 {#refresh-token-rotation--reuse-detection}

セッションのリフレッシュごとに新しいリフレッシュトークンが発行され、旧トークンは失効します。既に失効済みのリフレッシュトークンがリフレッシュまたはサインアウトで再利用された場合（トークン窃取の兆候）、kinet はそのユーザーの有効なリフレッシュトークンと API アクセストークンを **すべて** 即座に失効させ、再サインインを強制します。オフラインなどでサインアウトがサーバーへ届かなかった場合、ブラウザはローカルセッションを破棄して警告を表示し、次回読み込み時にセッションリフレッシュより先にサーバー側サインアウトを自動再試行します。

また、管理者が次の操作を行った場合も、対象ユーザーの有効なリフレッシュトークンと API アクセストークンは即座に失効します。

- ユーザーの無効化
- ユーザーのロール降格
- ユーザーのパスワードリセット
- テナントの無効化（そのテナントのユーザーに対する進行中のなりすましも終了）
- 既存アカウントに対する `seed-*` コマンドの実行

ユーザーが **Profile** ページで自分のパスワードを変更した場合も、そのユーザーのセッションとアクセストークンはすべて失効し、変更に使ったブラウザには新しいセッションが発行されます。変更には現在のパスワードが必要です。なりすまし中の変更は拒否されます。

```mermaid
sequenceDiagram
  participant Browser as ブラウザ
  participant API as kinet-api
  participant PS as PowerSync Service

  Browser->>API: POST /api/v1/auth/login (tenant, email, password)
  API-->>Browser: RS256 アクセストークン + Set-Cookie: kinet_refresh (HttpOnly)
  Browser->>PS: /powersync/ へ接続 (Bearer アクセストークン)
  PS->>API: GET /.well-known/jwks.json (公開鍵をキャッシュ)
  PS-->>Browser: 認可済み同期ストリーム (operator/admin のみ)
```

## MCP クライアント向けの OAuth 2.1 {#mcp-oauth}

kinet は [MCP エンドポイント](../guides/ai-agents.md)のための OAuth 2.1 認可サーバーを兼ねています。`APP_BASE_URL` を設定すると有効になり、その値が発行者（issuer）になります。

- **ディスカバリー**: 認証なしで `/mcp` にアクセスすると、`/.well-known/oauth-protected-resource/mcp`（RFC 9728）を示す `401` が返ります。そこに記載された認可サーバーの情報は `/.well-known/oauth-authorization-server`（RFC 8414）で公開しています。
- **クライアント**は Client ID Metadata Document で自身を識別します。`kinet-api` はこの文書を HTTPS で、リダイレクトをたどらずに、`MCP_CLIENT_HOSTS` のホストからだけ取得します。そのため、これらのホストへの外向き通信が必要です。リダイレクト先は文書の記載と完全に一致しなければなりません。例外はユーザー自身のコンピューターで動くアプリのポート番号だけです。
- **同意**: サインイン中のユーザーが、接続ごとに `/oauth/authorize` で確認します。このページはほかのサイトに埋め込めません。
- **コードとトークン**: `S256` による PKCE が必須です。認可コードは 60 秒以内に 1 回だけ使えます。リフレッシュトークンは使用のたびに交換されます。使用済みのコードが再び使われた場合や、リフレッシュトークンが最初の使用から 30 秒を過ぎて再び使われた場合は、接続全体が終了します。
- **失効**: ユーザーのセッションを失効させる操作は、接続もすべて終了させます。ユーザーは **Profile** ページで接続を個別に解除することもできます。ユーザーの現在のロールと状態はリクエストごとに確認されるため、[上位のロール](../guides/ai-agents.md#role-changes)への変更は、再同意なしで既存の接続にも適用されます。

## 無停止での RS256 鍵ローテーション {#zero-downtime-rs256-key-rotation}

`/.well-known/jwks.json` に公開される各 RSA 鍵ペアには、RFC 7638 サムプリントに基づく決定的な `kid` が付与されます。ユーザーを切断せずに署名鍵をローテーションする手順は次のとおりです。

1. 新しい RSA（2048 bit 以上）PKCS#8 秘密鍵を生成します。
2. `JWT_SECONDARY_PUBLIC_KEY_PEM` に **現在（旧）** の公開鍵を設定します。
3. `JWT_PRIVATE_KEY_PEM` を **新しい** 秘密鍵へ更新します（明示指定している場合は `JWT_PUBLIC_KEY_PEM` も更新）。
4. 更新した `kinet-api` 設定をロールアウトします。この移行期間中、`kinet-api` は新しい鍵で新規トークンに署名しつつ、`/.well-known/jwks.json` に **新旧両方** の公開鍵を公開して両方のトークンを受理します。
5. 旧鍵で署名されたトークンが自然失効するまで、`JWT_ACCESS_TTL_SECS`（最大 15 分）と PowerSync の JWKS キャッシュ間隔以上を待機します。
6. `JWT_SECONDARY_PUBLIC_KEY_PEM` を削除して再度ロールアウトします。

## 外部 OIDC IdP への拡張性 {#external-oidc-extensibility}

kinet の認証境界は、チケット認可や PowerSync 同期ルールを書き換えることなく Keycloak、Okta、Microsoft Entra ID などの外部 OpenID Connect（OIDC）IdP を統合できるよう設計されています。

- データベースには外部 IdP の subject を内部ユーザーへ紐づける `user_identities (provider, subject)` テーブルが既に用意されています。
- PowerSync は標準の `jwks_uri`、`audience`、`kinet_role` クレームのみでクライアントを認証するため、トークン発行元に依存しません。
- 下流のチケット・ポータル・管理権限はローカルパスワード状態ではなく解決済みユーザーロールに基づいて認可されます。
