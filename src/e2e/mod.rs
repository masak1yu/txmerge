//! キー入力・マウス操作から、保存されるファイル・画面までを通すテスト

mod copy_next;
mod display;
mod edit_view;
mod encodings;
mod ignore;
mod line_endings;
mod open;
mod output;
mod render;
mod save;
mod unreadable;

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};

use crossterm::event::MouseEventKind;
use crossterm::event::{Event, KeyCode, KeyEvent, KeyModifiers, MouseButton, MouseEvent};
use ratatui::Terminal;
use ratatui::backend::TestBackend;
use unicode_width::UnicodeWidthStr;

use crate::app::{App, AppMode};
use crate::{events, ui};

/// テストごとの一時ディレクトリ
struct Dir(PathBuf);

impl Dir {
    fn new() -> Self {
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let n = NEXT.fetch_add(1, Ordering::Relaxed);
        let path = std::env::temp_dir().join(format!("txm-e2e-{}-{n}", std::process::id()));
        let _ = fs::remove_dir_all(&path);
        fs::create_dir(&path).unwrap();
        Self(path)
    }

    fn path(&self, name: &str) -> PathBuf {
        self.0.join(name)
    }

    fn file(&self, name: &str, content: impl AsRef<[u8]>) -> PathBuf {
        let path = self.path(name);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(&path, content).unwrap();
        path
    }
}

impl Drop for Dir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

/// ファイルの中身。文字列にして失敗時に読めるようにする
fn read(path: &Path) -> String {
    String::from_utf8(fs::read(path).unwrap()).unwrap()
}

struct Tui {
    app: App,
}

impl Tui {
    fn open(left: &Path, right: &Path) -> Self {
        let mut app = App::new();
        app.open_files(left.into(), right.into());
        Self { app }
    }

    fn open_3way(left: &Path, base: &Path, right: &Path, output: Option<PathBuf>) -> Self {
        let mut app = App::new();
        app.open_files_3way(left.into(), base.into(), right.into());
        if let Some(output) = output {
            app.set_output(output);
        }
        Self { app }
    }

    fn open_dirs(left: &Path, right: &Path) -> Self {
        let mut app = App::new();
        app.open_dirs(left.into(), right.into());
        Self { app }
    }

    fn send(&mut self, code: KeyCode, modifiers: KeyModifiers) {
        events::handle_event(&mut self.app, Event::Key(KeyEvent::new(code, modifiers)));
    }

    fn key(&mut self, code: KeyCode) {
        self.send(code, KeyModifiers::NONE);
    }

    fn ctrl(&mut self, c: char) {
        self.send(KeyCode::Char(c), KeyModifiers::CONTROL);
    }

    fn alt(&mut self, code: KeyCode) {
        self.send(code, KeyModifiers::ALT);
    }

    fn type_str(&mut self, text: &str) {
        for c in text.chars() {
            self.key(KeyCode::Char(c));
        }
    }

    /// Ctrl+S して、出てくる保存ダイアログをすべて Enter で確定する
    fn save(&mut self) -> Vec<AppMode> {
        self.ctrl('s');
        self.confirm_saves()
    }

    /// 確定したダイアログを順に返す
    fn confirm_saves(&mut self) -> Vec<AppMode> {
        let mut dialogs = Vec::new();
        while self.app.mode != AppMode::Normal {
            dialogs.push(self.app.mode.clone());
            assert!(dialogs.len() <= 3, "{dialogs:?}");
            self.key(KeyCode::Enter);
        }
        dialogs
    }

    /// Ctrl+Q で確認が出る（未保存の扱い）なら true。確認は取り消す
    fn quit_asks(&mut self) -> bool {
        self.ctrl('q');
        let asked = self.app.mode == AppMode::SaveConfirm;
        assert_ne!(asked, self.app.should_quit);
        if asked {
            self.key(KeyCode::Esc);
        }
        asked
    }

    /// 画面の各行を (行の文字列, 各文字の開始バイトと桁) にする
    fn draw(&self, width: u16, height: u16) -> Vec<(String, Vec<(usize, u16)>)> {
        let mut terminal = Terminal::new(TestBackend::new(width, height)).unwrap();
        terminal.draw(|f| ui::draw(f, &self.app)).unwrap();
        let buffer = terminal.backend().buffer();
        (0..height)
            .map(|y| {
                let (mut line, mut columns, mut x) = (String::new(), Vec::new(), 0);
                while x < width {
                    let symbol = buffer[(x, y)].symbol();
                    columns.push((line.len(), x));
                    line.push_str(symbol);
                    // 全角文字の後ろの空きセルは読み飛ばす
                    x += (symbol.width() as u16).max(1);
                }
                (line, columns)
            })
            .collect()
    }

