//! 保存しても改行コードと末尾改行が変わらない

use std::fs;

use crossterm::event::KeyCode;

use super::{Dir, Tui, pair, read, three};

/// 左の先頭に 1 文字足して保存すると、他のバイトは変わらない
fn assert_round_trip(content: &[u8]) {
    let dir = Dir::new();
    let left = dir.file("left.txt", content);
    let right = dir.file("right.txt", content);
    let mut tui = Tui::open(&left, &right);
    tui.key(KeyCode::Char('i'));
    tui.type_str("z");
    tui.save();
    assert_eq!(fs::read(&left).unwrap(), [b"z", content].concat());
}

#[test]
fn crlf_is_kept() {
    // What: CRLF のまま保存される。
    assert_round_trip(b"a\r\nb\r\n");
}

#[test]
fn mixed_line_endings_are_kept() {
    // What: 混在する改行が行ごとに保たれる。
    assert_round_trip(b"a\r\nb\n");
}

#[test]
fn cr_only_is_kept() {
    // What: CR のみの改行が保たれる。
    assert_round_trip(b"a\rb\r");
}

#[test]
fn missing_final_newline_is_kept() {
    // What: 末尾改行の無いファイルに改行を足さない。
    assert_round_trip(b"a\nb");
}

#[test]
fn newline_only_file_is_kept() {
    // What: 改行 1 つだけのファイルが空にならない。
    let dir = Dir::new();
    let (left, right) = pair(&dir, "\n", "b\n");
    let mut tui = Tui::open(&left, &right);
    tui.alt(KeyCode::Right);
    tui.save();
    assert_eq!(read(&right), "\n");
}

#[test]
fn output_keeps_crlf() {
    // What: --output への保存でも CRLF が保たれる。
    let dir = Dir::new();
    let [left, base, right] = three(&dir, "a\r\n", "a\r\n", "a\r\n");
    let output = dir.path("merged.txt");
    Tui::open_3way(&left, &base, &right, Some(output.clone())).ctrl('s');
    assert_eq!(read(&output), "a\r\n");
}

#[test]
fn copied_lines_use_the_line_ending_of_the_target() {
    // What: LF のファイルから CRLF のファイルへコピーしても CRLF のまま。逆も LF のまま。
    let dir = Dir::new();
    let (left, right) = pair(&dir, "a\nx\nb\n", "a\r\ny\r\nb\r\n");
    let mut tui = Tui::open(&left, &right);
    tui.alt(KeyCode::Right);
    tui.save();
    assert_eq!(read(&right), "a\r\nx\r\nb\r\n");
    tui.ctrl('z');
    tui.alt(KeyCode::Left);
    tui.save();
    assert_eq!(read(&left), "a\ny\nb\n");
}

#[test]
fn a_new_file_is_an_exact_copy() {
    // What: 存在しないファイルへ全体をコピーすると、改行も末尾も同じになる。
    for content in ["a\r\nb\r\n", "a\nb", "\n"] {
        let dir = Dir::new();
        let left = dir.file("left.txt", content);
        let right = dir.path("right.txt");
        let mut tui = Tui::open(&left, &right);
        tui.alt(KeyCode::Right);
        tui.save();
        assert_eq!(read(&right), content);
    }
}

#[test]
fn copying_an_empty_file_empties_the_target() {
    // What: 空のファイルをコピーすると 0 バイトになり、改行は残らない。
    let dir = Dir::new();
    let (left, right) = pair(&dir, "", "b\n");
    let mut tui = Tui::open(&left, &right);
    tui.alt(KeyCode::Right);
    tui.save();
    assert_eq!(read(&right), "");
    assert!(!tui.quit_asks());
}

#[test]
fn an_empty_file_can_be_edited() {
    // What: 空のファイルにどのキーで入力を始めても落ちず、入力した内容が保存される。
    for first in [
        KeyCode::Backspace,
        KeyCode::Delete,
        KeyCode::Up,
        KeyCode::Down,
        KeyCode::End,
        KeyCode::Right,
    ] {
        let dir = Dir::new();
        let (left, right) = pair(&dir, "", "");
        let mut tui = Tui::open(&left, &right);
        tui.key(KeyCode::Char('i'));
        tui.key(first);
        tui.type_str("a");
        tui.key(KeyCode::Enter);
        tui.type_str("b");
        tui.screen(120, 30);
        tui.save();
        assert_eq!(read(&left), "a\nb\n", "{first:?}");
    }
}

#[test]
fn a_final_newline_can_be_added() {
    // What: 末尾改行の無いファイルの最後で Enter を押して保存すると末尾改行が付き、未保存でなくなる。
    let dir = Dir::new();
    let (left, right) = pair(&dir, "a", "b");
    let mut tui = Tui::open(&left, &right);
    tui.key(KeyCode::Char('i'));
    tui.key(KeyCode::End);
    tui.key(KeyCode::Enter);
    tui.save();
    assert_eq!(read(&left), "a\n");
    assert!(!tui.quit_asks());
}
