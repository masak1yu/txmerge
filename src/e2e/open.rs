//! 「開く」の途中で取り消しても、元のタブが変わらない

use std::fs;
use std::path::Path;

use crossterm::event::{KeyCode, KeyModifiers};

use super::{Dir, Tui, pair, read, three};
use crate::app::AppMode;

/// ファイル選択ダイアログで `path` を選ぶ
pub(super) fn select(tui: &mut Tui, path: &Path) {
    let browser = tui.app.file_browser.as_mut().unwrap();
    // 最初の表示はテストを動かした場所なので、一時ディレクトリへ移す
    browser.current_dir = path.parent().unwrap().into();
    browser.read_dir();
    let name = path.file_name().unwrap().to_str().unwrap();
    let at = browser.entries.iter().position(|e| e.name == name).unwrap();
    for _ in 0..at {
        tui.key(KeyCode::Down);
    }
    tui.key(KeyCode::Enter);
}

/// タイトルと内容が見えていて、変更が無い
fn assert_shows(tui: &Tui, texts: &[&str]) {
    // 一時ディレクトリの長いパスがタイトルで切れない幅にする
    let screen = tui.screen(500, 30);
    for text in texts {
        assert!(screen.contains(text), "{text:?} が無い\n{screen}");
    }
    assert!(!tui.app.any_unsaved());
}

#[test]
fn cancelling_open_keeps_a_two_way_tab() {
    // What: 2-way で 3-way を選び、どの段階で Esc・[x] を押しても、元の 2-way のまま。
    for selected in 0..=2 {
        for by_mouse in [false, true] {
            let dir = Dir::new();
            let (left, right) = pair(&dir, "LL\n", "RR\n");
            let other = dir.file("other.txt", "OO\n");
            let mut tui = Tui::open(&left, &right);
            tui.key(KeyCode::Char('o'));
            tui.key(KeyCode::Char('3'));
            for _ in 0..selected {
                select(&mut tui, &other);
            }
            if by_mouse {
                tui.click("[x]");
            } else {
                tui.key(KeyCode::Esc);
            }
            assert_eq!(tui.app.mode, AppMode::Normal);
            assert_shows(&tui, &["left.txt", "right.txt", "LL", "RR", "Diffs: 1"]);
            assert!(!tui.screen(500, 30).contains("(middle)"));
        }
    }
}

#[test]
fn cancelling_open_keeps_a_three_way_tab() {
    // What: 3-way で 2-way を選んで取り消しても、3-way のまま。
    let dir = Dir::new();
    let [left, base, right] = three(&dir, "LL\n", "BB\n", "RR\n");
    let mut tui = Tui::open_3way(&left, &base, &right, None);
    tui.key(KeyCode::Char('o'));
    tui.key(KeyCode::Char('2'));
    tui.key(KeyCode::Esc);
    assert_shows(&tui, &["base.txt", "BB", "3-way | Diffs: 1"]);
}

#[test]
fn a_cancelled_selection_is_not_overwritten() {
    // What: 左だけ選んで取り消した後に保存しても、選んだファイルに前の内容を書かない。
    let dir = Dir::new();
    let (left, right) = pair(&dir, "a\n", "b\n");
    let other = dir.file("other.txt", "keep\n");
    let mut tui = Tui::open(&left, &right);
    tui.key(KeyCode::Char('o'));
    tui.key(KeyCode::Char('2'));
    select(&mut tui, &other);
    tui.key(KeyCode::Esc);
    tui.alt(KeyCode::Left);
    tui.save();
    assert_eq!(read(&other), "keep\n");
    assert_eq!(read(&left), "b\n");
}

#[test]
fn selected_files_are_opened() {
    // What: 2-way は左右、3-way は左・中央・右の順に選んだファイルが開く。
    let dir = Dir::new();
    let [left, base, right] = three(&dir, "LL\n", "BB\n", "RR\n");
    let mut tui = Tui::open(&right, &right);
    tui.key(KeyCode::Char('o'));
    tui.key(KeyCode::Char('3'));
    for path in [&left, &base, &right] {
        select(&mut tui, path);
    }
    assert_shows(&tui, &["LL", "BB", "RR", "3-way | Diffs: 1"]);
    tui.key(KeyCode::Char('o'));
    tui.key(KeyCode::Char('2'));
    for path in [&left, &right] {
        select(&mut tui, path);
    }
    assert_shows(&tui, &["LL", "RR", "Diffs: 1 | Current: 1/1"]);
}