    fn screen(&self, width: u16, height: u16) -> String {
        let _lock = ui::draw_lock();
        let lines: Vec<String> = self.draw(width, height).into_iter().map(|l| l.0).collect();
        lines.join("\n")
    }

    /// カーソルの桁と行
    fn cursor(&self, width: u16, height: u16) -> (u16, u16) {
        let _lock = ui::draw_lock();
        let mut terminal = Terminal::new(TestBackend::new(width, height)).unwrap();
        terminal.draw(|f| ui::draw(f, &self.app)).unwrap();
        let position = terminal.get_cursor_position().unwrap();
        (position.x, position.y)
    }

    /// 画面上の文字列（複数あれば最後のもの）を左クリックする
    fn click(&mut self, text: &str) {
        // 描画からクリックの処理まで、当たり判定を他のテストに書き換えさせない
        let _lock = ui::draw_lock();
        let (column, row) = self
            .draw(120, 30)
            .iter()
            .enumerate()
            .rev()
            .find_map(|(y, (line, columns))| {
                let at = line.rfind(text)?;
                let x = columns.iter().find(|c| c.0 == at)?.1;
                Some((x, y as u16))
            })
            .unwrap_or_else(|| panic!("画面に {text:?} が無い"));
        self.press(column, row);
    }

    /// 画面の位置を左クリックする
    fn click_at(&mut self, column: u16, row: u16) {
        let _lock = ui::draw_lock();
        self.draw(120, 30);
        self.press(column, row);
    }

    fn press(&mut self, column: u16, row: u16) {
        events::handle_event(
            &mut self.app,
            Event::Mouse(MouseEvent {
                kind: MouseEventKind::Down(MouseButton::Left),
                column,
                row,
                modifiers: KeyModifiers::NONE,
            }),
        );
    }
}

/// 変更・左だけの行・右だけの行を 1 件ずつ持つ組
const LEFT: &str = "a\nL1\nb\nonly\nc\n";
const RIGHT: &str = "a\nR1\nb\nc\nextra\n";

fn pair(dir: &Dir, left: &str, right: &str) -> (PathBuf, PathBuf) {
    (dir.file("left.txt", left), dir.file("right.txt", right))
}

fn three(dir: &Dir, left: &str, base: &str, right: &str) -> [PathBuf; 3] {
    [
        dir.file("left.txt", left),
        dir.file("base.txt", base),
        dir.file("right.txt", right),
    ]
}

#[test]
fn copy_to_right_is_saved() {
    // What: Alt+→ は現在の差分だけを右へ写し、繰り返すと右が左と同じになる。
    let dir = Dir::new();
    let (left, right) = pair(&dir, LEFT, RIGHT);
    let mut tui = Tui::open(&left, &right);
    tui.alt(KeyCode::Right);
    tui.save();
    assert_eq!(read(&left), LEFT);
    assert_eq!(read(&right), "a\nL1\nb\nc\nextra\n");

    tui.alt(KeyCode::Right);
    tui.alt(KeyCode::Right);
    tui.save();
    assert_eq!(read(&left), LEFT);
    assert_eq!(read(&right), LEFT);
}

#[test]
fn copy_to_left_is_saved() {
    // What: Alt+← は現在の差分だけを左へ写し、繰り返すと左が右と同じになる。
    let dir = Dir::new();
    let (left, right) = pair(&dir, LEFT, RIGHT);
    let mut tui = Tui::open(&left, &right);
    tui.alt(KeyCode::Left);
    tui.save();
    assert_eq!(read(&left), "a\nR1\nb\nonly\nc\n");
    assert_eq!(read(&right), RIGHT);

    tui.alt(KeyCode::Left);
    tui.alt(KeyCode::Left);
    tui.save();
    assert_eq!(read(&left), RIGHT);
    assert_eq!(read(&right), RIGHT);
}

#[test]
fn copy_uses_the_selected_diff() {
    // What: n で選んだ差分がコピーされる。
    let dir = Dir::new();
    let (left, right) = pair(&dir, LEFT, RIGHT);
    let mut tui = Tui::open(&left, &right);
    tui.key(KeyCode::Char('n'));
    tui.alt(KeyCode::Right);
    tui.save();
    assert_eq!(read(&right), "a\nR1\nb\nonly\nc\nextra\n");
}

