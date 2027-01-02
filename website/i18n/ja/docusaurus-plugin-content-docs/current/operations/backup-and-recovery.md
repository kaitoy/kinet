---
title: バックアップとリカバリ
description: プライマリ PostgreSQL のバックアップ、PowerSync ストレージと論理レプリケーションスロットの復旧、安全なリストア手順。
---

# バックアップとリカバリ

kinet のすべての権威データはプライマリ PostgreSQL 17 データベース（`kinet`）に保存されています。PowerSync のバケットストレージ（`powersync_storage`）およびオペレーターブラウザの OPFS キャッシュは派生キャッシュであり、プライマリデータベースから自動的に再構築できます。

## バックアップ対象 {#what-to-back-up}

| 対象 | 必須か | 方針 |
|---|---|---|
| **プライマリ PostgreSQL (`kinet`)** | **必須（最重要）** | 自動日次スナップショットに加え、Point-in-Time Recovery（PITR）用の継続的 WAL アーカイブを実施。 |
| **添付ファイルバケット (`STORAGE_BUCKET`)** | **必須（添付ファイル有効時）** | ストレージプロバイダーでバケットのバージョニングまたはレプリケーションを有効にします。添付ファイルのレコードと本体の整合性を保つため、プライマリデータベースと合わせて復元してください。 |
| **RS256 秘密鍵 (`JWT_PRIVATE_KEY_PEM`)** | **推奨** | シークレットマネージャーに保管。万一喪失して再生成しても再サインインが必要になるだけでチケットデータは失われません。 |
| **PowerSync 設定と同期ルール (`powersync.yaml`, `sync-rules.yaml`)** | **必須** | バージョン管理または IaC で管理。 |
| **PowerSync バケットストレージ (`powersync_storage`)** | **任意** | `kinet` からの派生データ。プライマリリストア後に初期化して再同期可能。 |

## 論理バックアップの例 (`pg_dump`) {#logical-backup-example-pg_dump}

プライマリデータベースの定期論理バックアップは次のように取得できます。

```bash
pg_dump --format=custom --no-owner --no-acl "$DATABASE_URL" > kinet-$(date -u +%Y%m%dT%H%M%SZ).dump
```

本番環境では目標復旧時点（RPO）を最小化するため、論理バックアップに加えて物理ベースバックアップと継続的 WAL アーカイブ（または PITR 対応のマネージド RDS 自動バックアップ）を併用してください。

## プライマリデータベースのリストア手順 {#restoring-the-primary-database}

バックアップからのリストアや Point-in-Time Recovery を実施する場合は、次の順序で復旧します。

1. **`kinet-api` と `powersync` を停止する**: リストア中に新規書き込みや古い同期デルタが流れないようにします。
2. **`kinet` データベースをリストアする**: `wal_level=logical` と `pg_trgm` が有効な PostgreSQL 17 環境へ復元します。
3. **`powersync` パブリケーションを確認する**: `kinet-api` 起動時にマイグレーションが冪等に実行されるか、`SELECT pubname FROM pg_publication WHERE pubname = 'powersync';` で確認します。
4. **`powersync_storage` を初期化する**: リストア後のプライマリは新しい WAL タイムラインになるため、`powersync_storage` データベースを初期化（または再作成）し、プライマリ上に残っている古いレプリケーションスロットを削除して PowerSync がクリーンな初期スナップショットを取得できるようにします。
5. **`kinet-api` を起動し、`/readyz`（`200 OK`）を確認してから `powersync` と `kinet-web` を起動する**。`pg_dump` のバックアップを新しい PostgreSQL クラスターにリストアした場合は、この起動時に、復元した通知が接続中の AI エージェントへ再送されないよう調整されます。そのため、`kinet-api` の稼働中にはリストアしないでください。
6. **クライアント整合を確認する**: 接続中の Operator Workbench ブラウザは新しい PowerSync ストリームとローカル OPFS SQLite を自動的に再整合します。

:::warning
古い `powersync_storage` のバックアップを新しい `kinet` プライマリと組み合わせる（あるいはその逆）ことは避けてください。プライマリデータベースを別タイムラインへリストアした際は、必ず `powersync_storage` を初期化して権威データからバケットを再構築してください。
:::
