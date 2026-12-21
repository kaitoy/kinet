---
title: キーボードショートカットとコマンドパレット
description: キーボードから手を離さずにキュー移動、チケット閲覧・作成、画面遷移を行うショートカットとコマンドパレット一覧。
---

# キーボードショートカットとコマンドパレット

Operator Workbench はキーボード中心の高速トリアージを前提に設計されています。テキスト入力欄・テキストエリア・セレクトボックスにフォーカスがある間は、文字入力ショートカットが自動的に抑止されます。

## グローバルおよび一覧ショートカット {#global-and-list-shortcuts}

| ショートカット | 操作 |
|---|---|
| `Ctrl+K` / `Cmd+K` | **Command Palette** を開く・閉じる |
| `c` | **New Ticket** モーダルを開く（現在のキューの種別、**All Tickets** では **Incident** を初期選択） |
| `/` | **Ticket List** の検索バーへフォーカス（詳細タブ表示中なら **Ticket List** タブへ復帰） |
| `j` | Ticket List の行ハイライトを **下** へ移動 |
| `k` | Ticket List の行ハイライトを **上** へ移動 |
| `Enter` | ハイライト中のチケットを **Ticket Detail** タブで開く |
| `Alt+W` | 現在アクティブな **Ticket Detail** タブを閉じる |
| `Escape` | 開いているモーダルまたは **Command Palette** を閉じる |

## セル直接編集のショートカット {#inline-cell-editing-shortcuts}

Ticket List の編集できるセルにフォーカスがある状態で利用できます（[セルの直接編集](operator-workbench.md#editing-cells-inline)を参照）。

| ショートカット | 操作 |
|---|---|
| `Tab` / `Shift+Tab` | 次または前の編集できるセルへフォーカスを移動 |
| `F2` | フォーカス中のセルの編集を始める |
| `Enter` | ドロップダウン形式のセルではドロップダウンを開き、入力中の値は保存する |
| `Escape` | 保存せずに編集を取り消す |

## ワークスペースタブバーのショートカット {#workspace-tab-bar-shortcuts}

タブバーにフォーカスがある状態で利用できます。

| ショートカット | 操作 |
|---|---|
| `ArrowLeft` / `ArrowRight` | 前後のタブへフォーカスを移動 |
| `Home` / `End` | 先頭（**Ticket List**）または末尾のタブへ移動 |
| `Delete` / `Backspace` | フォーカス中の **Ticket Detail** タブを閉じる |

## コマンドパレット (`Ctrl+K` / `Cmd+K`) {#command-palette-ctrlk--cmdk}

`Ctrl+K`（Windows/Linux）または `Cmd+K`（macOS）を押すか、ヘッダーの **Commands (Ctrl+K)** をクリックするとコマンドパレットが開きます。

文字を入力すると、ローカル SQLite から **アクティブな同期済みチケット** と **ワークベンチアクション** の両方が即座に絞り込まれます。

- **アクティブチケット**: 一致するアクティブチケットを最大 15 件（`<ticket_key> — <title>`）表示します。`Enter` でタブに開きます。
- **ナビゲーションアクション**:
  - **Search Archive (all historical tickets)**
  - **Open User Management** *(Admin のみ)*
  - **Open Ticket Fields & Options** *(Admin のみ)*
- **クイック作成アクション**:
  - **New Incident (INC-)**
  - **New Change Request (CHG-)**
  - **New Inquiry (INQ-)**
  - **New Problem (PRB-)**
  - **New Release (REL-)**
  - **New Request (REQ-)**
