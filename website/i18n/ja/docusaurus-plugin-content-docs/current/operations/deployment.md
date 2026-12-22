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
6. **最初の管理者アカウントを作成する**:
   - 初回デプロイ後に `kinet-api seed-admin` を一度実行し、初期 `admin` アカウントを作成します。

## RS256 署名鍵の生成 {#generating-an-rs256-signing-key}

OpenSSL で 2048 bit の PKCS#8 RSA 鍵ペアを生成します。

```bash
openssl genpkey -algorithm RSA -pkeyopt rsa_keygen_bits:2048 -out jwt-private.pem
openssl pkey -in jwt-private.pem -pubout -out jwt-public.pem
```

`jwt-private.pem` の内容を `JWT_PRIVATE_KEY_PEM` に設定します（生の複数行 PEM、または `\n` エスケープ形式のどちらも対応）。起動時の整合性チェックを有効にする場合は `jwt-public.pem` を `JWT_PUBLIC_KEY_PEM` にも指定できます。

運用開始後にアクティブセッションを切断せず鍵を更新する手順は [無停止での RS256 鍵ローテーション](../architecture/authentication.md#zero-downtime-rs256-key-rotation) を参照してください。

## AWS デプロイリファレンス (`infra/aws/`) {#aws-deployment-reference-infraaws}

リポジトリの `infra/aws/` には、AWS Free Tier デモや単一ノードクラウド展開向けの完結した CloudFormation と Docker Compose デプロイ構成が含まれています。

- **CloudFront** が OPFS と `COOKIE_SECURE=true` に必要な HTTPS 終端（`*.cloudfront.net`）を提供し、`/api/*`、`/.well-known/*`、`/powersync/*` をキャッシュなしで転送します。ブラウザは IPv4 と IPv6 のどちらでも接続できます。CloudFront から EC2 への接続は IPv6 のみで、パブリック IPv4 アドレスの料金はかかりません。
- **EC2 Auto Scaling Group + 固定 IPv6 オリジン**（単一 AZ・単一ノード `Desired=1` の Auto Scaling Group、Amazon Linux 2023 + 2 GB スワップ、デフォルトでは `MixedInstancesPolicy`（`price-capacity-optimized`）で `t3.micro` / `t3a.micro` / `t2.micro` の候補から最適なスポットインスタンスを選択し `USE_SPOT=false` でオンデマンド切替可、中断時は別タイプで自動再起動して固定 IPv6 アドレスを持つネットワークインターフェイスのアタッチおよびデプロイ用 S3 バケットからの自動起動・初期データ投入まで完結、SSH ポート非公開・AWS Systems Manager Session Manager で管理）上で Docker Compose により `kinet-web`、`kinet-api`、`powersync`、および省メモリ調整済みの **PostgreSQL 17** コンテナ（論理レプリケーション有効、`kinet` と `powersync_storage` を同居）を稼働させます。
- **Amazon S3** が CloudFormation 管理のプライベート暗号化バケットとして添付ファイル（最大 1 GiB）を保存し、EC2 インスタンスロール経由で認証します（静的アクセスキー不要）。2 日のライフサイクルルール、日次リセット時のクリーンアップ、および `teardown.sh` 実行時の自動空化が含まれます。

インスタンスはパブリック IPv4 アドレスを持たないため、独自の Decision API やストレージエンドポイントなど、設定する外部サービスには IPv6 で接続できる必要があります。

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
