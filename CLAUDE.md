# CLAUDE.md

This file provides guidance to Claude Code (claude.ai/code) when working with code in this repository.

## Repository Overview

txmerge — TUI diff and merge tool written in Rust. Inspired by WinMerge/WinXMerge, providing side-by-side file comparison and 3-way merge in the terminal using ratatui.

## Architecture

```
src/
├── main.rs              # Entry point, CLI args (clap)
├── app.rs               # App + TabState (per-tab: paths, diff, undo/redo, edit state)
├── events.rs            # Key + mouse event handling, MenuAction dispatch
├── ui/
│   ├── mod.rs           # Layout + dialog overlays (open, save, close-tab confirm)
│   ├── menu_bar.rs      # Text-label toolbar with mouse hit-test
│   ├── tab_bar.rs       # Tab bar rendering + mouse hit-test
│   ├── diff_view.rs     # 2-way side-by-side diff rendering + raw text editing
│   ├── three_way_view.rs # 3-way merge rendering (Left|Base|Right) + raw text editing
│   ├── dir_view.rs      # Directory comparison list rendering
│   ├── update_dialog.rs # Update dialog rendering
│   ├── display.rs       # Tab expansion, control chars, column <-> char index
│   └── status_bar.rs
├── diff/
│   ├── mod.rs
│   ├── engine.rs        # 2-way diff (similar crate, Myers/Patience)
│   ├── words.rs         # Word-level diff inside a line (Japanese is split by script)
│   ├── three_way.rs     # 3-way merge (base↔left, base↔right hunk merge)
│   └── dir_compare.rs  # Directory scanning + classification (Changed/LeftOnly/RightOnly/Equal)
├── encoding.rs          # Encoding detection, lossless decode/encode
├── file_browser.rs      # File browser dialog (open/save)
├── line_endings.rs      # Per-line EOL kept on load, restored on save
├── e2e/                 # テスト専用: キー・マウス操作 → 保存ファイル・画面
├── update.rs            # Latest release check (GitHub API, fixed URLs)
├── self_update.rs       # Download, verify and replace the executable
├── update_session.rs    # Update dialog state + Updater (shared with CLI)
├── cli_update.rs        # --update
└── models/
    └── diff_line.rs     # DiffLine, DiffResult, ThreeWayLine, ThreeWayResult, DirEntry, DirCompareResult
```

## Development

```bash
cargo build                                    # Build
cargo test                                     # Run tests (192 tests)
cargo test -- --ignored                        # Also download the published release
cargo run -- --update                          # Self-update (refused for cargo builds)
cargo run -- <left> <right>                    # 2-way diff (files or dirs)
cargo run -- <left> <base> <right>             # 3-way merge
cargo run                                      # Blank screen, click or 'i' to edit
sh scripts/test-install.sh                     # Test scripts/install.sh (fake curl, no network)
```

## Site (https://tui.winxmerge.app)

```bash
python3 site/build.py                          # site/src -> site/dist
cd site && cf deploy dist --dry-run            # Check without publishing
cargo build --release && python3 site/tools/shots.py  # Recreate the screenshots (needs tmux)
```

- 文章は `site/src/strings.json` に英日の組で書く。片方が無いとビルドが失敗する。
- 画面の SVG は実際の txmerge から作る。手で直さない。
- main に入ると `deploy-site.yml` が Cloudflare Workers に公開する。

## Key Design Patterns

- **TabState**: Per-tab document state (text, diff, undo/redo, edit). App holds Vec<TabState>.
- **Raw text editing**: During editing mode, diff_view and three_way_view render source text directly (not diff-colored lines). Guarantees input is always visible.
- **F5 never destroys**: Refresh recomputes diff from in-memory text when edits exist, never reloads from disk.
- **Edit state reset on recompute**: recompute_diff_inner clears edit_state to prevent stale display_line references.
- **source_line clamping**: enter_edit_mode clamps source_line to panel's actual line count.
- **3-way copy targets Base**: In 3-way mode, Alt+Right = Left→Base, Alt+Left = Right→Base.
- **h_scroll**: Horizontal scroll offset per tab. Applied via `Paragraph::scroll((0, h_scroll))`. Reset on file open.
- **select_all**: Bool per tab. When true, copy_left_to_right/right_to_left copies all diffs instead of current. Cleared after copy.
- **Unreadable files lock the tab**: If any file cannot be decoded losslessly, `load_error` is set and edit/copy/save are refused. Missing paths open as empty.
- **Unsaved mark**: Each pane is compared with its last loaded/saved content (`saved`) after every change. Save dialogs open only for modified panes (Left → Base → Right).
- **Encodings**: Only encodings that restore the exact bytes are accepted. Unmappable characters make saving fail; they are never replaced.
- **Line endings**: Buffers hold lines without EOL. An empty file is 0 lines, a newline-only file is one empty line. `Text::restore` puts EOLs back when saving.
- **--output**: Only the startup 3-way tab (`is_output`) writes to it. Opening files from that tab always uses a new tab.
- **Text on screen**: File text goes through `ui/display.rs` (tabs to 4 columns, control characters to symbols). Never print it raw; escape sequences would run.
- **Edit view layout**: While editing, rows are buffer lines (no ghost lines), so row numbers differ from the diff view. `enter`/`exit_edit_mode` keep the edited line at the same height; `follow_cursor` runs after every key.
- **Update is manual**: No automatic check or restart. Tests never connect to GitHub (inject `Updater`).
- **Dir compare**: TabState.is_dir_compare flag. DirCompareResult holds entry list + selected index. Scroll computed per-frame in dir_view::draw. Enter key opens selected entry in new tab as 2-way diff.

## Tests

- 通しのテストは `src/e2e/`。内部状態を直接書き換えず、操作して、ファイル・画面・mode で確かめる。
- `ui::draw` を呼ぶテストは `ui::draw_lock()` を取る（当たり判定が static）。
- 未修正の不具合のテストは正しい期待値で書き、`#[ignore = "known bug: #N"]` を付ける。直した PR で外す。

## Key Bindings

- `i` / Click — Enter edit mode
- `Ctrl+T` — New tab
- `Ctrl+W` — Close tab
- `Ctrl+PageDown/Up` — Switch tabs
- `Ctrl+S` — Save files
- `Ctrl+Z` / `Ctrl+Y` — Undo / Redo
- `n` / `F8` — Next diff
- `p` / `F7` — Previous diff
- `→` / `←` — Horizontal scroll
- `Alt+→` / `Alt+←` — Copy (2-way: L↔R, 3-way: L→Base / R→Base)
- `Ctrl+→` / `Ctrl+←` — Copy and advance to next
- `F5` — Refresh comparison
- `F9` — Toggle whitespace ignore
- `U` — Check for updates
- `Ctrl+I` / `Tab` — Toggle case ignore
- `q` / `Ctrl+Q` — Quit

### Dir Compare Mode
- `↑`/`↓` / `j`/`k` — Navigate list
- `Enter` — Open selected file pair in new tab

## Workflow Best Practices

- Keep CLAUDE.md under 200 lines per file for reliable adherence
- Perform manual `/compact` at ~50% context usage
- Start with plan mode for complex tasks
- Use human-gated task list workflow for multi-step tasks
- Break subtasks small enough to complete in under 50% context
