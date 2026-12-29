//! 開いて編集・コピーしても、保存したファイルの文字コードが変わらない

use std::fs;

use crossterm::event::KeyCode;
use encoding_rs::{EUC_JP, Encoding, SHIFT_JIS, UTF_8};

use super::{Dir, Tui, three};
use crate::app::AppMode;

/// ロケールに頼らず判定できる長さの文章
const TEXT: &str = "日本語の文章です。\r\n設定を変更する\r\n";

fn bytes(encoding: &'static Encoding, text: &str) -> Vec<u8> {
    let (bytes, _, unmappable) = encoding.encode(text);
    assert!(!unmappable);
    bytes.into_owned()
}

#[test]
fn an_edited_file_keeps_its_encoding() {
    // What: 日本語を入力して保存しても、文字コードと改行はそのまま。名前がタイトルに出る。
    for (encoding, label) in [(SHIFT_JIS, "[Shift_JIS]"), (EUC_JP, "[EUC-JP]")] {
        let dir = Dir::new();
        let left = dir.file("left.txt", bytes(encoding, TEXT));
        let right = dir.file("right.txt", TEXT);
        let mut tui = Tui::open(&left, &right);
        let screen = tui.screen(120, 30);
        assert!(screen.contains("日本語の文章"), "{screen}");
        assert_eq!(screen.matches(label).count(), 1, "{screen}");
        assert!(screen.contains("Files are identical"), "{screen}");
        tui.key(KeyCode::Char('i'));
        tui.type_str("追加");
        assert_eq!(tui.save(), [AppMode::SaveLeft]);
        assert_eq!(
            fs::read(&left).unwrap(),
            bytes(encoding, &format!("追加{TEXT}"))
        );
        assert_eq!(fs::read(&right).unwrap(), TEXT.as_bytes());
    }
}

#[test]
fn copied_lines_are_converted_to_the_target() {
    // What: コピーした行は、書き込み先の文字コードになる。
    let changed = TEXT.replace("設定", "表示");
    for (from, to) in [(SHIFT_JIS, UTF_8), (UTF_8, SHIFT_JIS), (EUC_JP, SHIFT_JIS)] {
        let dir = Dir::new();
        let left = dir.file("left.txt", bytes(from, &changed));
        let right = dir.file("right.txt", bytes(to, TEXT));
        let mut tui = Tui::open(&left, &right);
        tui.alt(KeyCode::Right);
        tui.save();
        assert_eq!(fs::read(&left).unwrap(), bytes(from, &changed));
        assert_eq!(fs::read(&right).unwrap(), bytes(to, &changed));
        assert!(!tui.quit_asks());
    }
}

#[test]
fn a_new_file_uses_the_encoding_of_the_other_pane() {
    // What: 存在しないファイルへ全体をコピーすると、同じバイト列になる。
    for content in [
        bytes(SHIFT_JIS, TEXT),
        b"\xef\xbb\xbfa\n".to_vec(),
        b"\xff\xfe\xe5\x65\n\0".to_vec(),
    ] {
        let dir = Dir::new();
        let left = dir.file("left.txt", &content);
        let right = dir.path("right.txt");
        let mut tui = Tui::open(&left, &right);
        tui.alt(KeyCode::Right);
        tui.save();
        assert_eq!(fs::read(&right).unwrap(), content);
    }
}

#[test]
fn an_unmappable_character_is_not_saved() {
    // What: 表せない文字があれば書き込まず、文字を知らせて未保存のまま残る。消せば保存できる。
    let dir = Dir::new();
    let content = bytes(SHIFT_JIS, TEXT);
    let left = dir.file("left.txt", &content);
    let mut tui = Tui::open(&left, &left);
    tui.key(KeyCode::Char('i'));
    tui.type_str("a😀");
    tui.ctrl('s');
    tui.key(KeyCode::Enter);
    assert_eq!(tui.app.mode, AppMode::SaveLeft);
    let screen = tui.screen(120, 30);
    assert!(
        screen.contains("(U+1F600) cannot be written in Shift_JIS"),
        "{screen}"
    );
    assert_eq!(fs::read(&left).unwrap(), content);
    tui.key(KeyCode::Esc);
    assert!(tui.quit_asks());

    tui.key(KeyCode::Char('i'));
    tui.key(KeyCode::Right);
    tui.key(KeyCode::Delete);
    tui.save();
    assert_eq!(
        fs::read(&left).unwrap(),
        bytes(SHIFT_JIS, &format!("a{TEXT}"))
    );
}

#[test]
fn output_keeps_the_encoding_of_the_base() {
    // What: --output にも Base の文字コードで書き、表せない文字があれば書かずに未保存のまま。
    let dir = Dir::new();
    let files = three(&dir, "", "", "");
    fs::write(&files[0], TEXT.replace("設定", "表示")).unwrap();
    fs::write(&files[1], bytes(SHIFT_JIS, TEXT)).unwrap();
    fs::write(&files[2], TEXT.replace("設定", "😀")).unwrap();
    let output = dir.file("merged.txt", "conflict\n");
    let [left, base, right] = &files;
    let mut tui = Tui::open_3way(left, base, right, Some(output.clone()));
    tui.alt(KeyCode::Left);
    tui.ctrl('s');
    assert!(!tui.app.output_saved);
    assert_eq!(fs::read(&output).unwrap(), b"conflict\n");
    tui.ctrl('z');
    tui.alt(KeyCode::Right);
    tui.ctrl('s');
    assert!(tui.app.output_saved);
    assert_eq!(
        fs::read(&output).unwrap(),
        bytes(SHIFT_JIS, &TEXT.replace("設定", "表示"))
    );
}

#[test]
fn the_encoding_survives_saving_an_empty_file() {
    // What: 空にして保存した後、Undo して保存すると元のバイト列に戻る。
    let dir = Dir::new();
    let content = bytes(SHIFT_JIS, "日本語の文章です。\n");
    let left = dir.file("left.txt", &content);
    let right = dir.file("right.txt", "");
    let mut tui = Tui::open(&left, &right);
    tui.alt(KeyCode::Left);
    tui.save();
    assert_eq!(fs::read(&left).unwrap(), b"");
    tui.ctrl('z');
    tui.save();
    assert_eq!(fs::read(&left).unwrap(), content);
}
