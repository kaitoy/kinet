---
title: チケット種別とワークフロー
description: 6種類の ITSM チケット種別、デフォルトステータスワークフロー、優先度、詳細項目、リンク種別、コメント公開範囲のルール。
---

# チケット種別とワークフロー

kinet は標準的な 6 種類の ITSM チケット種別を備えています。すべてのチケットには種別プレフィックス付きの識別子（例: `INC-000142`）、ライフサイクルステータス、優先度、種別ごとの詳細項目、チケット間リンク、コメントスレッドが紐づきます。

## 6種類の ITSM チケット種別 {#six-itsm-ticket-types}

| チケット種別 | プレフィックス | 初期ステータス | デフォルトのオープンステータス | デフォルトのクローズステータス | デフォルトの再オープン先 | ポータル公開 |
|---|---|---|---|---|---|---|
| **Incident** | `INC-` | `New` | `New`, `Triaged`, `In Progress`, `Mitigated`, `Resolved` | `Closed`, `Cancelled` | `In Progress` | オペレーターのみ |
| **Change Request** | `CHG-` | `Draft` | `Draft`, `Submitted`, `Scheduled`, `In Progress`, `Completed` | `Closed`, `Rolled Back`, `Cancelled` | `Draft` | オペレーターのみ |
| **Inquiry** | `INQ-` | `New` | `New`, `In Progress`, `Waiting on Requester`, `Answered` | `Closed`, `Cancelled` | `In Progress` | オペレーター・リクエスター |
| **Problem** | `PRB-` | `New` | `New`, `Investigating`, `Root Cause Identified`, `Known Error`, `Resolved` | `Closed`, `Cancelled` | `Investigating` | オペレーターのみ |
| **Release** | `REL-` | `Planned` | `Planned`, `Building`, `Ready`, `Deploying`, `Deployed` | `Closed`, `Rolled Back`, `Cancelled` | `Planned` | オペレーターのみ |
| **Request** | `REQ-` | `New` | `New`, `Triaged`, `In Progress`, `Waiting on Requester`, `Fulfilled` | `Closed`, `Rejected`, `Cancelled` | `In Progress` | オペレーター・リクエスター |

### ステータス遷移とライフサイクルルール {#status-transitions-and-lifecycle-rules}

- **柔軟なオペレーター遷移**: オペレーターはチケット種別に対して有効な任意のステータスへ遷移できます。
- **承認によるゲート**: Change Request と Request では、[承認ポリシー](../guides/approvals.md)により、承認されるまで特定のステータスへ進めないようにし、承認後に自動で進めることができます。承認されていないチケットを再オープンすると、初期ステータスに戻ります。
- **チケットのクローズ**: クローズステータスへ遷移すると `Closed` タイムスタンプが記録されます。設定された保持期間（デフォルト 90 日）を超過するとアーカイブ対象となります（[同期・競合解決・アーカイブ](./sync-and-conflicts.md#90-day-archive-lifecycle) を参照）。
- **チケットの再オープン**: **Reopen Ticket** をクリックするとクローズ日時がクリアされ、その種別に設定された **Reopen Target** ステータスへ戻ります。アーカイブ済みチケットの場合はアクティブ同期にも復帰します。
- **Requester Portal からの自動再開**: `Waiting on Requester` 状態の **Inquiry** または **Request** に対してリクエスターが返信すると、kinet は自動的にステータスを `In Progress` へ戻し、オペレーターのアクティブなトリアージへ復帰させます。
- **実行時カスタマイズ**: 管理者は **Administration → Ticket Fields** から種別ごとにステータスの追加・名称変更・並び替え・無効化を行えます（[管理機能](../guides/administration.md#ticket-fields-customization) を参照）。

```mermaid
flowchart LR
  Initial["初期ステータス\n(New / Draft / Planned)"] --> Active["進行中ステータス\n(In Progress / Investigating / ...)"]
  Active --> Waiting["Waiting on Requester\n(Inquiry / Request)"]
  Waiting -->|"リクエスターが返信"| Active
  Active --> Resolved["完了ステータス\n(Resolved / Answered / Fulfilled / ...)"]
  Resolved --> Closed["クローズステータス\n(Closed / Cancelled / ...)"]
  Closed -->|"Reopen Ticket"| Reopen["Reopen Target ステータス"]
  Closed -->|"90日経過後"| Archived["アーカイブ済み\n(PostgreSQL 全履歴検索)"]
  Archived -->|"Reopen Ticket"| Reopen
```

## 優先度 {#priorities}

すべてのチケット種別は共通の **Priority** 項目を共有し、4 つのデフォルトレベルを持ちます。

| 優先度 | 想定される用途 |
|---|---|
| **Urgent** | サービス停止、重大なセキュリティ問題、深刻な業務影響 |
| **High** | 大きな機能劣化、または期限の迫った運用上のブロッカー |
| **Medium** | 標準的な運用作業（新規チケットのデフォルト） |
| **Low** | 軽微な問題、定常的な質問、緊急度の低い申請 |

管理者は **Administration → Ticket Fields** の **Global** スコープから優先度の選択肢を追加・カスタマイズできます。

## デフォルトの種別別詳細項目 {#default-type-specific-detail-fields}

各チケット種別には専用の初期詳細項目が用意されており、チケット作成フォームおよび詳細画面の **`<Type> Details`** セクションに表示されます。

| チケット種別 | デフォルト詳細項目 | Requester Portal での表示 |
|---|---|---|
| **Incident** | Severity (`Sev1`–`Sev4`), Impact, Affected Service, Detected At, Mitigated At, Resolved At | 非表示 |
| **Change Request** | Change Type (`Standard`, `Normal`, `Emergency`), Risk Level (`Low`, `Medium`, `High`), Planned Start At, Planned End At, Rollback Plan | 非表示 |
| **Inquiry** | Category, Channel (`Portal`, `Email`, `Chat`, `Phone`) | 表示 |
| **Problem** | Affected Service, Root Cause, Workaround | 非表示 |
| **Release** | Version Tag, Environment, Planned Release At, Released At, Release Notes | 非表示 |
| **Request** | Request Category, Target System, Requested Due At | 表示 |

管理者は任意のチケット種別（または Global スコープ）に対し、Text、Long Text、Single Select、Multi Select、Number、Date / Time、Boolean の各カスタム項目を追加できます。

## チケット間トレーサビリティリンク {#cross-ticket-traceability-links}

オペレーターは 5 種類の有向リレーションでチケット同士を関連付けられます。

| リンク種別 | 主な用途 |
|---|---|
| **Caused By** | **Incident** を原因となった **Change Request** や **Problem** へ紐づける |
| **Resolved By** | **Incident** や **Problem** を修正した **Change Request** や **Release** へ紐づける |
| **Included In** | **Change Request** をそれを含む **Release** へ紐づける |
| **Duplicates** | 重複チケットを主チケットへ紐づける |
| **Related To** | 任意の 2 つのチケット間の一般的な相互参照 |

自己リンクおよび同一の `(source, target, link_type)` による重複リンクは自動的に防止されます。

## コメントの公開範囲 {#comment-visibility}

すべてのコメントには 2 種類の公開範囲のいずれかが設定されます。

- **Public**: オペレーターおよび Requester Portal 上のリクエスター双方に公開されます。
- **Internal**: オペレーター専用メモ。鍵バッジが付与され、データベースクエリレベルで Requester Portal から除外されます。

:::important
コメントの公開範囲は **不変** です。一度投稿した Public コメントを Internal へ変更することや、Internal メモを Public へ公開することはできません。投稿者本人が Operator Workbench 上で本文を編集することは可能です。
:::