#[test]
fn closing_the_new_dialog_does_not_affect_the_next_open() {
    // What: New を [x] で閉じた後の「開く」は、空のタブを作らずファイル選択に進む。
    let dir = Dir::new();
    let (left, right) = pair(&dir, "a\n", "b\n");
    let mut tui = Tui::open(&left, &right);
    tui.click("New");
    tui.click("[x]");
    tui.key(KeyCode::Char('o'));
    tui.key(KeyCode::Char('2'));
    assert_eq!(tui.app.mode, AppMode::OpenLeft);
    assert_eq!(tui.app.tabs.len(), 1);
}

#[test]
fn a_dialog_blocks_clicks_on_the_tab_bar() {
    // What: 保存ダイアログ中に他のタブを押しても切り替わらず、別のタブの内容を書かない。
    let dir = Dir::new();
    let (left, right) = pair(&dir, "a\n", "b\n");
    let mut tui = Tui::open(&left, &right);
    tui.alt(KeyCode::Right);
    tui.ctrl('t');
    tui.send(KeyCode::PageUp, KeyModifiers::CONTROL);
    tui.ctrl('s');
    tui.click("New");
    assert_eq!(tui.app.active_tab, 0);
    assert_eq!(tui.app.mode, AppMode::SaveRight);
    tui.key(KeyCode::Enter);
    assert_eq!(read(&right), "a\n");
}

#[test]
fn files_can_be_opened_from_a_dir_compare_tab() {
    // What: フォルダ比較のタブでツールバーの Open から開くと、ファイルの比較が表示される。
    let dir = Dir::new();
    let (left, right) = pair(&dir, "LL\n", "RR\n");
    fs::create_dir(dir.path("l")).unwrap();
    let mut tui = Tui::open_dirs(&dir.path("l"), &dir.path("l"));
    tui.click("Open");
    tui.key(KeyCode::Char('2'));
    select(&mut tui, &left);
    select(&mut tui, &right);
    assert_shows(&tui, &["LL", "RR", "Diffs: 1"]);
}

#[test]
fn refreshing_a_dir_compare_rescans_the_folders() {
    // What: フォルダ比較でツールバーの Ref を押すと、増えたファイルが一覧に出る。
    let dir = Dir::new();
    dir.file("l/a.txt", "a\n");
    dir.file("r/a.txt", "a\n");
    let mut tui = Tui::open_dirs(&dir.path("l"), &dir.path("r"));
    dir.file("l/added.txt", "a\n");
    tui.click("Ref");
    assert_shows(&tui, &["a.txt", "added.txt", "Refreshed from disk"]);
}

#[test]
fn opening_from_an_unsaved_tab_keeps_the_changes() {
    // What: 未保存のタブから開くと新しいタブに出て、元のタブの変更は残り、保存できる。
    for three_way in [false, true] {
        let dir = Dir::new();
        let (left, right) = pair(&dir, "a\n", "b\n");
        let other = dir.file("other.txt", "OO\n");
        let mut tui = Tui::open(&left, &right);
        tui.alt(KeyCode::Right);
        tui.key(KeyCode::Char('o'));
        tui.key(KeyCode::Char(if three_way { '3' } else { '2' }));
        for _ in 0..if three_way { 3 } else { 2 } {
            select(&mut tui, &other);
        }
        assert_eq!((tui.app.tabs.len(), tui.app.active_tab), (2, 1));
        assert!(tui.screen(120, 30).contains("OO"));
        assert!(tui.quit_asks());

        tui.send(KeyCode::PageUp, KeyModifiers::CONTROL);
        assert_eq!(tui.save(), [AppMode::SaveRight]);
        assert_eq!(read(&right), "a\n");
        assert_eq!(read(&other), "OO\n");
    }
}

#[test]
fn opening_from_a_saved_tab_reuses_it() {
    // What: 変更が無い、または保存済みなら、同じタブで開く。
    let dir = Dir::new();
    let (left, right) = pair(&dir, "a\n", "b\n");
    let mut tui = Tui::open(&left, &right);
    tui.alt(KeyCode::Right);
    tui.save();
    tui.key(KeyCode::Char('o'));
    tui.key(KeyCode::Char('2'));
    select(&mut tui, &left);
    select(&mut tui, &right);
    assert_eq!(tui.app.tabs.len(), 1);
}
