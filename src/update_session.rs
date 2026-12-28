//! 更新ダイアログの状態。通信と入れ替えは別スレッドで行い、UI は固めない。

use std::cell::Cell;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::AtomicU64;
use std::sync::mpsc::{self, Receiver, TryRecvError};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use crate::app::{App, AppMode};
use crate::self_update::{self, Blocker, Download, Gate, Limits};
use crate::update::{self, Check, CheckError, Package, Release};

type Fetch = dyn Fn() -> Result<String, CheckError> + Send + Sync;
type Target = dyn Fn() -> Result<PathBuf, Blocker> + Send + Sync;

/// 外の世界との境目。テストでは差し替える。
#[derive(Clone)]
pub struct Updater {
    pub current: String,
    pub package_name: Option<&'static str>,
    pub fetch: Arc<Fetch>,
    pub target: Arc<Target>,
    pub download: Arc<Download>,
    pub limits: Limits,
}

impl Updater {
    pub fn system() -> Self {
        Self {
            current: env!("CARGO_PKG_VERSION").to_string(),
            package_name: update::PACKAGE_NAME,
            fetch: Arc::new(update::fetch_latest),
            target: Arc::new(|| {
                let exe = std::env::current_exe()
                    .and_then(|exe| exe.canonicalize())
                    .map_err(|_| Blocker::UnknownExecutable)?;
                self_update::find_target(&exe, update::PACKAGE_NAME, &self_update::cargo_bin_dirs())
            }),
            download: Arc::new(update::download),
            limits: Limits::default(),
        }
    }

    /// 最新リリースを調べ、新しければ入れ替え先も調べる。
    pub fn check(&self) -> Result<Checked, CheckError> {
        let check = update::check(&self.current, self.package_name, || (self.fetch)())?;
        Ok(match check {
            Check::UpToDate => Checked::UpToDate,
            Check::Available(release) => {
                let target = (self.target)();
                Checked::Available(available(release, target))
            }
        })
    }

    pub fn install(
        &self,
        version: &str,
        plan: &(PathBuf, Package),
        gate: &Gate,
        received: &AtomicU64,
    ) -> Result<(), String> {
        let (target, package) = plan;
        self_update::install(
            target,
            version,
            package,
            self.download.clone(),
            gate,
            received,
            self.limits,
        )
    }
}

/// 入れ替える先と配布ファイル。更新できなければ理由
pub type Plan = Result<(PathBuf, Package), Blocker>;

#[derive(Debug, Clone, PartialEq)]
pub struct Available {
    pub version: String,
    pub notes: String,
    pub plan: Plan,
}

pub enum Checked {
    UpToDate,
    Available(Available),
}

