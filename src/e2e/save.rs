//! 保存するペインと、未保存の印

use std::fs;

use crossterm::event::{KeyCode, KeyModifiers};

use super::{Dir, Tui, pair, read, three};
use crate::app::AppMode;

#[test]
fn nothing_is_written_without_changes() {
    // What: 変更が無ければダイアログを出さず、改行コードなども含めてファイルに触れない。
    for content in ["", "a\r\nb", "a\rb\r", "\n"] {
        let dir = Dir::new();
        let (left, right) = pair(&dir, content, "x\r\n");
        let mut tui = Tui::open(&left, &right);
        assert_eq!(tui.save(), []);
        assert!(tui.screen(120, 30).contains("No changes to save"));
        assert_eq!(read(&left), content);
        assert_eq!(read(&right), "x\r\n");
    }
}

#[test]
fn only_the_changed_pane_is_saved() {
    // What: 変えていない側のダイアログは出ず、そのファイルは CRLF のまま残る。
    let dir = Dir::new();
    let (left, right) = pair(&dir, "a\r\n", "b\n");
    let mut tui = Tui::open(&left, &right);
    tui.alt(KeyCode::Right);
    let screen = tui.screen(120, 30);
    assert_eq!(screen.matches("[*]").count(), 1, "{screen}");
    assert_eq!(tui.save(), [AppMode::SaveRight]);
    assert_eq!(read(&left), "a\r\n");
    assert_eq!(read(&right), "a\n");
    assert!(!tui.quit_asks());
}

#[test]
fn three_way_saves_every_changed_pane() {
    // What: --output 無しの 3-way は、変えたペインを左・中央・右の順に保存する。
    let dir = Dir::new();
    let [left, base, right] = three(&dir, "L\n", "B\n", "B\n");
    let mut tui = Tui::open_3way(&left, &base, &right, None);
    tui.alt(KeyCode::Right);
    assert_eq!(tui.save(), [AppMode::SaveBase]);
    assert_eq!(read(&base), "L\n");
    assert_eq!((read(&left), read(&right)), ("L\n".into(), "B\n".into()));
    assert!(!tui.quit_asks());

    tui.alt(KeyCode::Left);
    tui.click("L ");
    tui.type_str("z");
    assert_eq!(tui.save(), [AppMode::SaveLeft, AppMode::SaveBase]);
    assert_eq!(read(&base), "B\n");
    assert!(read(&left).contains('z'));
}

/// 保存先を `name` に書き換えて確定する
fn save_as(tui: &mut Tui, name: &str) {
    for _ in 0..40 {
        tui.key(KeyCode::Backspace);
    }
    tui.type_str(name);
    tui.key(KeyCode::Enter);
}

#[test]
fn a_failed_save_can_be_retried() {
    // What: 書けなければエラーを出してダイアログに残り、未保存のまま。保存先を直せば保存できる。
    let dir = Dir::new();
    let (left, right) = pair(&dir, "a\n", "b\n");
    let mut tui = Tui::open(&left, &right);
    tui.alt(KeyCode::Right);
    tui.ctrl('s');
    save_as(&mut tui, "no_such_dir/right.txt");
    assert_eq!(tui.app.mode, AppMode::SaveRight);
    let screen = tui.screen(120, 30);
    assert!(screen.contains("Save failed"), "{screen}");
    tui.key(KeyCode::Esc);
    assert!(tui.quit_asks());

    tui.ctrl('s');
    save_as(&mut tui, "other.txt");
    let screen = tui.screen(120, 30);
    assert!(
        screen.contains("Saved") && !screen.contains("failed"),
        "{screen}"
    );
    assert_eq!(read(&dir.path("other.txt")), "a\n");
    assert_eq!(read(&right), "b\n");
    assert!(!tui.quit_asks());
}

#[test]
fn the_mark_follows_the_file_content() {
    // What: 保存後の Undo は未保存、Redo で保存した内容に戻ると未保存でなくなる。
    let dir = Dir::new();
    let (left, right) = pair(&dir, "a\n", "b\n");
    let mut tui = Tui::open(&left, &right);
    tui.alt(KeyCode::Right);
    tui.save();
    tui.ctrl('z');
    assert!(tui.quit_asks());
    tui.ctrl('y');
    assert!(!tui.quit_asks());

    tui.ctrl('z');
    tui.save();
    assert_eq!(read(&right), "b\n");
    assert!(!tui.quit_asks());
}

#[test]
fn output_does_not_cover_the_other_panes() {
    // What: --output に保存しても、左の編集は未保存のまま残る。
    let dir = Dir::new();
    let [left, base, right] = three(&dir, "L\n", "B\n", "R\n");
    let output = dir.path("merged.txt");
    let mut tui = Tui::open_3way(&left, &base, &right, Some(output.clone()));
    tui.key(KeyCode::Char('i'));
    tui.type_str("z");
    tui.key(KeyCode::Esc);
    tui.ctrl('s');
    assert_eq!(read(&output), "B\n");
    assert!(tui.app.output_saved);
    let screen = tui.screen(120, 30);
    assert_eq!(screen.matches("[*]").count(), 1, "{screen}");
}

#[test]
fn closing_a_tab_while_editing_asks_first() {
    // What: 編集中にタブの [x] を押しても、入力が確認なしに失われない。
    let dir = Dir::new();
    let (left, right) = pair(&dir, "a\n", "b\n");
    let mut tui = Tui::open(&left, &right);
    tui.ctrl('t');
    tui.send(KeyCode::PageUp, KeyModifiers::CONTROL);
    tui.key(KeyCode::Char('i'));
    tui.type_str("z");
    tui.click("[x] \u{2502}");
    assert_eq!(tui.app.mode, AppMode::CloseTabConfirm);
    tui.key(KeyCode::Char('s'));
    assert_eq!(tui.confirm_saves(), [AppMode::SaveLeft]);
    assert_eq!(fs::read(&left).unwrap(), b"za\n");
}
