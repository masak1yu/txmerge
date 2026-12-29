//! 「コピーして次へ」の後に選ばれる差分

use crossterm::event::{KeyCode, KeyModifiers};

use super::{Dir, Tui, pair, read, three};

const LEFT: &str = "1\nx\n2\ny\n3\n";
const RIGHT: &str = "a\nx\nb\ny\nc\n";

#[test]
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
fn repeating_copy_and_next_copies_everything() {
    // What: 差分の数だけ繰り返すと全部コピーされ、もう一度押しても変わらない。
    for (code, expected) in [(KeyCode::Right, LEFT), (KeyCode::Left, RIGHT)] {
        for modifiers in [
            KeyModifiers::CONTROL,
            KeyModifiers::CONTROL | KeyModifiers::ALT,
        ] {
            let dir = Dir::new();
            let (left, right) = pair(&dir, LEFT, RIGHT);
            let mut tui = Tui::open(&left, &right);
            for _ in 0..4 {
                tui.send(code, modifiers);
            }
            tui.save();
            assert_eq!(read(&left), expected);
            assert_eq!(read(&right), expected);
        }
    }
}

#[test]
fn the_next_diff_is_scrolled_into_view() {
    // What: 次の差分が画面の外にあれば、見える位置までスクロールする。
    let dir = Dir::new();
    let gap = "x\n".repeat(100);
    let (left, right) = pair(&dir, &format!("1\n{gap}FAR\n"), &format!("a\n{gap}b\n"));
    let mut tui = Tui::open(&left, &right);
    assert!(!tui.screen(120, 30).contains("FAR"));
    tui.send(KeyCode::Right, KeyModifiers::CONTROL);
    let screen = tui.screen(120, 30);
    assert!(screen.contains("FAR"), "{screen}");
    assert!(screen.contains("Diffs: 1 | Current: 1/1"), "{screen}");
}
