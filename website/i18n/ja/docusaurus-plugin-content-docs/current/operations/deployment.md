---
title: デプロイ
description: 本番デプロイのチェックリスト、HTTPS と OPFS の要件、RS256 鍵生成、AWS デプロイリファレンス、ヘルスチェック。
---

# デプロイ

kinet をローカル開発環境から共有環境・本番環境へ展開するには、HTTPS、永続的な RS256 署名鍵、安全なデータベース認証情報、および PostgreSQL 17 論理レプリケーションが必要です。

## 本番環境チェックリスト {#production-readiness-checklist}

`localhost` 以外のユーザーへ kinet を公開する前に、次を確認してください。

1. **`kinet-web` の前段で HTTPS を終端する**:
   - モダンブラウザは、Operator Workbench の WA-SQLite が使用する Origin Private File System（**OPFS**）を **セキュアコンテキスト**（`https://` または `http://localhost`）に限定しています。`localhost` 以外のホスト名で平文 HTTP 配信すると OPFS 永続化が無効になります。
   - `kinet-api` に `COOKIE_SECURE=true` を設定し、`kinet_refresh` Cookie が HTTPS 経由でのみ送信されるようにします。
2. **永続的な RS256 署名鍵を設定する**:
   - 2048 bit 以上の RSA PKCS#8 秘密鍵を生成し、シークレットマネージャー経由で `JWT_PRIVATE_KEY_PEM` に渡します。
   - 本番環境や複数レプリカ環境では開発用の一時鍵ペアを使用せず、すべての `kinet-api` レプリカで同一の `JWT_PRIVATE_KEY_PEM` を共有してください。
3. **デフォルトのデータベースパスワードを置き換える**:
   - `DATABASE_URL` および PowerSync の PostgreSQL 接続文字列を環境固有の強固な認証情報と TLS（対応環境では `sslmode=verify-full`）に変更します。
4. **必要に応じて `CORS_ALLOWED_ORIGINS` を設定する**:
   - 単一オリジン Nginx プロキシ（`kinet-web`）経由で SPA と API を配信する場合、ブラウザ通信は同一オリジンになります。クロスオリジンクライアントを許可する場合のみカンマ区切りで明示的なオリジンを指定してください（認証付きリクエストが有効なためワイルドカード `*` は拒否されます）。
