//! 読めないファイルを開いたタブは読み取り専用になる

use std::fs;
use std::path::PathBuf;

use crossterm::event::{KeyCode, KeyModifiers};

use super::{Dir, Tui, read};
use crate::app::AppMode;

/// 途中で切れた Shift_JIS
const BROKEN: &[u8] = b"\x93\xfa\x96\x7b\x8c\xea\x82\xcc\x95\xb6\x8f\xcd\n\x93";
const BINARY: &[u8] = b"\x00\x01\xff\xfe";
/// UTF-8 としては正しいバイナリ
const NUL: &[u8] = b"a\0b\n";

/// 編集・コピー・保存のどれも始まらず、終了の確認も出ない
fn assert_read_only(tui: &mut Tui) {
    let none = KeyModifiers::NONE;
    for (code, modifiers) in [
        (KeyCode::Char('i'), none),
        (KeyCode::Right, KeyModifiers::ALT),
        (KeyCode::Left, KeyModifiers::ALT),
        (KeyCode::Right, KeyModifiers::CONTROL),
        (KeyCode::Left, KeyModifiers::CONTROL),
        (KeyCode::Char('s'), KeyModifiers::CONTROL),
    ] {
        tui.send(code, modifiers);
        assert_eq!(tui.app.mode, AppMode::Normal, "{code:?}");
        let screen = tui.screen(120, 30);
        assert!(screen.contains("Read-only. Cannot read"), "{screen}");
        tui.app.status_message = None;
    }
    tui.click("AllSel");
    tui.alt(KeyCode::Right);
    assert!(!tui.quit_asks());
}

#[test]
fn unreadable_files_are_never_overwritten() {
    // What: 左右どちらが読めなくても、編集・コピー・保存ができず、両方の中身が残る。
    for (content, reason) in [
        (BROKEN, "unknown text encoding or binary file"),
        (BINARY, "binary file"),
        (NUL, "binary file"),
    ] {
        for bad_is_left in [true, false] {
            let dir = Dir::new();
            let bad = dir.file("bad.dat", content);
            let good = dir.file("good.txt", "a\n");
            let mut tui = if bad_is_left {
                Tui::open(&bad, &good)
            } else {
                Tui::open(&good, &bad)
            };
            let screen = tui.screen(120, 30);
            let message = format!("[read-only] Cannot read bad.dat: {reason}");
            assert!(screen.contains(&message), "{screen}");
            assert_read_only(&mut tui);
            assert_eq!(fs::read(&bad).unwrap(), content);
            assert_eq!(read(&good), "a\n");
        }
    }
}

#[test]
fn an_unreadable_base_is_not_saved_to_output() {
    // What: 3-way の Base が読めなければ、--output にも書かず、保存済みにしない。
    let dir = Dir::new();
    let text = dir.file("text.txt", "a\n");
    let base = dir.file("base.txt", BROKEN);
    let output = dir.file("merged.txt", "before\n");
    let mut tui = Tui::open_3way(&text, &base, &text, Some(output.clone()));
    assert_read_only(&mut tui);
    assert!(!tui.app.output_saved);
    assert_eq!(read(&output), "before\n");
    assert_eq!(fs::read(&base).unwrap(), BROKEN);
}

#[test]
fn a_read_error_is_not_an_empty_file() {
    // What: 存在するのに読めないパス（ここではフォルダ）も読み取り専用になる。
    let dir = Dir::new();
    let folder = dir.path("folder");
    fs::create_dir(&folder).unwrap();
    let text = dir.file("text.txt", "a\n");
    assert_read_only(&mut Tui::open(&folder, &text));
}

#[test]
fn a_missing_file_can_be_created() {
    // What: 存在しないパスは空として開き、コピーして保存すると作られる。
    let dir = Dir::new();
    let left = dir.file("left.txt", "a\n");
    let right = dir.path("right.txt");
    let mut tui = Tui::open(&left, &right);
    tui.alt(KeyCode::Right);
    tui.save();
    assert_eq!(read(&right), "a\n");
}

#[test]
fn one_sided_entries_of_a_dir_compare_open_normally() {
    // What: フォルダ比較で片側にしかないファイルは、読み取り専用にならない。
    let dir = Dir::new();
    dir.file("l/only.txt", "a\n");
    fs::create_dir(dir.path("r")).unwrap();
    let mut tui = Tui::open_dirs(&dir.path("l"), &dir.path("r"));
    tui.key(KeyCode::Enter);
    tui.key(KeyCode::Char('i'));
    assert_eq!(tui.app.mode, AppMode::Editing);
}

#[test]
fn refreshing_a_repaired_file_unlocks_the_tab() {
    // What: 読める内容に直して F5 すると編集できる。直っていなければ理由が残る。
    let dir = Dir::new();
    let left: PathBuf = dir.file("left.txt", BROKEN);
    let right = dir.file("right.txt", "b\n");
    let mut tui = Tui::open(&left, &right);
    tui.key(KeyCode::F(5));
    assert!(tui.screen(120, 30).contains("Cannot read left.txt"));

    fs::write(&left, "日本\n").unwrap();
    tui.key(KeyCode::F(5));
    tui.alt(KeyCode::Right);
    tui.save();
    assert_eq!(read(&left), "日本\n");
    assert_eq!(read(&right), "日本\n");
}
