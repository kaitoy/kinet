---
title: Keyboard shortcuts & command palette
description: Navigate queues, open tickets, create tickets, and jump anywhere in the Operator Workbench without leaving the keyboard.
---

# Keyboard shortcuts & command palette

The Operator Workbench is designed for keyboard-first triage. Shortcuts work across the workbench and automatically pause while you are typing inside a text input, textarea, or select control.

## Global and list shortcuts

| Shortcut | Action |
|---|---|
| `Ctrl+K` / `Cmd+K` | Open or close the **Command Palette** |
| `c` | Open the **New Ticket** modal (pre-selects the current queue's ticket type, or **Incident** in **All Tickets**) |
| `/` | Focus the **Ticket List** search bar (switches back to the **Ticket List** tab if you are viewing a detail tab) |
| `j` | Move row highlight **down** in the Ticket List |
| `k` | Move row highlight **up** in the Ticket List |
| `Enter` | Open the highlighted ticket in a **Ticket Detail** tab |
| `Alt+W` | Close the currently active **Ticket Detail** tab |
| `Escape` | Close an open modal or the **Command Palette** |

## Inline cell editing shortcuts {#inline-cell-editing-shortcuts}

When keyboard focus is on an editable cell in the Ticket List (see [Editing cells inline](operator-workbench.md#editing-cells-inline)):

| Shortcut | Action |
|---|---|
| `Tab` / `Shift+Tab` | Move focus to the next or previous editable cell |
| `F2` | Start editing the focused cell |
| `Enter` | Open the dropdown of a focused dropdown cell, or save the value being typed |
| `Escape` | Cancel the edit without saving |

## Workspace tab bar shortcuts

When keyboard focus is on the tab bar:

| Shortcut | Action |
|---|---|
| `ArrowLeft` / `ArrowRight` | Move focus to the previous or next tab |
| `Home` / `End` | Jump to the first (**Ticket List**) or last open tab |
| `Delete` / `Backspace` | Close the focused **Ticket Detail** tab |

## Command Palette (`Ctrl+K` / `Cmd+K`)

Press `Ctrl+K` (Windows/Linux) or `Cmd+K` (macOS), or click **Commands (Ctrl+K)** in the header, to open the Command Palette.

Start typing to filter both **active synced tickets** and **workbench actions** instantaneously from local SQLite:

- **Active tickets**: Shows up to 15 matching active tickets (`<ticket_key> — <title>`). Press `Enter` to open the ticket in a tab.
- **Navigation actions**:
  - **Search Archive (all historical tickets)**
  - **Open User Management** *(Admins only)*
  - **Open Ticket Fields & Options** *(Admins only)*
- **Quick creation actions**:
  - **New Incident (INC-)**
  - **New Change Request (CHG-)**
  - **New Inquiry (INQ-)**
  - **New Problem (PRB-)**
  - **New Release (REL-)**
  - **New Request (REQ-)**
