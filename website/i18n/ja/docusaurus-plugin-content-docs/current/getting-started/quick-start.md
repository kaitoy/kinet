---
title: クイックスタート
description: Docker Compose で kinet のフルスタックをローカル起動し、管理者を作成して Operator Workbench を開く手順。
---

# クイックスタート

Docker Compose を使えば、PostgreSQL 17、PowerSync バケットストレージ、PowerSync Service、API サーバー、Web アプリケーションを含む kinet のフルスタックを数分でローカル起動できます。

## 前提条件 {#prerequisites}

- **Docker** および **Docker Compose v2**（`docker compose`）
- ローカルポート `3000`（Web アプリ）、`8080`（API）、`8081`（PowerSync）、`5432`（PostgreSQL）が空いていること（環境変数で変更可能）

## 1. スタックを起動する {#1-start-the-stack}

リポジトリルートで全サービスをビルドしてバックグラウンド起動します。

```bash
docker compose up --build -d
```

続行前にすべてのコンテナが healthy であることを確認します。

```bash
docker compose ps
```

起動時、API サーバーは自動的にデータベースマイグレーションを実行します。`JWT_PRIVATE_KEY_PEM` が未設定の場合は、ローカル開発用の一時的な RS256 署名鍵ペアを自動生成します。

## 2. 最初の管理者アカウントを作成する {#2-seed-the-initial-administrator}

kinet はデータベースマイグレーション内にデフォルトアカウントをハードコードしません。`seed-admin` コマンドで最初の管理者を作成します。

```bash
docker compose exec kinet-api kinet-api seed-admin \
  --email admin@kinet.local \
  --name "Kinet Admin" \
  --password "change-me-local-pw"
```

パスワード要件、オペレーターの作成、追加ユーザーの登録については [初期セットアップとシード](./initial-setup.md) を参照してください。

## 3. kinet を開く {#3-open-kinet}

| URL | 用途 |
|---|---|
| `http://localhost:3000` | 単一オリジン Web アプリ（`/login` へリダイレクト後、Admin/Operator は `/ops`、Requester は `/portal` へ遷移） |
| `http://localhost:8080/healthz` | API ライブネス確認（`/readyz` は PostgreSQL 接続のレディネス確認） |
| `http://localhost:8080/.well-known/jwks.json` | PowerSync が参照する公開 RS256 JWKS エンドポイント |

`http://localhost:3000/login` を開き、テナント名 `default` と、先ほど作成した `admin@kinet.local` およびパスワードでサインインすると **Operator Workbench**（`/ops`）が開きます。

## 4. 追加アカウントを作成する {#4-create-additional-accounts}

両方のワークスペースを試すには、次の手順でアカウントを追加します。

1. 左サイドバーの **Administration** から **Users** を開きます。
2. **New User** をクリックし、`Operator` アカウントと `Requester` アカウントを作成します。
3. プライベートウィンドウで `http://localhost:3000/login` を開き、リクエスターでサインインすると **Requester Portal**（`/portal`）を確認できます。

## 5. E2E 検証スクリプトを実行する（任意） {#5-run-end-to-end-verification-optional}

Compose スタックが起動し管理者を作成済みの状態で、リポジトリ付属の検証スクリプトを実行できます（Node.js 26 以上が必要）。

```bash
KINET_ADMIN_EMAIL=admin@kinet.local \
KINET_ADMIN_PASSWORD=change-me-local-pw \
node scripts/e2e-verify.mjs
```

このスクリプトは、ヘルスエンドポイント、JWKS、ユーザー管理 RBAC、PowerSync ライブストリーミング、同時編集マージと `409 Conflict` 処理、シャドウリクエスター紐づけ、リクエスター分離、アーカイブ検索と再オープン、およびゼロ WASM ポータル分離を一括検証します。

## 次のステップ {#next-steps}

- Compose サービスの構成は [Docker Compose](./docker-compose.md) を確認してください。
- [Operator Workbench](../guides/operator-workbench.md) と [キーボードショートカット](../guides/keyboard-shortcuts.md) を確認してください。
- localhost 外へ公開する前に [デプロイ](../operations/deployment.md) を確認してください。