#[test]
fn copy_and_next_on_the_last_diff() {
    // What: 最後の差分で「コピーして次へ」をしても、その差分だけがコピーされる。
    let dir = Dir::new();
    let (left, right) = pair(&dir, "1\nx\n2\n", "a\nx\nb\n");
    let mut tui = Tui::open(&left, &right);
    tui.key(KeyCode::Char('n'));
    tui.send(KeyCode::Right, KeyModifiers::CONTROL);
    tui.save();
    assert_eq!(read(&right), "a\nx\n2\n");
}

#[test]
fn three_way_copy_and_next_moves_past_a_remaining_diff() {
    // What: コピー後も右との差分が残る場合、「コピーして次へ」は 2 件目へ進む。
    let dir = Dir::new();
    let [left, base, right] = three(&dir, "1\nx\n2\n", "a\nx\nb\n", "a\nx\nb\n");
    let output = dir.path("merged.txt");
    let mut tui = Tui::open_3way(&left, &base, &right, Some(output.clone()));
    tui.send(KeyCode::Right, KeyModifiers::CONTROL);
    tui.alt(KeyCode::Right);
    tui.ctrl('s');
    assert_eq!(read(&output), "1\nx\n2\n");
}

#[test]
fn all_select_copies_every_diff() {
    // What: AllSel の後のコピーは全差分を写し、左右の向きが保たれる。
    for (code, expected) in [(KeyCode::Right, LEFT), (KeyCode::Left, RIGHT)] {
        let dir = Dir::new();
        let (left, right) = pair(&dir, LEFT, RIGHT);
        let mut tui = Tui::open(&left, &right);
        tui.click("AllSel");
        tui.alt(code);
        tui.save();
        assert_eq!(read(&left), expected);
        assert_eq!(read(&right), expected);
    }
}

#[test]
fn typed_text_is_saved() {
    // What: 日本語の入力・Enter・Backspace・行の結合が、保存したファイルに反映される。
    let dir = Dir::new();
    let (left, right) = pair(&dir, "abc\ndef\n", "abc\n");
    let mut tui = Tui::open(&left, &right);
    tui.key(KeyCode::Char('i'));
    tui.type_str("日本語");
    tui.key(KeyCode::Backspace);
    tui.key(KeyCode::Enter);
    tui.key(KeyCode::Down);
    tui.key(KeyCode::Home);
    tui.key(KeyCode::Backspace);
    // 編集中の Ctrl+S は確定してから保存する
    tui.save();
    assert_eq!(read(&left), "日本\nabcdef\n");
    assert_eq!(read(&right), "abc\n");
}

#[test]
fn click_edits_the_clicked_pane() {
    // What: 右ペインをクリックした位置に入力でき、右のファイルだけが変わる。
    let dir = Dir::new();
    let (left, right) = pair(&dir, "left\n", "right\n");
    let mut tui = Tui::open(&left, &right);
    // タイトルの right.txt ではなく本文の行
    tui.click("ght");
    assert_eq!(tui.app.mode, AppMode::Editing);
    tui.type_str("あ");
    tui.key(KeyCode::Esc);
    tui.save();
    assert_eq!(read(&left), "left\n");
    assert_eq!(read(&right), "riあght\n");
}

#[test]
fn undo_and_redo_are_saved() {
    // What: Undo 後は元の内容、Redo 後はコピー後の内容が保存される。
    let dir = Dir::new();
    let (left, right) = pair(&dir, "a\n", "b\n");
    let mut tui = Tui::open(&left, &right);
    tui.alt(KeyCode::Right);
    tui.ctrl('z');
    tui.save();
    assert_eq!((read(&left), read(&right)), ("a\n".into(), "b\n".into()));

    tui.ctrl('y');
    tui.save();
    assert_eq!((read(&left), read(&right)), ("a\n".into(), "a\n".into()));
}

#[test]
fn undo_while_editing_reverts_the_input() {
    // What: 編集中の Ctrl+Z は入力を取り消し、未保存でなくなる。
    let dir = Dir::new();
    let (left, right) = pair(&dir, "a\n", "a\n");
    let mut tui = Tui::open(&left, &right);
    tui.key(KeyCode::Char('i'));
    tui.type_str("xyz");
    tui.ctrl('z');
    assert!(!tui.quit_asks());
    assert_eq!(read(&left), "a\n");
}

