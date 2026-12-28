mod app;
mod cli_update;
mod diff;
#[cfg(test)]
mod e2e;
mod events;
mod file_browser;
mod line_endings;
mod models;
mod self_update;
mod ui;
mod update;
mod update_session;

use std::io::{self, IsTerminal};
use std::path::PathBuf;

use clap::Parser;
use crossterm::event::{DisableMouseCapture, EnableMouseCapture};
use crossterm::execute;
use crossterm::terminal::{
    EnterAlternateScreen, LeaveAlternateScreen, disable_raw_mode, enable_raw_mode,
};
use ratatui::Terminal;
use ratatui::backend::CrosstermBackend;

use app::App;

#[derive(Parser)]
#[command(name = "txmerge", version, about = "TUI diff and merge tool")]
struct Cli {
    /// Paths: <left> <right> (files or dirs for 2-way), <left> <base> <right> for 3-way.
    /// In --git mode: optional [ref1] [ref2] (default: HEAD vs working tree).
    files: Vec<PathBuf>,

    /// Output path for merge result (git mergetool use). Ctrl+S writes base panel here.
    #[arg(short, long, value_name = "PATH")]
    output: Option<PathBuf>,

    /// Show git branch/commit comparison as a directory listing.
    #[arg(long)]
    git: bool,

    /// Git repository path (default: current directory).
    #[arg(long, value_name = "PATH", default_value = ".")]
    repo: PathBuf,

    /// Update txmerge to the latest release and exit.
    #[arg(long, conflicts_with_all = ["files", "git", "output", "repo"])]
    update: bool,
}

fn main() {
    let cli = Cli::parse();

    // TUI に入る前に終える
    if cli.update {
        let code = cli_update::run(
            &update_session::Updater::system(),
            &mut io::stdout(),
            &mut io::stderr(),
            io::stderr().is_terminal(),
        );
        std::process::exit(code);
    }

    // Setup terminal
    enable_raw_mode().expect("enable raw mode");
    let mut stdout = io::stdout();
    execute!(stdout, EnterAlternateScreen, EnableMouseCapture).expect("enter alternate screen");
    let backend = CrosstermBackend::new(stdout);
    let mut terminal = Terminal::new(backend).expect("create terminal");

    let mut app = App::new();

    if let Some(out) = cli.output {
        app.output_path = Some(out);
    }

    // Open files/directories if provided via CLI
    if cli.git {
        let repo = cli.repo.canonicalize().unwrap_or(cli.repo);
        let (ref1, ref2) = match cli.files.len() {
            0 => ("HEAD".to_string(), None),
            1 => (cli.files[0].to_string_lossy().to_string(), None),
            _ => (
                cli.files[0].to_string_lossy().to_string(),
                Some(cli.files[1].to_string_lossy().to_string()),
            ),
        };
        app.open_git_diff(repo, ref1, ref2);
    } else {
        match cli.files.len() {
            2 => {
                let left = cli.files[0].clone();
                let right = cli.files[1].clone();
                if left.is_dir() && right.is_dir() {
                    app.open_dirs(left, right);
                } else {
                    app.active_tab_mut().open_files(left, right);
                }
            }
            3 => {
                let left = cli.files[0].clone();
                let base = cli.files[1].clone();
                let right = cli.files[2].clone();
                app.active_tab_mut().open_files_3way(left, base, right);
            }
            _ => {}
        }
    }

    let result = run_app(&mut terminal, &mut app);
    app.shutdown_update();

    // Restore terminal
    disable_raw_mode().expect("disable raw mode");
    execute!(
        terminal.backend_mut(),
        LeaveAlternateScreen,
        DisableMouseCapture
    )
    .expect("leave alternate screen");
    terminal.show_cursor().expect("show cursor");

    // Exit code: 1 if mergetool mode but user quit without saving
    let exit_code = match result {
        Err(_) => 1,
        Ok(()) if app.output_path.is_some() && !app.output_saved => 1,
        Ok(()) => 0,
    };
    std::process::exit(exit_code);
}

fn run_app(terminal: &mut Terminal<CrosstermBackend<io::Stdout>>, app: &mut App) -> io::Result<()> {
    loop {
        app.poll_update();
        terminal.draw(|f| ui::draw(f, app))?;

        let should_quit = events::handle_events(app)?;
        if should_quit {
            return Ok(());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn update_is_accepted_only_alone() {
        // What: --update 単独は通り（--repo の既定値は併用扱いにしない）、他の指定との併用はエラー。
        let parse = |args: &[&str]| {
            Cli::try_parse_from(std::iter::once("txmerge").chain(args.iter().copied()))
        };
        assert!(parse(&["--update"]).is_ok_and(|c| c.update));
        for extra in [
            &["a", "b"][..],
            &["--git"],
            &["--output", "x"],
            &["--repo", "."],
        ] {
            let args = [&["--update"][..], extra].concat();
            let error = parse(&args).err().expect("accepted");
            assert_eq!(error.kind(), clap::error::ErrorKind::ArgumentConflict);
        }
    }
}
