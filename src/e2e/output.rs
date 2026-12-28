//! `--output` に書くのは、起動時に開いた 3-way のタブだけ

use std::path::PathBuf;

use crossterm::event::{KeyCode, KeyModifiers};

use super::open::select;
use super::{Dir, Tui, read, three};
use crate::app::AppMode;

const CONFLICT: &str = "conflict\n";

fn mergetool(dir: &Dir) -> (Tui, [PathBuf; 3], PathBuf) {
    let files = three(dir, "L\n", "B\n", "R\n");
    let output = dir.file("merged.txt", CONFLICT);
    let tui = Tui::open_3way(&files[0], &files[1], &files[2], Some(output.clone()));
    (tui, files, output)
}

#[test]
fn a_new_tab_does_not_write_the_output() {
    // What: 新しいタブの Ctrl+S は出力先に書かず、マージ中のタブに戻れば書ける。
    let dir = Dir::new();
    let (mut tui, _, output) = mergetool(&dir);
    assert!(tui.screen(200, 30).contains("mergetool"));
    tui.ctrl('t');
    assert!(!tui.screen(200, 30).contains("mergetool"));
    assert_eq!(tui.save(), []);
    assert_eq!(read(&output), CONFLICT);
    assert!(!tui.app.output_saved);

    tui.send(KeyCode::PageUp, KeyModifiers::CONTROL);
    tui.alt(KeyCode::Right);
    tui.ctrl('s');
    assert_eq!(read(&output), "L\n");
    assert!(tui.app.output_saved);
}

#[test]
fn opening_files_leaves_the_merge_tab() {
    // What: マージ中のタブから開くと、変更が無くても新しいタブに出て、保存はそのファイルに書く。
    let dir = Dir::new();
    let (mut tui, [left, _, right], output) = mergetool(&dir);
    tui.key(KeyCode::Char('o'));
    tui.key(KeyCode::Char('2'));
    select(&mut tui, &left);
    select(&mut tui, &right);
    assert_eq!(tui.app.tabs.len(), 2);
    tui.alt(KeyCode::Right);
    assert_eq!(tui.save(), [AppMode::SaveRight]);
    assert_eq!(read(&right), "L\n");
    assert_eq!(read(&output), CONFLICT);
    assert!(!tui.app.output_saved);
}

#[test]
fn refreshing_keeps_the_output() {
    // What: F5 で読み直しても、保存先は出力先のまま。
    let dir = Dir::new();
    let (mut tui, _, output) = mergetool(&dir);
    tui.key(KeyCode::F(5));
    tui.ctrl('s');
    assert_eq!(read(&output), "B\n");
}

#[test]
fn quitting_asks_about_other_tabs() {
    // What: マージ中のタブの変更では確認せず、他のタブが未保存なら確認し、そのタブを保存する。
    let dir = Dir::new();
    let (mut tui, [left, _, right], output) = mergetool(&dir);
    tui.key(KeyCode::Char('o'));
    tui.key(KeyCode::Char('2'));
    select(&mut tui, &left);
    select(&mut tui, &right);
    tui.alt(KeyCode::Right);
    tui.send(KeyCode::PageUp, KeyModifiers::CONTROL);
    tui.alt(KeyCode::Left);
    assert!(tui.quit_asks());
    tui.ctrl('q');
    tui.key(KeyCode::Char('s'));
    assert_eq!(tui.confirm_saves(), [AppMode::SaveRight]);
    assert_eq!(read(&right), "L\n");
    assert_eq!(read(&output), CONFLICT);
    assert!(!tui.quit_asks());
    assert!(!tui.app.output_saved);
}

#[test]
fn closing_the_merge_tab_leaves_the_output_unsaved() {
    // What: マージ中のタブを閉じると、残ったタブの保存は出力先に書かれず、未解決のままになる。
    let dir = Dir::new();
    let (mut tui, _, output) = mergetool(&dir);
    tui.ctrl('t');
    tui.send(KeyCode::PageUp, KeyModifiers::CONTROL);
    tui.ctrl('w');
    assert_eq!(tui.app.tabs.len(), 1);
    tui.save();
    tui.ctrl('q');
    assert!(tui.app.should_quit);
    assert_eq!(read(&output), CONFLICT);
    assert!(!tui.app.output_saved);
}
