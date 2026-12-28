//! 未修正の不具合。正しい期待値を書いて ignore し、直した PR で ignore を外す。
//! 確認: `cargo test known_bugs -- --ignored`（絞らないと GitHub に接続するテストも動く）

use std::fs;

use crossterm::event::{KeyCode, KeyModifiers};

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
#[ignore = "known bug: #9"]
fn crlf_is_kept() {
    // What: CRLF のまま保存される。
    assert_round_trip(b"a\r\nb\r\n");
}

#[test]
#[ignore = "known bug: #9"]
fn mixed_line_endings_are_kept() {
    // What: 混在する改行が行ごとに保たれる。
    assert_round_trip(b"a\r\nb\n");
}

#[test]
#[ignore = "known bug: #9"]
fn cr_only_is_kept() {
    // What: CR のみの改行が保たれる。
    assert_round_trip(b"a\rb\r");
}

#[test]
#[ignore = "known bug: #9"]
fn missing_final_newline_is_kept() {
    // What: 末尾改行の無いファイルに改行を足さない。
    assert_round_trip(b"a\nb");
}

#[test]
#[ignore = "known bug: #9"]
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
#[ignore = "known bug: #9"]
fn output_keeps_crlf() {
    // What: --output への保存でも CRLF が保たれる。
    let dir = Dir::new();
    let [left, base, right] = three(&dir, "a\r\n", "a\r\n", "a\r\n");
    let output = dir.path("merged.txt");
    Tui::open_3way(&left, &base, &right, Some(output.clone())).ctrl('s');
    assert_eq!(read(&output), "a\r\n");
}

const LEFT: &str = "1\nx\n2\ny\n3\n";
const RIGHT: &str = "a\nx\nb\ny\nc\n";

#[test]
#[ignore = "known bug: #22"]
fn copy_to_right_and_next_does_not_skip() {
    // What: Ctrl+→ の後は次の差分（2 件目）が選ばれる。
    let dir = Dir::new();
    let (left, right) = pair(&dir, LEFT, RIGHT);
    let mut tui = Tui::open(&left, &right);
    tui.send(KeyCode::Right, KeyModifiers::CONTROL);
    tui.alt(KeyCode::Right);
    tui.save();
    assert_eq!(read(&right), "1\nx\n2\ny\nc\n");
}

#[test]
#[ignore = "known bug: #22"]
fn copy_to_left_and_next_does_not_skip() {
    // What: Ctrl+← の後は次の差分（2 件目）が選ばれる。
    let dir = Dir::new();
    let (left, right) = pair(&dir, LEFT, RIGHT);
    let mut tui = Tui::open(&left, &right);
    tui.send(KeyCode::Left, KeyModifiers::CONTROL);
    tui.alt(KeyCode::Left);
    tui.save();
    assert_eq!(read(&left), "a\nx\nb\ny\n3\n");
}

#[test]
#[ignore = "known bug: #22"]
fn three_way_copy_and_next_does_not_skip() {
    // What: 3-way でコピーした差分が消える場合も、次の差分（2 件目）が選ばれる。
    let dir = Dir::new();
    let [left, base, right] = three(&dir, LEFT, RIGHT, LEFT);
    let output = dir.path("merged.txt");
    let mut tui = Tui::open_3way(&left, &base, &right, Some(output.clone()));
    tui.send(KeyCode::Right, KeyModifiers::CONTROL);
    tui.alt(KeyCode::Right);
    tui.ctrl('s');
    assert_eq!(read(&output), "1\nx\n2\ny\nc\n");
}

#[test]
#[ignore = "known bug: #30"]
fn file_dialogs_render_on_a_short_terminal() {
    // What: 開く・保存ダイアログは、高さ 3 以下の端末でも panic しない。
    let dir = Dir::new();
    let (left, right) = pair(&dir, "a\n", "b\n");
    let mut tui = Tui::open(&left, &right);
    tui.alt(KeyCode::Right);
    tui.ctrl('s');
    for height in 1..=3 {
        tui.screen(80, height);
    }
    tui.key(KeyCode::Esc);
    tui.key(KeyCode::Char('o'));
    tui.key(KeyCode::Char('2'));
    for height in 1..=3 {
        tui.screen(80, height);
    }
}