5. **前段プロキシ・CDN でストリーミング設定を維持する**:
   - `/powersync/*` に対してレスポンスバッファリングを無効化し、長時間の HTTP/1.1 ストリーミングと WebSocket アップグレードを許可してください（同梱の Nginx 設定では `proxy_buffering off` および `3600s` タイムアウトを設定済み）。
   - [同梱 Nginx のレート・接続数制限](#proxy-limits)がプロキシ自身ではなく実クライアント単位で機能するよう、信頼できるプロキシ経由でクライアント IP を `X-Forwarded-For` に転送してください。
6. **最初の管理者アカウントを作成する**:
   - 初回デプロイ後に `kinet-api seed-admin` を一度実行し、初期 `admin` アカウントを作成します。

## リバースプロキシのレート・接続数・ボディサイズ制限 {#proxy-limits}

同梱の `kinet-web` Nginx プロキシは、クライアント IP ごとのレート制限と同時接続数制限（超過時は `429 Too Many Requests`）、短いリクエストボディ／ヘッダータイムアウト（`15s`）、およびルート別のリクエストボディサイズ上限を標準で適用します。

| ルート種別 | ボディサイズ上限 | 同時接続数・レート制限（クライアント IP ごと） |
|---|---|---|
| `/api/v1/auth/login` | `64 KB` | 同時接続最大 10、`30 req/min`（バースト `25`） |
| `/api/v1/auth/signup`、`/api/v1/auth/signup/complete` | `64 KB` | 同時接続最大 10、`10 req/min`（バースト `5`） |
| その他の `/api/v1/auth/*` | `64 KB` | 同時接続最大 10、`60 req/min`（バースト `30`） |
| `/api/v1/auth/me/avatar` | `3 MB` | 同時接続最大 32、`30 req/s`（バースト `60`） |
| 単一 POST および分割添付ファイルアップロード | `6 MB` | 同時接続最大 32、`30 req/s`（バースト `60`）、分割パートはバッファリングなしでストリーム転送 |
| 一般の `/api/*` | `2 MB` | 同時接続最大 32、`30 req/s`（バースト `60`） |
| `/powersync/*` 同期ストリーム | `256 KB` | 同時ストリーム最大 16 |

運用上の注意点:

- **信頼できるプロキシヘッダー**: `kinet-web` は、接続元がループバックまたはプライベートネットワーク（`127.0.0.1/32`、`10.0.0.0/8`、`172.16.0.0/12`、`192.168.0.0/16`、`::1/128`、`fc00::/7`）の場合にのみ `X-Forwarded-For` から再帰的に実クライアント IP を解決し、信頼できない直接接続クライアントによるヘッダー偽装を無視します。ローカルプロキシを経由せずパブリック IP 帯から前段プロキシや CDN が接続する場合は、`infra/nginx/default.conf` の `set_real_ip_from` にその CIDR を追加するか、エッジ側（CloudFront WAF など）で同等の制限を適用してください。
- **共有 NAT 環境の調整**: 多数のオペレーターが単一のオフィス NAT IP を共有している場合は、チーム規模に合わせて `/powersync/` の同時接続上限（`powersync_conn`）や `/api/v1/auth/login` のバーストを引き上げてください。
- **Nginx 一時領域の分離**: `kinet-web` と PostgreSQL が同じディスクを共有する単一ノード構成では、バッファリングされたアップロードボディがデータベース領域を圧迫しないよう、`/var/cache/nginx` をサイズ制限付きの `tmpfs`（例: `64m`）にマウントしてください。

## RS256 署名鍵の生成 {#generating-an-rs256-signing-key}

OpenSSL で 2048 bit の PKCS#8 RSA 鍵ペアを生成します。

```bash
openssl genpkey -algorithm RSA -pkeyopt rsa_keygen_bits:2048 -out jwt-private.pem
openssl pkey -in jwt-private.pem -pubout -out jwt-public.pem
```

`jwt-private.pem` の内容を `JWT_PRIVATE_KEY_PEM` に設定します（生の複数行 PEM、または `\n` エスケープ形式のどちらも対応）。起動時の整合性チェックを有効にする場合は `jwt-public.pem` を `JWT_PUBLIC_KEY_PEM` にも指定できます。

運用開始後にアクティブセッションを切断せず鍵を更新する手順は [無停止での RS256 鍵ローテーション](../architecture/authentication.md#zero-downtime-rs256-key-rotation) を参照してください。

## メール配信ワーカーのプロセス構成 {#email-delivery-worker-process-layout}

送信メール通知は、PostgreSQL による自動フェイルオーバーを備えた単一アクティブ送信ワーカーで処理されます。

- **インプロセス既定 (`EMAIL_WORKER_IN_PROCESS=true`)**: デフォルトでは、`kinet-api` サーバープロセス内で HTTP API と同居してメール配信ワーカーが動作します。追加コンテナは不要で、同梱の Docker Compose および AWS リファレンス構成はこの方式を使用します。
- **専用ワーカーコンテナ (`kinet-api email-worker`)**: アウトバウンド通信の分離やワーカーの独立再起動が必要な場合は、`kinet-api` API レプリカで `EMAIL_WORKER_IN_PROCESS=false` を設定し、同じ `DATABASE_URL` とメールキュー設定で `kinet-api email-worker` を別コンテナ・別プロセスとして起動します。なお `kinet-api email-worker` はデータベースマイグレーションや `SMTP_*` の起動時上書きを行わないため、それらは `kinet-api` サーバー側で実行してください。
- **単一アクティブ送信の HA フェイルオーバー**: インプロセス構成・専用ワーカー構成のいずれでも、設定された送信レート（`EMAIL_SEND_RATE_PER_SECOND`）をリレー全体で厳密に守るため、同時に配信キューを処理するアクティブ送信ノードは 1 つだけです。他のレプリカは待機系として動作し、アクティブ送信ノードが停止または DB 接続を失うと、1 ポーリング間隔（`EMAIL_QUEUE_POLL_INTERVAL_SECONDS`、既定 5 秒）以内に自動引き継ぎを行います。レプリカの増設は並列 SMTP スループットではなくフェイルオーバー可用性を高めます。
- **クラッシュ時の安全なリース回収**: 送信処理中にアクティブ送信ノードが異常終了した場合、処理中だった配信は 15 分後にリース期限切れとなり、試行回数を消費せずに自動的に再回収されます。
- **API とワーカー間での暗号化鍵の共有**: すべての `kinet-api` API レプリカと `kinet-api email-worker` コンテナで、保存済み SMTP 認証情報を復号できるよう同一の `SECRET_ENCRYPTION_KEY`（または共有の `SECRET_KEY_FILE`）と、ローテーション中は同じ `SECRET_ENCRYPTION_KEY_FALLBACKS` を設定してください。詳細は [シークレット暗号化](./configuration.md#secret-encryption) および [送信メールキューワーカー](./configuration.md#outgoing-email-queue-worker) を参照してください。

## テナントのサブドメイン {#tenant-subdomains}

どのテナントも `<テナント名>.<APP_BASE_URL のホスト>` で開けます。有効化の設定はありませんが、そのアドレスで kinet に接続できる必要があります。

1. `APP_BASE_URL` にメインのアドレスを設定します（例: `https://kinet.example.com`）。
2. 同じサーバーを指すワイルドカード DNS レコード（`*.kinet.example.com`）を追加します。
3. `kinet.example.com` と `*.kinet.example.com` の両方に対応する TLS 証明書を使います。
4. 前段に独自のリバースプロキシやロードバランサーがある場合は、元の `Host` ヘッダーを `kinet-web` に渡すよう設定します。

`admin`、`api`、`app`、`staging`、`www` は予約名です。この名前のテナントは作成できません。`https://www.kinet.example.com` のような予約名のアドレスでは、メインのアドレスと同じく、サインイン画面でテナント名を入力します。メインのホストの前に付けたそれ以外の名前は、すべてテナント名として扱われます。メインのアドレスの別名には使わないでください。

ローカルで試すときは、`APP_BASE_URL=http://localhost:3000` を設定して `http://default.localhost:3000` を開きます。`APP_BASE_URL` が未設定の場合や IP アドレスの場合、サブドメインは使えません。AWS デプロイ構成（`infra/aws/`）では `infra/aws/demo.env` に `CUSTOM_DOMAIN` を設定すると無料の ACM ワイルドカード証明書でサブドメインを利用できます。未設定時は `*.cloudfront.net` へフォールバックし、テナント名を入力してサインインします。

## AWS デプロイリファレンス (`infra/aws/`) {#aws-deployment-reference-infraaws}

リポジトリの `infra/aws/` には、AWS Free Tier デモや単一ノードクラウド展開向けの完結した CloudFormation と Docker Compose デプロイ構成が含まれています。

- **CloudFront** が OPFS と `COOKIE_SECURE=true` に必要な HTTPS 終端を提供し、`/api/*`、`/.well-known/*`、`/powersync/*` および元の `Host` ヘッダーをキャッシュなしで転送します。既定では `*.cloudfront.net` を使用し、`infra/aws/demo.env` に `CUSTOM_DOMAIN` を設定すると `us-east-1` の無料 ACM ワイルドカード証明書（`<domain>` および `*.<domain>`）を紐付けてテナントごとのサブドメイン（`https://<tenant>.<domain>/login`）でサインインできます。ブラウザは IPv4 と IPv6 のどちらでも接続できます。CloudFront から EC2 への接続は IPv6 のみで、パブリック IPv4 アドレスの料金はかかりません。
- **EC2 Auto Scaling Group + 固定 IPv6 オリジン**（単一 AZ・単一ノード `Desired=1` の Auto Scaling Group、Amazon Linux 2023 + 2 GB スワップ、デフォルトでは `MixedInstancesPolicy`（`price-capacity-optimized`）で `t3.micro` / `t3a.micro` / `t2.micro` の候補から最適なスポットインスタンスを選択し `USE_SPOT=false` でオンデマンド切替可、中断時は別タイプで自動再起動して固定 IPv6 アドレスを持つネットワークインターフェイスのアタッチおよびデプロイ用 S3 バケットからの自動起動・初期データ投入まで完結、SSH ポート非公開・AWS Systems Manager Session Manager で管理）上で Docker Compose により `kinet-web`、`kinet-api`、`powersync`、および省メモリ調整済みの **PostgreSQL 17** コンテナ（論理レプリケーション有効、`kinet` と `powersync_storage` を同居）を稼働させます。
- **Amazon S3** が CloudFormation 管理のプライベート暗号化バケットとして添付ファイル（最大 1 GiB）を保存し、EC2 インスタンスロール経由で認証します（静的アクセスキー不要）。2 日のライフサイクルルール、日次リセット時のクリーンアップ、および `teardown.sh` 実行時の自動空化が含まれます。

インスタンスはパブリック IPv4 アドレスを持たないため、独自の Decision API・ストレージエンドポイント・直接接続する SMTP リレーなど、設定する外部サービスには IPv6 で接続できる必要があります。Resend（SMTP エンドポイントが IPv4 のみ）を使う場合は、`infra/aws/demo.env` に `SMTP_RESEND_BRIDGE=true` を設定すると、ローカルの軽量 Rust サイドカーが起動して IPv6 経由で Resend の HTTPS API へ中継します。

デプロイスクリプトは再現可能なライフサイクルで実行できます（詳細手順は `infra/aws/README.md` を参照）。

1. `infra/aws/demo.env` を設定する。
2. `build-push.sh` で `linux/amd64` イメージをビルド・プッシュする。
3. `deploy.sh` でシークレット、CloudFormation スタック、コンテナを展開する。
4. `seed.sh` でアカウント（および任意のデモデータ）を投入する。
5. `verify.sh` で本番 HTTPS URL に対する E2E 検証を実行する。
6. 終了時は `teardown.sh` ですべてのリソースを削除する。

## ヘルスチェックと監視プローブ {#health-checks-and-monitoring-probes}

ロードバランサーやコンテナオーケストレーターは、`kinet-api` のヘルスエンドポイント（`kinet-web` 経由でもプロキシ）を対象に設定してください。

| エンドポイント | 用途 | 正常応答 |
|---|---|---|
| `GET /healthz` | ライブネスプローブ — HTTP サーバープロセスの応答を確認。 | `200 OK` |
| `GET /readyz` | レディネスプローブ — PostgreSQL 接続の健全性を確認。 | `200 OK` |
| `GET /.well-known/jwks.json` | PowerSync 向けに公開 RS256 鍵が配信されていることを確認。 | `200 OK` |
