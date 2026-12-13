---
title: ロールと権限
description: Admin、Operator、Requester のロール別アクセス制御、ワークスペース分離、シャドウリクエスターのメール紐づけ。
---

# ロールと権限

kinet は Web ルーター、API サーバー、PowerSync 同期ルールの 3 層でロールベースのアクセス制御（RBAC）を強制します。

## ロール権限マトリクス {#role-matrix}

| 機能 | Admin (`admin`) | Operator (`operator`) | Requester (`requester`) |
|---|---|---|---|
| **Operator Workbench (`/ops`)** | 可 | 可 | 不可 |
| **PowerSync リアルタイム同期** | 可 | 可 | 不可 |
| **全 6 種の ITSM チケット** | 可 | 可 | Inquiry と Request のみ |
| **Internal コメント** | 可 | 可 | 不可（SQL レベルで除外） |
| **アーカイブ検索と再オープン** | 可 | 可 | 不可 |
| **Requester Portal (`/portal`)** | 不可（`/ops` を使用） | 不可（`/ops` を使用） | 可（自身のチケットのみ） |
| **対話型 API ドキュメント (`/api-doc`)** | 可 | 可 | 不可 |
| **ユーザー管理 (`Users`)** | 可 | 不可 | 不可 |
| **チケット項目カスタマイズ (`Ticket Fields`)** | 可 | 不可 | 不可 |

## ワークスペース分離 {#workspace-isolation}

- **Admin と Operator** はサインイン後に `/ops` へ遷移します。ブラウザは Operator Workbench バンドルを読み込み、PowerSync に接続してアクティブチケットのローカル OPFS SQLite コピーを保持します。
- **Requester** はサインイン後に `/portal` へ遷移します。ブラウザは Operator Workbench コード、PowerSync SDK、SQLite WebAssembly を一切ダウンロードせず、同期ストリームも開きません。すべての通信は専用の `/api/v1/portal/*` REST エンドポイント経由で行われ、本人が所有者かつ `Inquiry` または `Request` 種別のチケットのみに厳格に制限されます。
- リクエスター非公開のカスタム項目およびすべての `Internal` コメントは、レスポンスを返す前にサーバー側で除外されます。

## シャドウリクエスターの自動紐づけ {#shadow-requester-linking}

オペレーターは、まだ kinet アカウントを持たない同僚や外部連絡先からの電話・メール依頼を代理起票することがよくあります。

1. **New Ticket** モーダルで **Unregistered / External Requester** にチェックを入れ、相手の **Requester Email**（および任意の **Requester Name**）を入力します。
2. kinet は事前にユーザーアカウントを作成することなく、そのメールアドレスを保持したチケットを登録します。
3. 後日、管理者が同じメールアドレスでアカウントを作成（または CLI でシード、既存ユーザーのメールアドレスを変更、あるいは本人がサインイン）すると、kinet は大文字小文字を区別しない一致判定により、該当するすべてのシャドウチケットを **アトミックに紐づけ** ます。
4. それ以降、紐づけられた **Inquiry** および **Request** チケットは Requester Portal の **My Tickets** 一覧に自動的に表示されます。

## セッションと権限の安全装置 {#session-and-privilege-safeguards}

- **最後の管理者保護**: 最後に残った有効な `admin` ユーザーの無効化やロール降格はブロックされ、管理不能状態への陥落を防ぎます。
- **即時セッション失効**: ユーザーの無効化、ロール降格、またはパスワードリセットを実行すると、そのアカウントの有効なリフレッシュトークンがすべて即座に失効します。管理者自身のセッションを失効させる操作を行った場合は、ワークベンチから直ちにサインアウトされます。