#[test]
fn cancelled_save_writes_nothing() {
    // What: 左の保存ダイアログを Esc か [x] で閉じると、どちらも書かれず未保存のまま。
    for close_by_mouse in [false, true] {
        let dir = Dir::new();
        let (left, right) = pair(&dir, "a\n", "b\n");
        let mut tui = Tui::open(&left, &right);
        tui.alt(KeyCode::Right);
        tui.ctrl('s');
        if close_by_mouse {
            tui.click("[x]");
        } else {
            tui.key(KeyCode::Esc);
        }
        assert_eq!(tui.app.mode, AppMode::Normal);
        assert_eq!((read(&left), read(&right)), ("a\n".into(), "b\n".into()));
        assert!(tui.quit_asks());
    }
}

#[test]
fn cancel_on_the_right_dialog_keeps_the_right_file() {
    // What: 右の保存を Esc で止めると、右は書かれず未保存のまま。
    let dir = Dir::new();
    let (left, right) = pair(&dir, "1\nx\n2\n", "a\nx\nb\n");
    let mut tui = Tui::open(&left, &right);
    tui.alt(KeyCode::Left);
    tui.alt(KeyCode::Right);
    tui.ctrl('s');
    tui.key(KeyCode::Enter);
    assert_eq!(tui.app.mode, AppMode::SaveRight);
    tui.key(KeyCode::Esc);
    assert_eq!(read(&left), "a\nx\n2\n");
    assert_eq!(read(&right), "a\nx\nb\n");
    assert!(tui.quit_asks());
    assert_eq!(tui.save(), [AppMode::SaveRight]);
    assert_eq!(read(&right), "a\nx\n2\n");
    assert!(!tui.quit_asks());
}

#[test]
fn three_way_copy_is_saved_to_output() {
    // What: Alt+→ は左、Alt+← は右を Base に写し、Ctrl+S で output に書く。
    for (code, expected) in [(KeyCode::Right, "a\nL\nc\n"), (KeyCode::Left, "a\nR\nc\n")] {
        let dir = Dir::new();
        let [left, base, right] = three(&dir, "a\nL\nc\n", "a\nB\nc\n", "a\nR\nc\n");
        let output = dir.path("merged.txt");
        let mut tui = Tui::open_3way(&left, &base, &right, Some(output.clone()));
        tui.alt(code);
        tui.ctrl('s');
        assert_eq!(tui.app.mode, AppMode::Normal);
        assert!(tui.app.output_saved);
        assert_eq!(read(&output), expected);
        assert_eq!(read(&left), "a\nL\nc\n");
        assert_eq!(read(&base), "a\nB\nc\n");
        assert_eq!(read(&right), "a\nR\nc\n");
    }
}

#[test]
fn three_way_copies_added_and_removed_lines() {
    // What: 追加行と削除行も Base に反映される。
    for (left_text, base_text) in [("a\nnew\nb\n", "a\nb\n"), ("a\nb\n", "a\nold\nb\n")] {
        let dir = Dir::new();
        let [left, base, right] = three(&dir, left_text, base_text, base_text);
        let output = dir.path("merged.txt");
        let mut tui = Tui::open_3way(&left, &base, &right, Some(output.clone()));
        tui.alt(KeyCode::Right);
        tui.ctrl('s');
        assert_eq!(read(&output), left_text);
    }
}

#[test]
fn three_way_all_select_replaces_the_base() {
    // What: 3-way の AllSel は Base 全体を左か右の内容にする。
    let (left_text, right_text) = ("L1\nx\nL2\n", "R1\nx\nR2\n");
    for (code, expected) in [(KeyCode::Right, left_text), (KeyCode::Left, right_text)] {
        let dir = Dir::new();
        let [left, base, right] = three(&dir, left_text, "B1\nx\nB2\n", right_text);
        let output = dir.path("merged.txt");
        let mut tui = Tui::open_3way(&left, &base, &right, Some(output.clone()));
        tui.click("AllSel");
        tui.alt(code);
        tui.ctrl('s');
        assert_eq!(read(&output), expected);
    }
}

#[test]
fn quitting_mergetool_without_saving_writes_nothing() {
    // What: --output 指定中の Ctrl+Q は確認なしで終わり、output は作られない。
    let dir = Dir::new();
    let [left, base, right] = three(&dir, "L\n", "B\n", "B\n");
    let output = dir.path("merged.txt");
    let mut tui = Tui::open_3way(&left, &base, &right, Some(output.clone()));
    tui.alt(KeyCode::Right);
    tui.ctrl('q');
    assert!(tui.app.should_quit);
    assert!(!tui.app.output_saved);
    assert!(!output.exists());
}

