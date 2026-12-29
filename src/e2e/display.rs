//! タブ・全角・制御文字の表示と、カーソル・クリックの位置

use crossterm::event::KeyCode;

use super::{Dir, Tui, pair, read, three};

/// 画面で `text` が始まる桁と行
fn position(tui: &Tui, text: &str) -> (u16, u16) {
    let _lock = crate::ui::draw_lock();
    tui.draw(120, 30)
        .iter()
        .enumerate()
        .find_map(|(y, (line, columns))| {
            let at = line.find(text)?;
            Some((columns.iter().find(|c| c.0 == at)?.1, y as u16))
        })
        .unwrap()
}

#[test]
fn tabs_are_shown_as_spaces_and_saved_as_tabs() {
    // What: 2-way・3-way・編集中のどれでもタブは空白で描かれ、保存するとタブのまま。
    let text = "a\tb = 1;\n\tc\n";
    let dir = Dir::new();
    let [left, base, right] = three(&dir, &text.replace('1', "2"), text, text);
    for tui in [
        Tui::open(&left, &right),
        Tui::open_3way(&left, &base, &right, None),
    ] {
        let screen = tui.screen(120, 30);
        assert!(!screen.contains('\t'));
        for shown in ["a   b = 1;", "a   b = 2;", " 2     c"] {
            assert!(screen.contains(shown), "{shown:?} が無い\n{screen}");
        }
    }
    let mut tui = Tui::open(&left, &right);
    tui.key(KeyCode::Char('i'));
    tui.type_str("z");
    let screen = tui.screen(120, 30);
    assert!(screen.contains("za  b = 2;"), "{screen}");
    tui.save();
    assert_eq!(read(&left), "za\tb = 2;\n\tc\n");
}

#[test]
fn the_cursor_is_on_the_character() {
    // What: タブ・全角・制御文字の後ろでも、カーソルは次の文字の上にある。横スクロール中も同じ。
    let dir = Dir::new();
    let (left, right) = pair(&dir, "a\tあ\x1bXY\n", "b\n");
    for scrolled in [false, true] {
        let mut tui = Tui::open(&left, &right);
        if scrolled {
            tui.key(KeyCode::Right);
        }
        tui.key(KeyCode::Char('i'));
        for _ in 0..4 {
            tui.key(KeyCode::Right);
        }
        assert_eq!(tui.cursor(120, 30), position(&tui, "XY"));
    }
}

#[test]
fn clicks_select_the_clicked_character() {
    // What: タブ・全角の後ろや横スクロール中でも、クリックした文字の前に入力される。
    for scrolled in [false, true] {
        for three_way in [false, true] {
            let dir = Dir::new();
            let [left, base, right] = three(&dir, "a\t日本語XY\n", "b\n", "c\n");
            let mut tui = if three_way {
                Tui::open_3way(&left, &base, &right, None)
            } else {
                Tui::open(&left, &right)
            };
            if scrolled {
                tui.key(KeyCode::Right);
            }
            tui.click("XY");
            tui.type_str("z");
            tui.save();
            assert_eq!(read(&left), "a\t日本語zXY\n");
        }
    }
}

#[test]
fn control_characters_do_not_reach_the_terminal() {
    // What: ファイルの中のエスケープシーケンスは記号で表示され、保存しても変わらない。
    let dir = Dir::new();
    let text = "\x1b[31mred\x07\n\u{9b}2J\n";
    let (left, right) = pair(&dir, text, "x\n");
    let mut tui = Tui::open(&left, &right);
    let screen = tui.screen(120, 30);
    assert!(screen.contains("␛[31mred␇"), "{screen}");
    assert!(!screen.chars().any(|c| c != '\n' && c.is_control()));
    tui.click("AllSel");
    tui.alt(KeyCode::Right);
    tui.save();
    assert_eq!(read(&right), text);
}
