//! 空白・大文字小文字の無視

use crossterm::event::{KeyCode, KeyModifiers};

use super::{Dir, Tui, read, three};

#[test]
fn three_way_follows_the_ignore_options() {
    // What: F9 と Ctrl+I（Tab）で 3-way の差分が減り、もう一度押すと戻る。
    let dir = Dir::new();
    let [left, base, right] = three(&dir, "a  b\nx\nL\n", "a b\nx\nB\n", "A b\nx\nB\n");
    let mut tui = Tui::open_3way(&left, &base, &right, None);
    let shows = |tui: &Tui, text: &str| {
        let screen = tui.screen(120, 30);
        assert!(screen.contains(text), "{text:?} が無い\n{screen}");
    };
    shows(&tui, "Diffs: 2 | Conflicts: 1");
    tui.key(KeyCode::F(9));
    shows(&tui, "Diffs: 2 | Conflicts: 0");
    tui.ctrl('i');
    shows(&tui, "Diffs: 1 | Conflicts: 0");
    tui.key(KeyCode::F(9));
    // 多くの端末で Ctrl+I はこのキーとして届く
    tui.key(KeyCode::Tab);
    shows(&tui, "Diffs: 2 | Conflicts: 1");
}

#[test]
fn copying_keeps_the_original_text() {
    // What: 無視していても、コピーするのは元の行。無視した違いのある行は書き換えない。
    let dir = Dir::new();
    let [left, base, right] = three(
        &dir,
        "A  B\nx\n\nNew  Line\n",
        "a b\nx\n\nold\n",
        "a b\nx\n\nold\n",
    );
    let mut tui = Tui::open_3way(&left, &base, &right, None);
    tui.key(KeyCode::F(9));
    tui.ctrl('i');
    tui.send(KeyCode::Right, KeyModifiers::ALT);
    tui.save();
    assert_eq!(read(&base), "a b\nx\n\nNew  Line\n");
}
