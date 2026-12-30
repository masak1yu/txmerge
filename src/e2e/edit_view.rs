//! 編集中の表示位置。編集中は差分用の空行を出さないので、行の並びが通常の表示と変わる

use crossterm::event::KeyCode;

use super::{Dir, Tui, pair, read, three};

/// 左に無い行が先頭に `ghosts` 行ある組。左は `L0` から `count` 行
fn shifted(ghosts: usize, count: usize) -> (String, String) {
    let ghost: String = (0..ghosts).map(|i| format!("ghost{i}\n")).collect();
    let left: String = (0..count).map(|i| format!("L{i}.\n")).collect();
    (left.clone(), format!("{ghost}{left}"))
}

/// 画面で `text` が左ペインに出ている行
fn row(tui: &Tui, text: &str) -> Option<u16> {
    let _lock = crate::ui::draw_lock();
    let row = tui.draw(120, 30).iter().position(|(line, _)| {
        let left: String = line.chars().take(60).collect();
        left.contains(text)
    });
    row.map(|y| y as u16)
}

#[test]
fn clicking_another_line_while_editing_moves_there() {
    // What: 編集中にクリックした行と文字に移る。2-way でも 3-way でも同じ。
    for three_way in [false, true] {
        let dir = Dir::new();
        let (text, longer) = shifted(3, 5);
        let [left, base, right] = three(&dir, &text, &longer, &longer);
        let mut tui = if three_way {
            Tui::open_3way(&left, &base, &right, None)
        } else {
            Tui::open(&left, &right)
        };
        tui.key(KeyCode::Char('i'));
        // 右端の同じ文字ではなく、左ペインの行を押す
        let y = row(&tui, "L3.").unwrap();
        tui.click_at(7, y);
        tui.type_str("z");
        tui.click_at(6, row(&tui, "L1.").unwrap());
        tui.type_str("y");
        tui.save();
        assert_eq!(read(&left), "L0.\nyL1.\nL2.\nLz3.\nL4.\n");
    }
}

#[test]
fn the_line_stays_in_place_when_editing_starts_and_ends() {
    // What: 編集を始めても終えても、その行は画面の同じ高さにある。
    let dir = Dir::new();
    let (text, longer) = shifted(20, 100);
    let (left, right) = pair(&dir, &text, &longer);
    let mut tui = Tui::open(&left, &right);
    for _ in 0..40 {
        tui.key(KeyCode::Down);
    }
    let y = row(&tui, "L25.").unwrap();
    tui.click_at(6, y);
    assert_eq!(row(&tui, "L25."), Some(y));
    assert_eq!(tui.cursor(120, 30), (6, y));
    tui.key(KeyCode::Esc);
    assert_eq!(row(&tui, "L25."), Some(y));
}

#[test]
fn the_view_follows_the_cursor() {
    // What: カーソルが画面の外へ動いても、カーソルのある行と桁が見える。編集を終えると横の位置は戻る。
    let dir = Dir::new();
    let long = "0123456789".repeat(20);
    let text: String = (0..100).map(|i| format!("L{i}.{long}END\n")).collect();
    let (left, right) = pair(&dir, &text, "x\n");
    let mut tui = Tui::open(&left, &right);
    tui.key(KeyCode::Char('i'));
    for _ in 0..60 {
        tui.key(KeyCode::Down);
        tui.screen(120, 30);
    }
    let y = row(&tui, "L60.").unwrap();
    assert_eq!(tui.cursor(120, 30).1, y);
    tui.key(KeyCode::End);
    assert!(row(&tui, "END").is_some());
    tui.type_str("z");
    assert!(tui.screen(120, 30).contains("ENDz"));
    for _ in 0..60 {
        tui.key(KeyCode::Up);
    }
    tui.key(KeyCode::Home);
    assert!(row(&tui, "L0.0123").is_some());
    tui.key(KeyCode::End);
    tui.key(KeyCode::Esc);
    assert!(row(&tui, "L0.0123").is_some());
}