#[test]
fn failed_output_save_keeps_unsaved() {
    // What: output に書けないときはエラーを出し、保存済みにしない。
    let dir = Dir::new();
    let [left, base, right] = three(&dir, "L\n", "B\n", "B\n");
    let output = dir.path("no_such_dir").join("merged.txt");
    let mut tui = Tui::open_3way(&left, &base, &right, Some(output));
    tui.alt(KeyCode::Right);
    tui.ctrl('s');
    assert!(!tui.app.output_saved);
    let screen = tui.screen(120, 30);
    assert!(screen.contains("Save failed"), "{screen}");
    assert!(screen.contains("[*]"), "{screen}");
}

#[test]
fn quit_without_changes_is_immediate() {
    // What: 変更が無ければ Ctrl+Q は確認なしで終わる。
    let dir = Dir::new();
    let (left, right) = pair(&dir, "a\n", "b\n");
    assert!(!Tui::open(&left, &right).quit_asks());
}

#[test]
fn quit_confirmation_can_cancel_discard_or_save() {
    // What: 未保存の終了確認は、取り消し・破棄・保存のそれぞれで動く。
    let dir = Dir::new();
    let (left, right) = pair(&dir, "a\n", "b\n");
    let mut tui = Tui::open(&left, &right);
    tui.alt(KeyCode::Right);
    for cancel in [KeyCode::Char('c'), KeyCode::Esc] {
        tui.ctrl('q');
        assert_eq!(tui.app.mode, AppMode::SaveConfirm);
        tui.key(cancel);
        assert_eq!(tui.app.mode, AppMode::Normal);
        assert!(!tui.app.should_quit);
    }
    tui.ctrl('q');
    tui.key(KeyCode::Char('d'));
    assert!(tui.app.should_quit);
    assert_eq!(read(&right), "b\n");

    let mut tui = Tui::open(&left, &right);
    tui.alt(KeyCode::Right);
    tui.ctrl('q');
    tui.key(KeyCode::Char('s'));
    tui.confirm_saves();
    assert_eq!(read(&right), "a\n");
    assert!(!tui.quit_asks());
}

#[test]
fn closing_an_unsaved_tab_asks_first() {
    // What: Ctrl+W でもタブの [x] でも確認が出て、取り消し・破棄・保存ができる。
    for by_mouse in [false, true] {
        let dir = Dir::new();
        let (left, right) = pair(&dir, "a\n", "b\n");
        let mut tui = Tui::open(&left, &right);
        tui.ctrl('t');
        tui.key(KeyCode::Char('i'));
        tui.key(KeyCode::Esc);
        tui.send(KeyCode::PageUp, KeyModifiers::CONTROL);
        tui.alt(KeyCode::Right);
        tui.send(KeyCode::PageDown, KeyModifiers::CONTROL);
        tui.send(KeyCode::PageUp, KeyModifiers::CONTROL);
        let close = |tui: &mut Tui| {
            if by_mouse {
                // 未保存の 1 枚目の [x]
                tui.click("[x] \u{2502}");
            } else {
                tui.ctrl('w');
            }
            assert_eq!(tui.app.mode, AppMode::CloseTabConfirm);
        };

        close(&mut tui);
        tui.key(KeyCode::Char('c'));
        assert_eq!(
            (tui.app.mode.clone(), tui.app.tabs.len()),
            (AppMode::Normal, 2)
        );

        // 保存してもタブは閉じない（閉じるにはもう一度操作する）
        close(&mut tui);
        tui.key(KeyCode::Char('s'));
        tui.confirm_saves();
        assert_eq!(read(&right), "a\n");
        assert_eq!(tui.app.tabs.len(), 2);

        tui.alt(KeyCode::Left);
        tui.key(KeyCode::Char('i'));
        tui.type_str("z");
        tui.key(KeyCode::Esc);
        close(&mut tui);
        tui.key(KeyCode::Char('d'));
        assert_eq!(
            (tui.app.mode.clone(), tui.app.tabs.len()),
            (AppMode::Normal, 1)
        );
        assert_eq!(read(&left), "a\n");
    }
}

