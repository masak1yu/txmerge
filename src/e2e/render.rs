//! 通常と極小の端末サイズでの描画

use crossterm::event::KeyCode;

use super::{Dir, Tui, pair, three};
use crate::app::AppMode;

const TINY: [(u16, u16); 8] = [
    (1, 1),
    (2, 3),
    (5, 8),
    (8, 5),
    (10, 4),
    (20, 10),
    (40, 12),
    (200, 60),
];

/// 全サイズで描けて、通常サイズに文字列が出ることを確かめる
fn assert_renders(tui: &Tui, expected: &[&str]) {
    let screen = tui.screen(120, 30);
    for text in expected {
        assert!(screen.contains(text), "{text:?} が無い\n{screen}");
    }
    // ファイルダイアログは高さ 3 以下で panic する（known_bugs.rs）
    let file_dialog = tui.app.file_browser.is_some();
    for (width, height) in TINY {
        if !file_dialog || height >= 4 {
            tui.screen(width, height);
        }
    }
}

#[test]
fn two_way_and_its_dialogs() {
    // What: 2-way の差分・編集中・各ダイアログが描ける。
    let dir = Dir::new();
    let (left, right) = pair(&dir, "same\n左の行\n", "same\n右の行\n");
    let mut tui = Tui::open(&left, &right);
    assert_renders(
        &tui,
        &["左の行", "右の行", "Diffs: 1 | Current: 1/1", "AllSel"],
    );

    tui.key(KeyCode::Char('i'));
    assert_renders(&tui, &["-- EDITING --", "Ln 1, Col 1"]);
    tui.type_str("z");
    tui.key(KeyCode::Esc);

    tui.key(KeyCode::Char('o'));
    assert_renders(&tui, &["Open mode", "[2] 2-way diff  [3] 3-way merge"]);
    tui.key(KeyCode::Char('2'));
    assert_eq!(tui.app.mode, AppMode::OpenLeft);
    assert_renders(&tui, &["Select left file", "Enter:select"]);
    tui.key(KeyCode::Esc);

    tui.alt(KeyCode::Right);
    tui.ctrl('s');
    assert_renders(&tui, &["Save left file", "File: left.txt", "[x]"]);
    tui.key(KeyCode::Enter);
    assert_renders(&tui, &["Save right file", "File: right.txt"]);
    tui.key(KeyCode::Esc);

    tui.ctrl('q');
    assert_renders(&tui, &["Unsaved changes", "[s]ave  [d]iscard  [c]ancel"]);
    tui.key(KeyCode::Esc);

    tui.ctrl('t');
    tui.send(KeyCode::PageUp, crossterm::event::KeyModifiers::CONTROL);
    tui.ctrl('w');
    assert_renders(&tui, &["Close tab - unsaved changes", "left.txt", "New"]);
}

#[test]
fn three_way() {
    // What: 3 ペインと件数が描ける。
    let dir = Dir::new();
    let [left, base, right] = three(&dir, "L の行\n", "B の行\n", "R の行\n");
    let mut tui = Tui::open_3way(&left, &base, &right, None);
    assert_renders(
        &tui,
        &[
            "L の行",
            "B の行",
            "R の行",
            "Diffs: 1 | Conflicts: 1",
            "LtM",
        ],
    );
    tui.key(KeyCode::Char('i'));
    assert_renders(&tui, &["-- EDITING --"]);
}

#[test]
fn dir_compare() {
    // What: フォルダ比較の一覧と件数が描ける。
    let dir = Dir::new();
    dir.file("l/changed.txt", "1\n");
    dir.file("r/changed.txt", "2\n");
    dir.file("l/左だけ.txt", "1\n");
    dir.file("r/right-only.txt", "1\n");
    let tui = Tui::open_dirs(&dir.path("l"), &dir.path("r"));
    assert_renders(
        &tui,
        &[
            "changed.txt",
            "左だけ.txt",
            "right-only.txt",
            "Changed:1 LeftOnly:1 RightOnly:1",
        ],
    );
}