fn available(release: Release, target: Result<PathBuf, Blocker>) -> Available {
    let plan = target.and_then(|target| {
        let package = release.package.ok_or(Blocker::MissingPackage)?;
        Ok((target, package))
    });
    Available {
        version: release.version,
        notes: release.notes,
        plan,
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum UpdateState {
    Checking,
    UpToDate,
    Available(Available),
    Downloading { version: String, total: u64 },
    Done { version: String },
    Failed(String),
}

enum Message {
    Checked(Result<Checked, CheckError>),
    Installed(Result<(), String>),
}

pub struct UpdateSession {
    pub state: UpdateState,
    pub received: Arc<AtomicU64>,
    pub scroll: u16,
    /// 直近の描画で決まるスクロールの上限
    pub max_scroll: Cell<u16>,
    /// 閉じると受け口ごと捨てるので、後から届いた結果は反映されない
    rx: Option<Receiver<Message>>,
    gate: Arc<Gate>,
}

impl UpdateSession {
    fn new(state: UpdateState) -> Self {
        Self {
            state,
            received: Arc::default(),
            scroll: 0,
            max_scroll: Cell::new(0),
            rx: None,
            gate: Arc::default(),
        }
    }
}

impl App {
    pub fn open_update(&mut self) {
        self.mode = AppMode::Update;
        // 入れ替え後は current_exe が古いパスを指さないことがあるので、調べ直さない
        if let Some(version) = self.installed_version.clone() {
            self.update = Some(UpdateSession::new(UpdateState::Done { version }));
            return;
        }
        let mut session = UpdateSession::new(UpdateState::Checking);
        let (tx, rx) = mpsc::channel();
        session.rx = Some(rx);
        self.update = Some(session);
        let updater = self.updater.clone();
        thread::spawn(move || {
            let _ = tx.send(Message::Checked(updater.check()));
        });
    }

    pub fn start_update(&mut self) {
        let Some(session) = self.update.as_mut() else {
            return;
        };
        let UpdateState::Available(Available {
            version,
            plan: Ok(plan),
            ..
        }) = session.state.clone()
        else {
            return;
        };
        session.state = UpdateState::Downloading {
            version: version.clone(),
            total: plan.1.size,
        };
        session.scroll = 0;
        let (tx, rx) = mpsc::channel();
        session.rx = Some(rx);
        let (gate, received) = (session.gate.clone(), session.received.clone());
        let updater = self.updater.clone();
        let handle: JoinHandle<()> = thread::spawn(move || {
            let result = updater.install(&version, &plan, &gate, &received);
            let _ = tx.send(Message::Installed(result));
        });
        self.update_workers.push(handle);
    }

    /// Esc と [x]。入れ替えが始まっていたら閉じずに結果を待つ。
    pub fn close_update(&mut self) {
        if let Some(session) = &self.update {
            let installing = matches!(session.state, UpdateState::Downloading { .. });
            if installing && !session.gate.cancel() {
                return;
            }
        }
        self.update = None;
        self.mode = AppMode::Normal;
    }

    pub fn scroll_update(&mut self, delta: i32) {
        if let Some(session) = self.update.as_mut() {
            let next = i32::from(session.scroll).saturating_add(delta);
            session.scroll = next.clamp(0, i32::from(session.max_scroll.get())) as u16;
        }
    }

    pub fn poll_update(&mut self) {
        let Some(session) = self.update.as_mut() else {
            return;
        };
        let Some(rx) = &session.rx else {
            return;
        };
        let message = match rx.try_recv() {
            Ok(message) => Some(message),
            Err(TryRecvError::Empty) => return,
            Err(TryRecvError::Disconnected) => None,
        };
        session.rx = None;
        session.scroll = 0;
        session.state = match message {
            Some(Message::Checked(Ok(Checked::UpToDate))) => UpdateState::UpToDate,
            Some(Message::Checked(Ok(Checked::Available(found)))) => UpdateState::Available(found),
            Some(Message::Checked(Err(e))) => {
                UpdateState::Failed(format!("Could not check for updates: {e}"))
            }
            Some(Message::Installed(result)) => {
                let UpdateState::Downloading { version, .. } = &session.state else {
                    return;
                };
                match result {
                    Ok(()) => {
                        self.installed_version = Some(version.clone());
                        UpdateState::Done {
                            version: version.clone(),
                        }
                    }
                    Err(e) => UpdateState::Failed(format!("Update failed: {e}")),
                }
            }
            None => UpdateState::Failed("Update failed: the worker stopped".to_string()),
        };
    }

    /// 終了時に呼ぶ。待たずに終わると、作業フォルダや起動中の子プロセスが残る。
    pub fn shutdown_update(&mut self) {
        if let Some(session) = &self.update {
            session.gate.cancel();
        }
        self.update = None;
        let deadline = Instant::now() + Duration::from_secs(3);
        for worker in self.update_workers.drain(..) {
            while !worker.is_finished() && Instant::now() < deadline {
                thread::sleep(Duration::from_millis(10));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Mutex;

    use crossterm::event::{
        Event, KeyCode, KeyEvent, KeyModifiers, MouseButton, MouseEvent, MouseEventKind,
    };
    use ratatui::Terminal;
    use ratatui::backend::TestBackend;

    use super::*;
    use crate::events::handle_event;
    use crate::self_update::Source;
    use crate::ui;

    /// ui の当たり判定は static なので、描画するテストは直列にする
    static DRAW: Mutex<()> = Mutex::new(());

    const NAME: &str = "txmerge-test.tar.gz";

    fn release_json(tag: &str, notes: &str, size: u64, sha256: &str) -> String {
        serde_json::json!({
            "tag_name": tag,
            "body": notes,
            "assets": [{"name": NAME, "size": size, "digest": format!("sha256:{sha256}")}],
        })
        .to_string()
    }

    fn app_with(body: Result<String, CheckError>) -> App {
        let mut app = App::new();
        app.updater = Updater {
            current: "0.9.0".into(),
            package_name: Some(NAME),
            fetch: Arc::new(move || body.clone()),
            target: Arc::new(|| Ok(PathBuf::from("/nonexistent/txmerge"))),
            download: Arc::new(|_| Ok(Box::new(std::io::empty()) as Source)),
            limits: Limits::default(),
        };
        app
    }

    fn newer(notes: &str) -> Result<String, CheckError> {
        Ok(release_json("v0.10.0", notes, 10, &"a".repeat(64)))
    }

    fn key(app: &mut App, code: KeyCode) {
        handle_event(app, Event::Key(KeyEvent::new(code, KeyModifiers::NONE)));
    }

    fn state(app: &App) -> &UpdateState {
        &app.update.as_ref().expect("no dialog").state
    }

    fn wait(app: &mut App) {
        let deadline = Instant::now() + Duration::from_secs(20);
        while app.update.as_ref().is_some_and(|s| s.rx.is_some()) {
            assert!(Instant::now() < deadline, "no result");
            app.poll_update();
            thread::sleep(Duration::from_millis(5));
        }
    }

    fn render(app: &App, width: u16, height: u16) -> String {
        let mut terminal = Terminal::new(TestBackend::new(width, height)).unwrap();
        terminal.draw(|f| ui::draw(f, app)).unwrap();
        terminal
            .backend()
            .buffer()
            .content()
            .iter()
            .map(|c| c.symbol())
            .collect()
    }

    /// 止まったままのダウンロードで、ダウンロード中の状態を作る
    fn downloading(dir: &std::path::Path) -> App {
        let mut app = app_with(newer("notes"));
        let target = dir.join("txmerge");
        app.updater.target = Arc::new(move || Ok(target.clone()));
        app.updater.download = Arc::new(|_| {
            thread::sleep(Duration::from_secs(30));
            Err("late".to_string())
        });
        app.open_update();
        wait(&mut app);
        key(&mut app, KeyCode::Enter);
        assert!(matches!(state(&app), UpdateState::Downloading { .. }));
        app
    }

    #[test]
    fn shift_u_opens_the_dialog_and_shows_the_result() {
        // What: 通常とフォルダ比較の U で確認が始まり、結果が表示される。
        for dir_compare in [false, true] {
            let mut app = app_with(newer("notes"));
            app.active_tab_mut().is_dir_compare = dir_compare;
            key(&mut app, KeyCode::Char('U'));
            assert_eq!(app.mode, AppMode::Update);
            assert_eq!(state(&app), &UpdateState::Checking);
            wait(&mut app);
            assert!(matches!(
                state(&app),
                UpdateState::Available(Available { plan: Ok(_), .. })
            ));
            key(&mut app, KeyCode::Char('n'));
            assert_eq!(app.mode, AppMode::Normal);
            assert!(app.update.is_none());
        }
    }

    #[test]
    fn u_is_plain_text_while_editing() {
        // What: 編集中の U は文字入力。
        let mut app = app_with(newer(""));
        app.new_blank(false);
        app.enter_edit_mode(crate::app::PanelSide::Left, 0, 0);
        key(&mut app, KeyCode::Char('U'));
        assert_eq!(app.mode, AppMode::Editing);
        assert_eq!(app.active_tab().left_buf[0], "U");
        assert!(app.update.is_none());
    }

    #[test]
    fn up_to_date_and_errors_are_shown() {
        // What: 最新と失敗もダイアログに出る。
        let mut app = app_with(Ok(release_json("v0.9.0", "", 1, "x")));
        app.open_update();
        wait(&mut app);
        assert_eq!(state(&app), &UpdateState::UpToDate);
        key(&mut app, KeyCode::Enter);
        assert_eq!(app.mode, AppMode::Normal);

        let mut app = app_with(Err(CheckError::RateLimited));
        app.open_update();
        wait(&mut app);
        assert!(matches!(state(&app), UpdateState::Failed(m) if m.contains("rate limit")));
    }

    #[test]
    fn a_blocked_update_cannot_be_started() {
        // What: 更新できないときは理由と URL を出し、Enter でも始まらない。
        let _lock = DRAW.lock().unwrap_or_else(|e| e.into_inner());
        let mut app = app_with(newer("notes"));
        app.updater.target = Arc::new(|| Err(Blocker::CargoInstalled));
        app.open_update();
        wait(&mut app);
        key(&mut app, KeyCode::Enter);
        key(&mut app, KeyCode::Char('y'));
        assert!(matches!(state(&app), UpdateState::Available(_)));
        let screen = render(&app, 100, 30);
        assert!(screen.contains("cargo install"), "{screen}");
        assert!(screen.contains(update::RELEASES_URL));
    }

    #[test]
    fn a_release_without_a_package_cannot_be_installed() {
        // What: この環境の配布ファイルが無ければ更新できない。
        let mut app = app_with(Ok(r#"{"tag_name":"v1.0.0"}"#.to_string()));
        app.open_update();
        wait(&mut app);
        assert!(matches!(
            state(&app),
            UpdateState::Available(Available {
                plan: Err(Blocker::MissingPackage),
                ..
            })
        ));
    }

    #[test]
    fn a_result_arriving_after_close_is_dropped() {
        // What: 確認中に閉じたら、後から届いた結果でダイアログは開かない。
        let mut app = app_with(newer(""));
        app.updater.fetch = Arc::new(|| {
            thread::sleep(Duration::from_millis(100));
            Err(CheckError::RateLimited)
        });
        app.open_update();
        key(&mut app, KeyCode::Esc);
        thread::sleep(Duration::from_millis(300));
        app.poll_update();
        assert_eq!(app.mode, AppMode::Normal);
        assert!(app.update.is_none());
    }

    #[test]
    fn closing_while_downloading_cancels() {
        // What: Esc でも [x] でもダウンロードが中止され、作業フォルダが残らない。
        let _lock = DRAW.lock().unwrap_or_else(|e| e.into_inner());
        for click in [false, true] {
            let dir = crate::self_update::tests::Dir::new(if click { "x" } else { "esc" });
            let mut app = downloading(&dir.0.join("bin"));
            let gate = app.update.as_ref().unwrap().gate.clone();
            if click {
                render(&app, 80, 24);
                let rect = ui::dialog_close_rect().expect("no [x]");
                handle_event(
                    &mut app,
                    Event::Mouse(MouseEvent {
                        kind: MouseEventKind::Down(MouseButton::Left),
                        column: rect.x,
                        row: rect.y,
                        modifiers: KeyModifiers::NONE,
                    }),
                );
            } else {
                key(&mut app, KeyCode::Esc);
            }
            assert_eq!(app.mode, AppMode::Normal);
            assert!(app.update.is_none());
            assert!(gate.cancel(), "cancel did not win");
            app.shutdown_update();
            assert!(dir.siblings().is_empty(), "{:?}", dir.siblings());
        }
    }

    #[test]
    fn mouse_does_not_reach_the_tab_behind() {
        // What: ダイアログ中のクリックとホイールは後ろのタブを動かさない。
        let _lock = DRAW.lock().unwrap_or_else(|e| e.into_inner());
        let mut app = app_with(newer("notes"));
        app.active_tab_mut().left_buf = vec!["a".into(); 100];
        app.active_tab_mut().right_buf = vec!["b".into(); 100];
        app.recompute_diff();
        app.active_tab_mut().scroll_offset = 10;
        app.open_update();
        render(&app, 80, 24);
        for kind in [
            MouseEventKind::ScrollDown,
            MouseEventKind::ScrollUp,
            MouseEventKind::ScrollUp,
            MouseEventKind::Down(MouseButton::Left),
        ] {
            for row in [0, 3] {
                handle_event(
                    &mut app,
                    Event::Mouse(MouseEvent {
                        kind,
                        column: 2,
                        row,
                        modifiers: KeyModifiers::NONE,
                    }),
                );
            }
        }
        assert_eq!(app.mode, AppMode::Update);
        assert_eq!(app.active_tab().scroll_offset, 10);
    }

    #[test]
    fn the_dialog_renders_at_any_size() {
        // What: 全状態が通常と極小の端末で描ける。制御文字は描画しない。
        let _lock = DRAW.lock().unwrap_or_else(|e| e.into_inner());
        let notes = format!(
            "\x1b[31mred\x07\u{202e}\n{}\n日本語の長い行",
            "x".repeat(300)
        );
        let states = [
            UpdateState::Checking,
            UpdateState::UpToDate,
            UpdateState::Available(Available {
                version: "1.0.0".into(),
                notes,
                plan: Err(Blocker::NotWritable),
            }),
            UpdateState::Downloading {
                version: "1.0.0".into(),
                total: 0,
            },
            UpdateState::Done {
                version: "1.0.0".into(),
            },
            UpdateState::Failed("bad\x1b]0;title".into()),
        ];
        let mut app = app_with(newer(""));
        app.mode = AppMode::Update;
        for state in states {
            app.update = Some(UpdateSession::new(state.clone()));
            let screen = render(&app, 80, 24);
            assert!(!screen.chars().any(char::is_control), "{screen:?}");
            assert!(!screen.contains('\u{202e}'));
            if matches!(state, UpdateState::Done { .. }) {
                assert!(screen.contains("next time you start txmerge"));
            }
            for (w, h) in [(1, 1), (2, 3), (5, 8), (10, 4), (20, 10), (200, 60)] {
                render(&app, w, h);
            }
        }
    }

    #[test]
    fn long_notes_scroll_within_bounds() {
        // What: ↑↓ でノートが動き、端で止まる。
        let _lock = DRAW.lock().unwrap_or_else(|e| e.into_inner());
        let notes: String = (0..100).map(|i| format!("line{i}\n")).collect();
        let mut app = app_with(newer(&notes));
        app.open_update();
        wait(&mut app);
        assert!(!render(&app, 80, 24).contains("line99"));
        key(&mut app, KeyCode::Up);
        assert_eq!(app.update.as_ref().unwrap().scroll, 0);
        for _ in 0..200 {
            key(&mut app, KeyCode::Down);
        }
        assert!(render(&app, 80, 24).contains("line99"));
        let session = app.update.as_ref().unwrap();
        assert_eq!(session.scroll, session.max_scroll.get());
    }

    #[cfg(unix)]
    #[test]
    fn an_accepted_update_is_installed_even_if_esc_comes_late() {
        // What: 入れ替わった後の Esc では閉じず、完了が表示される。再度開いても完了のまま。
        use crate::self_update::tests::{Dir, fake_release, write_exe};
        let dir = Dir::new("app");
        write_exe(&dir.exe(), "#!/bin/sh\n");
        let (bytes, package) = fake_release("0.10.0");
        let json = release_json("v0.10.0", "", package.size, &package.sha256);
        let mut app = app_with(Ok(json));
        let exe = dir.exe();
        app.updater.target = Arc::new(move || Ok(exe.clone()));
        app.updater.download =
            Arc::new(move |_| Ok(Box::new(std::io::Cursor::new(bytes.clone())) as Source));
        app.open_update();
        wait(&mut app);
        key(&mut app, KeyCode::Char('y'));
        for worker in app.update_workers.drain(..) {
            worker.join().unwrap();
        }
        key(&mut app, KeyCode::Esc);
        assert_eq!(app.mode, AppMode::Update);
        wait(&mut app);
        let done = UpdateState::Done {
            version: "0.10.0".into(),
        };
        assert_eq!(state(&app), &done);
        key(&mut app, KeyCode::Esc);
        key(&mut app, KeyCode::Char('U'));
        assert_eq!(state(&app), &done);
    }
}