#[test]
fn dir_compare_opens_the_entry_in_a_new_tab() {
    // What: フォルダ比較で Enter したファイルが新しいタブで開き、保存できる。
    let dir = Dir::new();
    dir.file("l/same.txt", "s\n");
    dir.file("r/same.txt", "s\n");
    let left = dir.file("l/sub/f.txt", "new\n");
    let right = dir.file("r/sub/f.txt", "old\n");
    let mut tui = Tui::open_dirs(&dir.path("l"), &dir.path("r"));
    tui.key(KeyCode::Down);
    tui.key(KeyCode::Enter);
    assert_eq!(tui.app.tabs.len(), 2);
    tui.alt(KeyCode::Right);
    tui.save();
    assert_eq!(read(&left), "new\n");
    assert_eq!(read(&right), "new\n");
}

/// フォルダ比較から 1 件開いてコピーし（未保存）、フォルダ比較のタブに戻った状態
fn dir_compare_with_an_unsaved_tab(dir: &Dir) -> (Tui, PathBuf) {
    dir.file("l/f.txt", "new\n");
    let right = dir.file("r/f.txt", "old\n");
    let mut tui = Tui::open_dirs(&dir.path("l"), &dir.path("r"));
    tui.key(KeyCode::Enter);
    tui.alt(KeyCode::Right);
    tui.send(KeyCode::PageUp, KeyModifiers::CONTROL);
    assert!(tui.app.active_tab().is_dir_compare);
    (tui, right)
}

#[test]
fn quitting_from_dir_compare_asks_about_other_tabs() {
    // What: フォルダ比較の q / Ctrl+Q も、他のタブが未保存なら確認し、取り消しと破棄ができる。
    for modifiers in [KeyModifiers::NONE, KeyModifiers::CONTROL] {
        let dir = Dir::new();
        let (mut tui, right) = dir_compare_with_an_unsaved_tab(&dir);
        tui.send(KeyCode::Char('q'), modifiers);
        assert_eq!(tui.app.mode, AppMode::SaveConfirm);
        assert!(!tui.app.should_quit);
        tui.key(KeyCode::Esc);
        assert_eq!(tui.app.mode, AppMode::Normal);
        tui.send(KeyCode::Char('q'), modifiers);
        tui.key(KeyCode::Char('d'));
        assert!(tui.app.should_quit);
        assert_eq!(read(&right), "old\n");
    }
}

#[test]
fn quit_confirmation_saves_the_unsaved_tab() {
    // What: 表示中のタブに変更が無ければ、未保存のタブに切り替えて保存する。
    let dir = Dir::new();
    let (mut tui, right) = dir_compare_with_an_unsaved_tab(&dir);
    tui.key(KeyCode::Char('q'));
    tui.key(KeyCode::Char('s'));
    tui.confirm_saves();
    assert_eq!(read(&right), "new\n");
    assert!(!tui.quit_asks());
}

#[test]
fn dir_compare_quits_immediately_without_changes() {
    // What: 未保存が無ければ、フォルダ比較の q は確認なしで終わる。
    let dir = Dir::new();
    let file = dir.file("l/f.txt", "a\n");
    let mut tui = Tui::open_dirs(file.parent().unwrap(), file.parent().unwrap());
    tui.key(KeyCode::Char('q'));
    assert!(tui.app.should_quit);
}

const ROUND_TRIP: [&str; 6] = [
    "",
    "a\nb\n",
    "日本語\n全角　空白\n",
    "a\n\nb\n\n",
    "\n\n",
    "\u{feff}bom\n\ttab \n",
];

#[test]
fn open_and_save_keeps_the_bytes() {
    // What: LF・末尾改行ありの UTF-8 は、1 文字足して保存しても、他のバイトは変わらない。
    for content in ROUND_TRIP.into_iter().filter(|c| !c.is_empty()) {
        let dir = Dir::new();
        let (left, right) = pair(&dir, content, content);
        let mut tui = Tui::open(&left, &right);
        tui.key(KeyCode::Char('i'));
        tui.type_str("z");
        assert_eq!(tui.save(), [AppMode::SaveLeft]);
        // 入力は BOM の後ろに入る
        let expected = match content.strip_prefix('\u{feff}') {
            Some(body) => format!("\u{feff}z{body}"),
            None => format!("z{content}"),
        };
        assert_eq!(read(&left), expected);
        assert_eq!(read(&right), content);
    }
}

#[test]
fn output_save_keeps_the_bytes() {
    // What: --output への保存も、Base の内容が変わらない。
    for content in ROUND_TRIP {
        let dir = Dir::new();
        let [left, base, right] = three(&dir, content, content, content);
        let output = dir.path("merged.txt");
        Tui::open_3way(&left, &base, &right, Some(output.clone())).ctrl('s');
        assert_eq!(read(&output), content);
    }
}
