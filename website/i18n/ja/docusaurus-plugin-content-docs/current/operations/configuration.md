---
title: 設定リファレンス
description: kinet-api、シークレット暗号化、送信メール通知、オプションの Decision API 提案、添付ファイルストレージ、Docker Compose、PowerSync の全環境変数と設定項目リファレンス。
---

# 設定リファレンス

このページでは、kinet 全体の環境変数と設定ファイル項目を網羅的にまとめています。

## `kinet-api` コア環境変数 {#kinet-api-core-environment-variables}

| 変数名 | デフォルト | 有効値・制約 | 説明 |
|---|---|---|---|
| `DATABASE_URL` | *(必須)* | 空でない PostgreSQL URI | プライマリ PostgreSQL 17 接続 URL（コネクションプール上限: 20）。 |
| `HOST` | `0.0.0.0` | IP アドレスまたはホスト名 | HTTP バインドアドレス。 |
| `PORT` | `8080` | `0`–`65535` | HTTP リッスンポート。 |
| `JWT_ISSUER` | `kinet-api` | 空でない文字列 | RS256 アクセストークンに付与する `iss` クレーム。 |
| `JWT_ACCESS_TTL_SECS` | `900` | `1`–`900` | アクセストークンの有効期間（秒、最大 15 分）。 |
| `REFRESH_TTL_DAYS` | `30` | `>= 1` | リフレッシュトークンおよび `kinet_refresh` Cookie の有効期間（日）。 |
| `ARCHIVE_AFTER_DAYS` | `90` | `>= 1` | クローズ日時（`closed_at`）から日次ジョブでアーカイブ対象となるまでの日数。 |
| `DB_STATEMENT_TIMEOUT_MS` | `15000` | `0`–`600000` | API の各コネクションプール接続に適用する PostgreSQL の `statement_timeout`（ミリ秒、`0` で無効化）。日次アーカイブジョブは、大量の更新が完了できるよう自身のトランザクション内のみこのタイムアウトを解除します。 |
| `SYNC_MAX_OPS_PER_BATCH` | `500` | `1`–`10000` | 1 回の同期アップロードリクエストで受け付ける CRUD 操作数の上限。 |
| `TENANT_MAX_TICKETS` | `50000` | `>= 1` | 1 テナントあたり保存できるチケット数（アクティブおよびアーカイブ済み合計）の上限。 |
| `TENANT_MAX_COMMENTS_PER_TICKET` | `2000` | `>= 1` | 1 チケットあたり投稿できるコメント数の上限。 |
| `TENANT_MAX_USERS` | `1000` | `>= 1` | 1 テナントあたり作成できるユーザーアカウント数の上限。 |
| `NOTIFICATION_MAX_RECIPIENTS_PER_EVENT` | `200` | `1`–`5000` | 1 回のチケットイベントで通知する受信者数の上限（直接担当者・依頼者・ウォッチャーを優先）。 |
| `NOTIFICATION_RETENTION_DAYS` | `90` | `1`–`3650` | アプリ内通知を日次クリーンアップで自動削除するまでの保持日数。 |
| `COOKIE_SECURE` | `false` | `true` または `false` | `kinet_refresh` Cookie に `Secure` 属性を付与。HTTPS 環境では `true` を指定。 |
| `CORS_ALLOWED_ORIGINS` | *(空 — 無効)* | カンマ区切りのオリジン（ワイルドカード `*` 不可） | 認証付き CORS で許可するオリジン。Compose では `http://localhost:3000,http://localhost:5173` を設定。 |
| `JWT_PRIVATE_KEY_PEM` | *(未設定 — 一時 2048 bit RSA 鍵ペア)* | RSA 2048 bit 以上の PKCS#8 または PKCS#1 PEM（`\n` エスケープ対応） | アクティブな RS256 署名秘密鍵。本番および複数レプリカ構成では必須。 |
| `JWT_PUBLIC_KEY_PEM` | *(未設定 — 秘密鍵から導出)* | SPKI または PKCS#1 PEM | 起動時に `JWT_PRIVATE_KEY_PEM` との整合を検証する任意の公開鍵。 |
| `JWT_SECONDARY_PUBLIC_KEY_PEM` | *(未設定)* | SPKI または PKCS#1 PEM | 無停止鍵ローテーション時に `/.well-known/jwks.json` へ併記する旧公開鍵。 |
| `APP_BASE_URL` | *(未設定)* | `http://` または `https://` のオリジンのみ（パス・クエリ・フラグメント・認証情報不可、末尾の `/` 1 つは除去） | メインの公開アドレス。テナント専用のアドレスはこの[サブドメイン](./deployment.md#tenant-subdomains)になります。メール内のチケット直接リンク（`/ops/tickets/{id}`、`/portal/tickets/{id}`）およびスレッドヘッダーのドメイン生成に使う公開オリジン。不正な値は起動エラーになります。未設定時はリンクを省略して送信します。 |
| `MCP_CLIENT_HOSTS` | `claude.ai` | ホスト名（カンマ区切り） | `/mcp` に[接続](../guides/ai-agents.md#other-clients)できる MCP クライアントを、その OAuth クライアントメタデータ文書を配信するホストで指定します。設定すると初期値は置き換えられます。MCP サーバー自体は `APP_BASE_URL` を設定すると有効になります。 |
| `SIGNUP_ENABLED` | `false` | `true` または `false` | 訪問者が[自分のテナントを作成](../concepts/tenants.md#sign-up)できるようにします。`APP_BASE_URL` と有効な SMTP 設定も必要です。3 つが揃うまで、サインイン画面に入口は表示されません。 |
| `MAX_TENANTS` | *(未設定)* | `1` 以上の整数 | 作成できるテナント数の上限。`default` と無効化したテナントも数えます。上限に達すると、サインアップの入口が消え、スーパー管理者もテナントを追加できなくなります。既存のテナントには影響しません。未設定の場合は無制限です。サインアップを一般公開するときは設定してください。 |
| `SIGNUP_MAX_EMAILS_PER_HOUR` | `60` | `1` 以上の整数 | セルフサービスサインアップの確認メールを環境全体で 1 時間あたりに送信できる上限数。 |
| `SIGNUP_MAX_PER_IP_PER_HOUR` | `10` | `1` 以上の整数 | セルフサービスサインアップの確認メールをクライアント IP アドレスごとに 1 時間あたりに送信できる上限数。 |
| `SIGNUP_MAX_COMPLETED_PER_EMAIL_PER_DAY` | `3` | `1` 以上の整数 | 正規化メールアドレス（ローカル部の `+tag` エイリアスを除去）ごとに 24 時間あたりに完了できるセルフサービスサインアップの上限数。 |
| `RUST_LOG` | `kinet_api=info,tower_http=info` | Tracing フィルタ構文 | 構造化ログの出力レベルを制御。 |

## サインインのレート制限とパスワードハッシュ {#sign-in-rate-limiting}

`kinet-api` は API のメモリ枯渇を防ぐため Argon2id パスワード処理の同時実行数を制限し、アカウント単位およびクライアント IP 単位のサインイン失敗回数を PostgreSQL に記録してブルートフォース攻撃を抑制します。

| 変数名 | デフォルト | 有効値・制約 | 説明 |
|---|---|---|---|
| `PASSWORD_HASH_MAX_CONCURRENT` | `4` | `1`–`32` | `kinet-api` 全体で同時に実行できる Argon2id パスワードハッシュ・検証処理の最大数。 |
| `PASSWORD_HASH_ACQUIRE_TIMEOUT_MS` | `3000` | `100`–`30000` | パスワードハッシュ処理枠の取得待機上限（ミリ秒）。超過時は `Retry-After` ヘッダー付きで HTTP `503` を返却。 |
| `LOGIN_MAX_FAILED_ATTEMPTS` | `5` | `1`–`100` | 一時ロックアウトが発動するまでの、アカウント単位（テナントとメールアドレス）の `LOGIN_ATTEMPT_WINDOW_SECS` 内サインイン失敗回数。サインイン成功時にリセットされます。 |
| `LOGIN_IP_MAX_FAILED_ATTEMPTS` | `20` | `1`–`1000` | 一時ロックアウトが発動するまでの、クライアント IP アドレス単位の `LOGIN_ATTEMPT_WINDOW_SECS` 内サインイン失敗回数。 |
| `LOGIN_ATTEMPT_WINDOW_SECS` | `900` | `60`–`86400` | サインイン失敗回数を集計し、一定時間失敗がなければエスカレーションをリセットするウィンドウ（秒、デフォルト 15 分）。 |
| `LOGIN_LOCKOUT_BASE_SECS` | `60` | `1`–`86400` | 失敗回数がしきい値に達したときの初回ロックアウト時間（秒）。ウィンドウ内の継続的な失敗ごとに `LOGIN_LOCKOUT_MAX_SECS` を上限として倍増します。 |
| `LOGIN_LOCKOUT_MAX_SECS` | `3600` | `LOGIN_LOCKOUT_BASE_SECS`–`86400` | 段階的ロックアウトの最大時間（秒、デフォルト 1 時間）。 |
| `TRUSTED_PROXY_HOPS` | `0` | `0`–`10` | `kinet-api` の前段にある信頼できるリバースプロキシの段数。`0` の場合は `X-Forwarded-For` や `X-Real-IP` を無視し、直接接続元アドレスを使用します。同梱の Nginx の背後では `1`、CDN と Nginx の 2 段構成では `2` を指定することで、クライアントによる偽装ヘッダーを信頼せず右側から実クライアント IP を抽出します。同梱の Compose ファイルでは設定済みです（ローカル環境は `1`、AWS デモは `2`）。 |

## 入力とクエリの上限 {#input-and-query-limits}

共有環境を過大なペイロードや高負荷なクエリから保護するため、`kinet-api` は以下の組み込み上限を適用します。

- **チケット本文**: タイトルは最大 500 文字、説明は最大 50,000 文字、コメントは最大 20,000 文字です。
- **カスタム詳細項目**: 1 行テキスト項目は最大 500 文字、複数行テキストエリア項目は最大 4,000 文字、シリアライズ後の `details` 全体は最大 64 KiB です。
- **一覧クエリ**: `q` フィルタは最大 20 件、`s` ソート項目は最大 10 件、`like` フィルタ文字列は最大 200 文字です。本文を含む一覧エンドポイント（チケット一覧・検索・コメント・監査ログ）は 1 ページあたり最大 100 件に制限され、チケット一覧の応答では説明を先頭 300 文字の抜粋として返します（全文はチケット詳細画面で確認できます）。

## シークレット暗号化 {#secret-encryption}

`kinet-api` は保存されるシークレット（SMTP リレーパスワードやサインアップ CAPTCHA のシークレット / API キーなど）を AES-256-GCM で暗号化して保管します。

| 変数名 | デフォルト | 有効値・制約 | 説明 |
|---|---|---|---|
| `SECRET_ENCRYPTION_KEY` | *(未設定)* | URL-safe base64 エンコードの 32 バイト鍵（43〜44 文字） | プライマリ暗号化鍵。入力ミスが自動生成鍵へフォールバックしないよう、不正な値は即座に起動エラーになります。 |
| `SECRET_KEY_FILE` | `.secret_key` | ファイルパス | `SECRET_ENCRYPTION_KEY` が未設定の場合に使用します。既存ファイルがあれば内容を検証して読み込み（不正な場合は起動エラー）、存在しなければ新しい 32 バイト鍵を生成して書き込みます（Unix では `0600`）。バックアップまたは `SECRET_ENCRYPTION_KEY` 設定を促す警告が出力されます。 |
| `SECRET_ENCRYPTION_KEY_FALLBACKS` | *(未設定)* | カンマ区切りの 32 バイト URL-safe base64 鍵リスト | 鍵ローテーション中に保存済みシークレットを復号する際、プライマリ鍵に続けて順に試す旧鍵。 |

### シークレット暗号化鍵のローテーション {#rotating-the-secret-encryption-key}

1. 新しい 32 バイトの URL-safe base64 鍵を生成します（例: `openssl rand -base64 32 | tr '+/' '-_' | tr -d '='`）。
2. 旧プライマリ鍵を `SECRET_ENCRYPTION_KEY_FALLBACKS` に移し、新しい鍵を `SECRET_ENCRYPTION_KEY` に設定して、すべての `kinet-api` API および `email-worker` コンテナへ同じ値を反映します。
3. サーバー起動時（マイグレーション完了後）、フォールバック鍵で暗号化されていた保存済み SMTP パスワードや CAPTCHA シークレットキーが検出されると、新しいプライマリ鍵で自動的に再暗号化され、ローテーション完了を示す警告ログが出力されます。
4. 再暗号化の完了と全インスタンスへの新鍵反映を確認したら、旧鍵を `SECRET_ENCRYPTION_KEY_FALLBACKS` から削除します。

## 通知メール (SMTP) {#notification-email-smtp}

チケット通知のメール送信は**デフォルトで無効**です。スーパー管理者は **Email Delivery**（[プラットフォーム管理](../guides/platform-administration.md#email-delivery) を参照）から設定できるほか、環境変数でも上書きできます。

| 変数名 | デフォルト | 有効値・制約 | 説明 |
|---|---|---|---|
| `SMTP_ENABLED` | *(未設定 — DB 既定 `false`)* | `true` または `false` | 送信メールのキュー登録・送信を切り替えるマスタースイッチ。他の `SMTP_*` 変数から暗黙的に有効化されることはありません。 |
| `SMTP_HOST` | *(未設定)* | ホスト名または IP アドレス（改行不可） | SMTP リレーホスト。有効時は必須。 |
| `SMTP_PORT` | *(未設定 — DB 既定 `587`)* | `1`–`65535` | SMTP リレーの TCP ポート。 |
| `SMTP_SECURITY` | *(未設定 — DB 既定 `starttls`)* | `none`, `starttls`, `ssl` | 転送セキュリティ方式（`STARTTLS` と `SSL/TLS` は TLS 証明書検証を実施）。 |
| `SMTP_USERNAME` | *(未設定)* | 文字列（改行不可） | 任意の SMTP AUTH ユーザー名。有効時かつ空でない場合は、環境変数または保存済みパスワードが必須。 |
| `SMTP_PASSWORD` | *(未設定)* | シークレット文字列 | 任意の SMTP AUTH パスワード。暗号化して保存され、返却やログ出力は一切されません。 |
| `SMTP_FROM_EMAIL` | *(未設定)* | 有効なメールアドレス | `From` ヘッダーの送信元メールアドレス。有効時は必須。 |
| `SMTP_FROM_NAME` | *(未設定)* | 文字列（改行不可） | 任意の `From` ヘッダー送信者表示名。 |

起動時の上書きルール:

- 上書きは `kinet-api` サーバー起動のたび（マイグレーション後）に再適用されます。`seed-admin`、`seed-operator`、`kinet-api email-worker` では適用されません。
- 明示的に設定され、前後の空白除去後に空でない環境変数だけが適用されます。未設定の変数はデータベース上の既存値（UI での変更を含む）をそのまま保持します。
- いずれかの `SMTP_*` 変数が不正な場合、保存済みパスワードを維持したまま `SMTP_HOST`・`SMTP_PORT`・`SMTP_USERNAME` を変更または `SMTP_SECURITY` を弱めようとして `SMTP_PASSWORD` が指定されていない場合、あるいはマージ後の設定が利用不能（例: 有効状態でホストや送信元アドレスが未設定、ユーザー名ありでパスワードなし）な場合は、**問題のフィールド名のみ**（値は出力しません）を警告ログに記録し、保存済み設定を変更せず起動を継続します。

## サインアップ CAPTCHA {#sign-up-captcha}

セルフサービスサインアップの CAPTCHA 検証は**デフォルトで無効**（`none`）です。スーパー管理者は **Sign-up CAPTCHA**（[プラットフォーム管理](../guides/platform-administration.md#sign-up-captcha) を参照）から設定できるほか、環境変数でも起動時に上書きできます。

| 変数名 | デフォルト | 有効値・制約 | 説明 |
|---|---|---|---|
| `CAPTCHA_PROVIDER` | *(未設定 — DB 既定 `none`)* | `none`, `turnstile`, `hcaptcha`, `recaptcha_enterprise` | 公開サインアップで使用する CAPTCHA プロバイダ（`none` で無効化）。 |
| `CAPTCHA_SITE_KEY` | *(未設定)* | 文字列・最大 512 文字（改行不可） | ブラウザのウィジェットに渡す公開サイトキー。`CAPTCHA_PROVIDER` が `none` 以外のときは必須。 |
| `CAPTCHA_SECRET_KEY` | *(未設定)* | 空白のみ不可・印字可能 ASCII 文字列・最大 4096 文字 | プロバイダのシークレットキー（Turnstile / hCaptcha）または Google Cloud API キー（reCAPTCHA Enterprise）。`SECRET_ENCRYPTION_KEY` で暗号化保管され、返却・ログ出力されません。`CAPTCHA_PROVIDER` が `none` 以外のときは必須。 |
| `CAPTCHA_PROJECT_ID` | *(未設定)* | ASCII 英数字・ハイフン・アンダースコア（最大 256 文字） | Google Cloud プロジェクト ID。`CAPTCHA_PROVIDER=recaptcha_enterprise` のときは必須。 |
| `CAPTCHA_RECAPTCHA_MODE` | *(未設定 — DB 既定 `checkbox`)* | `checkbox` または `score` | `recaptcha_enterprise` 使用時のウィジェット・検証モード。 |
| `CAPTCHA_MIN_SCORE` | *(未設定 — DB 既定 `0.5`)* | `0.0`〜`1.0` の有限小数 | `CAPTCHA_PROVIDER=recaptcha_enterprise` かつ `CAPTCHA_RECAPTCHA_MODE=score` のときに許可する最小スコアしきい値。 |

起動時の上書きルールは `SMTP_*` と同様です。

- 上書きは `kinet-api` サーバー起動のたび（マイグレーション後）に再適用されます。
- 明示的に設定され、前後の空白除去後に空でない環境変数だけが適用されます。未設定の変数はデータベース上の保存値をそのまま保持します。
- いずれかの `CAPTCHA_*` 変数が不正な場合、シークレットキーが保存された状態で新しい `CAPTCHA_SECRET_KEY` を指定せずに別プロバイダを有効化したり `CAPTCHA_PROJECT_ID` を変更したりする場合、あるいはマージ後の設定が不完全な場合は、**問題のフィールド名のみ**（値は出力しません）を警告ログに記録し、保存済み設定を変更せず起動を継続します。

## 送信メールキューワーカー {#outgoing-email-queue-worker}

以下の変数で HA 対応の送信メール配信ワーカーを調整できます。インプロセス実行と専用コンテナ構成の違いは [メール配信ワーカーのプロセス構成](./deployment.md#email-delivery-worker-process-layout) を参照してください。

| 変数名 | デフォルト | 有効値・制約 | 説明 |
|---|---|---|---|
| `EMAIL_WORKER_IN_PROCESS` | `true` | `true` または `false` | `kinet-api` サーバープロセス内でメールワーカーを実行します。専用の `kinet-api email-worker` コンテナを使う場合は `false` を指定します。 |
| `EMAIL_SEND_RATE_PER_SECOND` | `5.0` | `0.05`–`100.0` | SMTP リレーへ渡す 1 秒あたりの最大送信通数。 |
| `EMAIL_QUEUE_BATCH_SIZE` | `20` | `1`–`500` | 1 回のドレイン処理で取得するキュー件数の上限。 |
| `EMAIL_QUEUE_POLL_INTERVAL_SECONDS` | `5.0` | `0.5`–`300.0` | ドレイン処理および待機系フェイルオーバーロック再試行の待機間隔（秒）。 |
| `EMAIL_MAX_ATTEMPTS` | `9` | `1`–`50` | 一時的エラーが **Failed**（デッドレター）へ遷移するまでの試行回数。 |
| `EMAIL_SENT_RETENTION_DAYS` | `30` | `1`–`3650` | **Sent** の配信レコードを自動削除するまでの保持日数。**Failed**（デッドレター）は自動削除されません。 |
| `EMAIL_MAX_PER_TENANT_PER_DAY` | `500` | `1`–`1000000` | 1 テナントあたり直近 24 時間に許可する通知メールおよび確認メールの最大数。 |
| `EMAIL_MAX_PER_RECIPIENT_PER_DAY` | `50` | `1`–`100000` | 同一テナント内で 1 宛先メールアドレスあたり直近 24 時間にキュー登録できる通知メールの最大数。 |
| `EMAIL_MAX_PENDING_PER_TENANT` | `500` | `1`–`1000000` | 1 テナントあたり同時に保持できる **Pending** 状態の通知メール上限。 |

配信ワーカーはテナント間のラウンドロビンで送信待ちメッセージを取得するため、特定のテナントの大量送信によって他テナントのメール配信が遅延することはありません。

## Decision API（任意） {#decision-api-optional}

AI トリアージ提案（Priority、単一選択詳細項目、Suggested Links）は、`DECISION_API_PROVIDER` と `DECISION_API_BASE_URL` の両方が未設定または空の場合、**デフォルトで無効** です。

| 変数名 | デフォルト | 有効値・制約 | 説明 |
|---|---|---|---|
| `DECISION_API_PROVIDER` | URL/モデルから推測（既定 `jev`） | `jev`, `microsoft`, `gemini`（大文字小文字不問） | 既定 URL・パス・モデル・認証ヘッダー・コンテキスト項目名のプリセットを選択。 |
| `DECISION_API_BASE_URL` | `jev`: `https://api.typesafe.ai`、`gemini`: `https://generativelanguage.googleapis.com`、`microsoft`: **必須** | `http://` または `https://` URL | ベース URL または完全なエンドポイント URL。 |
| `DECISION_API_PATH` | `jev`: `/v1/systemone`、`microsoft`: `/providers/microsoft/v1/systemone`、`gemini`: `/v1beta/decisions` | URL パス | ベース URL に結合するエンドポイントパスを上書き。 |
| `DECISION_API_KEY` | *(未設定)* | シークレット文字列 | `DECISION_API_AUTH_HEADER` で送信する API キーまたはトークン（ログでは秘匿）。 |
| `DECISION_API_MODEL` | `jev`: `jev-latest`、`microsoft`: `Decision-1.1`、`gemini`: `gemini-decision-1` | モデル識別子 | 提案リクエストで指定するモデル名。 |
| `DECISION_API_TIMEOUT_MS` | `5000` | `100`–`60000` | 上流 HTTP タイムアウト（ミリ秒）。 |
| `DECISION_API_AUTH_HEADER` | `jev`: `Authorization`、`microsoft`: `api-key`、`gemini`: `x-goog-api-key` | HTTP ヘッダー名 | `DECISION_API_KEY` を送るヘッダー（`Authorization` で接頭辞がない場合は `Bearer ` を自動付与）。 |
| `DECISION_API_CONTEXT_FIELD` | `jev`/`microsoft`: `state`、`gemini`: `input` | `state` または `input` | 評価ペイロードを格納する JSON フィールド名。 |
| `SUGGESTIONS_MAX_PER_TENANT_PER_MINUTE` | `30` | 整数 `1`–`10000` | テナントごとに直近 60 秒間で許可される Decision API 提案評価の上限回数。上限を超えると `Retry-After` ヘッダー付きで HTTP `429 Too Many Requests` が返されます。 |

## 添付ファイルストレージ（任意） {#attachment-storage-optional}

チケットとコメントの添付ファイルは S3 互換オブジェクトストレージ（AWS S3、Cloudflare R2、MinIO など）に保存されます。PostgreSQL に保存してオペレーターのブラウザへ同期するのはファイルのメタデータだけです。`STORAGE_BUCKET` が未設定または空の場合、添付ファイルは**無効**になり、両ワークスペースで添付操作が表示されなくなります。

ファイルのアップロードとダウンロードは常に `kinet-api` を経由します。そのため、バケットを公開したりブラウザから到達可能にしたりする必要はなく、CORS 設定も不要です。

| 変数名 | デフォルト | 有効な値 / 制約 | 説明 |
|---|---|---|---|
| `STORAGE_BUCKET` | *(未設定)* | バケット名 | 添付ファイルを有効にし、使用するバケットを指定します。バケットは事前に作成しておく必要があります。 |
| `STORAGE_ENDPOINT` | *(未設定: AWS S3)* | `http://` または `https://` の URL | S3 互換エンドポイント（例: `https://<account>.r2.cloudflarestorage.com`、`http://minio:9000`）。パススタイルのリクエストを使用します。 |
| `STORAGE_REGION` | `us-east-1` | リージョン名 | バケットのリージョン（Cloudflare R2 では `auto`）。 |
| `STORAGE_ACCESS_KEY_ID` | *(未設定)* | アクセスキー ID | バケットの認証情報。未設定の場合は標準の `AWS_*` 環境変数またはインスタンスロールを使用します。 |
| `STORAGE_SECRET_ACCESS_KEY` | *(未設定)* | シークレット文字列 | `STORAGE_ACCESS_KEY_ID` のシークレット（ログではマスクされます）。 |
| `ATTACHMENT_MAX_BYTES` | `1073741824`（1 GiB） | `1`–`52428800000`（最大 10,000 × 5 MiB パート） | 受け付けるファイルの最大サイズ（バイト）。5 MiB を超えるファイルは 5 MiB チャンクに分割してアップロードされるため、Nginx の `client_max_body_size` を小さく保てます（同梱の `kinet-web` では通常アップロードが `10m`、パートアップロードはリクエストバッファリング無効の `6m`）。AI エージェントは `/api/v1/attachments/upload` へファイル全体を 1 回のリクエストで送るため、kinet の前段にプロキシを置く場合は、このパスでこのサイズまでのリクエストボディを許可してください。 |
| `ATTACHMENT_UPLOAD_CONCURRENCY` | `4` | 整数 `1`–`32` | 同時にメモリ上に保持して処理するアップロードパート数の上限。 |
| `ATTACHMENT_UPLOAD_PER_USER_CONCURRENCY` | `2` | 整数 `1`–`32` | 1 ユーザーが同時に実行できる添付ファイルアップロード数の上限。AI エージェントが送るファイルは、全体の受信が終わるまで、この上限と次のテナント単位の上限で 1 件として数えます。超過したアップロードは空きが出るまで最大 30 秒待機し、それでも空かなければ HTTP `429` を返します。 |
| `ATTACHMENT_UPLOAD_PER_TENANT_CONCURRENCY` | `2` | 整数 `1`–`32` | 1 テナントが同時に実行できる添付ファイルアップロード数の上限。単一テナントによる全体のアップロード枠枯渇を防ぎます。超過したアップロードは空きが出るまで最大 30 秒待機し、それでも空かなければ HTTP `429` を返します。 |
| `ATTACHMENT_UPLOAD_IDLE_TIMEOUT_SECS` | `15` | 整数 `1`–`600` | 添付ファイルアップロード受信中にチャンク間が途切れても許容される最大待機時間（秒）。超過すると HTTP `408` で終了します。 |
| `ATTACHMENT_UPLOAD_TOTAL_TIMEOUT_SECS` | `120` | 整数 `ATTACHMENT_UPLOAD_IDLE_TIMEOUT_SECS`–`3600` | 添付ファイルアップロード本文の受信全体に許容される最大時間（秒）。超過すると HTTP `408` で終了します。 |
| `TENANT_MAX_ATTACHMENT_BYTES` | `5368709120`（5 GiB） | `i64::MAX` 以下の正の整数（`0` または未設定時はデフォルトを使用） | 保存済み添付ファイルと進行中のアップロードセッションの合計に対するテナント単位の容量上限（バイト）。上限を超えるアップロードは HTTP `413` で拒否されます。 |
| `MAX_OPEN_UPLOAD_SESSIONS_PER_USER` | `5` | 整数 `1`–`100` | 1 ユーザーが同時に開ける有効（未期限切れ）なマルチパートアップロードセッション数の上限。超過すると HTTP `429` を返します。 |

認証情報には、対象バケットに対する `s3:PutObject`、`s3:GetObject`、`s3:DeleteObject`、`s3:AbortMultipartUpload` の権限が必要です。HTML、SVG、JavaScript、スクリプト、ショートカット、ディスクイメージ、および実行ファイルは常に拒否されます（末尾のドットや空白による回避も含む）。ファイル名に含まれる Unicode 双方向制御文字は除去され、ダウンロード時には `Content-Disposition`、`X-Content-Type-Options: nosniff`、およびサンドボックス化する `Content-Security-Policy` ヘッダーが付与されます。

:::tip
放棄されたアップロードパートを確実に削除するための多層防御として、バケットに `AbortIncompleteMultipartUpload` ライフサイクルルール（例: 1 日後に未完了のマルチパートアップロードを破棄）を設定することを推奨します。
:::

ダウンロードアイコンをクリックすると、ブラウザは 60 秒間だけ有効なダウンロード用リンクを受け取り、ブラウザ標準のダウンロード機能で開きます。そのため、非常に大きなファイルでも進捗を表示しながらディスクへ直接保存されます。このリンクには `token` クエリパラメーターが含まれるため、リバースプロキシやロードバランサーが URL 全体をログに記録する場合、そのログには短命のダウンロードトークンが残ります。AI エージェントに渡されるアップロードリンク（`/api/v1/attachments/upload`）にも `token` が含まれます。このトークンは 10 分間有効で、エージェントがファイルを送り終えるまでは、ログを読める人がそのユーザーの名前で同じサイズの別のファイルをアップロードできてしまいます。このパスのクエリ文字列をログに残さないか、ログを読める人を制限してください。また、ダウンロードの応答には `X-Accel-Buffering: no` が付与され、Nginx は一時ファイルに溜めずにそのまま中継します。

## Docker Compose 環境変数 {#docker-compose-variables}

| 変数名 | デフォルト | 説明 |
|---|---|---|
| `KINET_WEB_PORT` | `3000` | `kinet-web`（Nginx）に割り当てるループバック（`127.0.0.1`）ホストポート。 |
| `KINET_API_PORT` | `8080` | `kinet-api` に割り当てるループバック（`127.0.0.1`）ホストポート。 |
| `POWERSYNC_PORT` | `8081` | `powersync` に割り当てるループバック（`127.0.0.1`）ホストポート。 |
| `POSTGRES_PORT` | `5432` | プライマリ `postgres` に割り当てるループバック（`127.0.0.1`）ホストポート。 |
| `POSTGRES_PASSWORD` | `kinet` | プライマリ `postgres` のパスワード（`kinet-api` および `powersync` の `PS_REPL_URI` に自動反映）。 |
| `POWERSYNC_STORAGE_PASSWORD` | `powersync` | `postgres-powersync-storage` のパスワード（`powersync` の `PS_STORAGE_URI` に自動反映）。 |
| `KINET_DATABASE_URL` | `postgres://kinet:${POSTGRES_PASSWORD:-kinet}@postgres:5432/kinet` | Compose 内で `kinet-api` に渡す `DATABASE_URL` を上書き。 |
| `PS_REPL_URI` | `postgresql://kinet:${POSTGRES_PASSWORD:-kinet}@postgres:5432/kinet` | `powersync` が読み込むプライマリレプリケーション URI を上書き。 |
| `PS_STORAGE_URI` | `postgresql://powersync:${POWERSYNC_STORAGE_PASSWORD:-powersync}@postgres-powersync-storage:5432/powersync_storage` | `powersync` が読み込むバケットストレージ URI を上書き。 |
| `STORAGE_*`、`ATTACHMENT_*`、`TENANT_MAX_ATTACHMENT_BYTES`、`MAX_OPEN_UPLOAD_SESSIONS_PER_USER` | 同梱の `object-storage` サービス | ローカル環境で別のバケットを使う場合や添付ファイルの上限・クォータを調整する場合に上書き。`STORAGE_BUCKET=`（空）で添付ファイルを無効化。 |
| `APP_BASE_URL` | *(空)* | メール内ディープリンク用に `kinet-api` へ渡す公開オリジン（`infra/aws/docker-compose.yml` では `${APP_URL}` が既定値）。 |
| `MCP_CLIENT_HOSTS` | *(空)* | MCP クライアントの設定として `kinet-api` へ渡します。 |
| `SIGNUP_ENABLED`、`MAX_TENANTS` | *(空)* | セルフサインアップとテナント数の上限の設定として `kinet-api` へ渡します。 |
| `SECRET_ENCRYPTION_KEY`、`SECRET_KEY_FILE`、`SECRET_ENCRYPTION_KEY_FALLBACKS` | *(空)* | シークレット暗号化および鍵ローテーション用に `kinet-api` へ渡す変数。 |
| `SMTP_*` | *(空 — 無効)* | 送信メール（SMTP）設定の起動時上書き（任意）。 |
| `CAPTCHA_*` | *(空 — 無効)* | セルフサービスサインアップ CAPTCHA 検証の起動時上書き（任意）。 |
| `SMTP_RESEND_BRIDGE` | `false`（`infra/aws/`） | `infra/aws/demo.env` で `true` にするとローカルの軽量 Rust サイドカー（`smtp-bridge`）を起動し、IPv6 専用 AWS 環境から `SMTP_PASSWORD` の Resend API キーを使って Resend HTTPS API（`https://api.resend.com/emails`）経由でメール送信できるようにします。`kinet-api` 側の SMTP ホスト・ポート・セキュリティ・ユーザー名・有効フラグも自動で配線されます。 |
| `EMAIL_*` | *(空 — 組み込み既定値)* | 送信メール配信ワーカーの調整パラメータ（任意）。 |

## PowerSync 設定 (`powersync.yaml`) {#powersync-configuration-powersyncyaml}

PowerSync は `POWERSYNC_CONFIG_PATH`（Compose では `/config/powersync.yaml`）から YAML 設定を読み込みます。

| キー | ローカル Compose 値 | 用途 |
|---|---|---|
| `replication.connections[0]` | `!env PS_REPL_URI`（既定 `postgresql://kinet:${POSTGRES_PASSWORD:-kinet}@postgres:5432/kinet`） | プライマリ PostgreSQL 17 論理レプリケーション元。 |
| `storage` | `!env PS_STORAGE_URI`（既定 `postgresql://powersync:${POWERSYNC_STORAGE_PASSWORD:-powersync}@postgres-powersync-storage:5432/powersync_storage`） | PowerSync バケットストレージ用の専用 PostgreSQL DB。 |
| `port` | `8080` | 内部 HTTP / WebSocket リッスンポート。 |
| `sync_config.path` | `/config/sync-rules.yaml` | PowerSync 同期ルールファイルのパス。 |
| `client_auth.jwks_uri` | `http://kinet-api:8080/.well-known/jwks.json` | オペレーターの RS256 トークン検証用 JWKS URL。 |
| `client_auth.audience` | `["kinet-powersync"]` | 必須の JWT `aud` クレーム。 |
| `system.logging.level` | `info` | PowerSync のログレベル。 |
