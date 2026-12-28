//! `txmerge --update`。明示的なコマンドなので確認せずに更新する。

use std::io::Write;
use std::sync::atomic::{AtomicU64, Ordering};
use std::thread;
use std::time::Duration;

use crate::self_update::Gate;
use crate::update::{RELEASES_URL, sanitize};
use crate::update_session::{Available, Checked, Updater};

/// 終了コードを返す。`interactive` は `err` が端末かどうか。
pub fn run(updater: &Updater, out: &mut dyn Write, err: &mut dyn Write, interactive: bool) -> i32 {
    // 出力先が閉じていても更新は続けるので、書き込みの失敗は無視する
    let _ = writeln!(err, "Checking for updates...");
    let Available { version, plan, .. } = match updater.check() {
        Ok(Checked::UpToDate) => {
            let _ = writeln!(out, "txmerge {} is up to date.", updater.current);
            return 0;
        }
        Ok(Checked::Available(found)) => found,
        Err(e) => {
            let message = sanitize(&e.to_string());
            let _ = writeln!(err, "Could not check for updates: {message}");
            return 1;
        }
    };
    let plan = match plan {
        Ok(plan) => plan,
        Err(blocker) => {
            let _ = writeln!(
                err,
                "txmerge {version} is available, but cannot be updated here: {blocker}.\n{RELEASES_URL}"
            );
            return 1;
        }
    };

    let total = plan.1.size.max(1);
    let gate = Gate::default();
    let received = AtomicU64::new(0);
    if !interactive {
        let _ = writeln!(err, "Downloading {version}...");
    }
    let result = thread::scope(|scope| {
        let worker = scope.spawn(|| updater.install(&version, &plan, &gate, &received));
        while interactive && !worker.is_finished() {
            let percent = received.load(Ordering::Relaxed).saturating_mul(100) / total;
            let _ = write!(err, "\rDownloading {version}... {percent}%");
            let _ = err.flush();
            thread::sleep(Duration::from_millis(100));
        }
        worker
            .join()
            .unwrap_or_else(|_| Err("the worker stopped".to_string()))
    });
    if interactive {
        let percent = received.load(Ordering::Relaxed).saturating_mul(100) / total;
        let _ = writeln!(err, "\rDownloading {version}... {percent}%");
    }
    match result {
        Ok(()) => {
            let _ = writeln!(out, "Updated txmerge {} -> {version}", updater.current);
            0
        }
        Err(e) => {
            let message = sanitize(&e);
            let _ = writeln!(err, "Update failed: {message}\n{RELEASES_URL}");
            1
        }
    }
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;
    use std::sync::Arc;

    use super::*;
    use crate::self_update::{Blocker, Limits, Source};
    use crate::update::CheckError;

    fn updater(body: Result<&str, CheckError>) -> Updater {
        let body = body.map(str::to_string);
        Updater {
            current: "0.9.0".into(),
            package_name: Some("p.tar.gz"),
            fetch: Arc::new(move || body.clone()),
            target: Arc::new(|| Ok(PathBuf::from("/nonexistent/txmerge"))),
            download: Arc::new(|_| Ok(Box::new(std::io::empty()) as Source)),
            limits: Limits::default(),
        }
    }

    fn output(updater: &Updater, interactive: bool) -> (i32, String, String) {
        let (mut out, mut err) = (Vec::new(), Vec::new());
        let code = run(updater, &mut out, &mut err, interactive);
        let text = |bytes| String::from_utf8(bytes).unwrap();
        (code, text(out), text(err))
    }

    fn newer() -> String {
        format!(
            r#"{{"tag_name":"v0.10.0","body":"secret notes","assets":[{{"name":"p.tar.gz","size":1,"digest":"sha256:{}"}}]}}"#,
            "a".repeat(64)
        )
    }

    #[test]
    fn up_to_date_succeeds() {
        // What: 最新なら stdout に出して 0。
        let (code, out, _) = output(&updater(Ok(r#"{"tag_name":"v0.9.0"}"#)), true);
        assert_eq!((code, out.as_str()), (0, "txmerge 0.9.0 is up to date.\n"));
    }

    #[test]
    fn a_failed_check_is_an_error() {
        // What: 確認の失敗は stderr に出して 1。
        let (code, out, err) = output(&updater(Err(CheckError::RateLimited)), false);
        assert_eq!((code, out.as_str()), (1, ""));
        assert!(err.contains("rate limit"), "{err}");
    }

    #[test]
    fn a_blocked_update_is_an_error() {
        // What: 更新できないときは理由と URL を stderr に出して 1。
        let mut blocked = updater(Ok(&newer()));
        blocked.target = Arc::new(|| Err(Blocker::CargoInstalled));
        let (code, out, err) = output(&blocked, false);
        assert_eq!((code, out.as_str()), (1, ""));
        assert!(err.contains("cargo install") && err.contains(RELEASES_URL));
    }

    #[test]
    fn a_failed_install_is_an_error() {
        // What: 入れ替えの失敗は 1。端末でなければ行を書き換えず、ノートも出さない。
        let (code, out, err) = output(&updater(Ok(&newer())), false);
        assert_eq!((code, out.as_str()), (1, ""));
        assert!(err.contains("Update failed"), "{err}");
        assert!(!err.contains('\r') && !err.contains("secret notes"));
    }

    #[cfg(unix)]
    #[test]
    fn a_newer_release_is_installed_without_asking() {
        // What: 新しい版はそのまま入り、旧版と新版を stdout に出して 0。
        use crate::self_update::tests::{Dir, fake_release, write_exe};
        let dir = Dir::new("cli");
        write_exe(&dir.exe(), "#!/bin/sh\n");
        let (bytes, package) = fake_release("0.10.0");
        let json = format!(
            r#"{{"tag_name":"v0.10.0","assets":[{{"name":"p.tar.gz","size":{},"digest":"sha256:{}"}}]}}"#,
            package.size, package.sha256
        );
        let mut updater = updater(Ok(&json));
        let exe = dir.exe();
        updater.target = Arc::new(move || Ok(exe.clone()));
        updater.download =
            Arc::new(move |_| Ok(Box::new(std::io::Cursor::new(bytes.clone())) as Source));
        let (code, out, err) = output(&updater, true);
        assert_eq!(
            (code, out.as_str()),
            (0, "Updated txmerge 0.9.0 -> 0.10.0\n"),
            "{err}"
        );
        assert!(err.contains("100%"));
        assert_eq!(dir.siblings(), ["txmerge"]);
    }

    /// GitHub に接続する。手元で確かめるとき用: `cargo test -- --ignored`
    #[cfg(unix)]
    #[test]
    #[ignore = "downloads the published release"]
    fn the_published_release_can_be_installed() {
        // What: 公開中の配布物を、照合、展開、起動確認、入れ替えまで通せる。
        use crate::self_update::tests::{Dir, write_exe};
        let dir = Dir::new("real");
        write_exe(&dir.exe(), "#!/bin/sh\n");
        let mut updater = Updater::system();
        updater.current = "0.0.1".into();
        let exe = dir.exe();
        updater.target = Arc::new(move || Ok(exe.clone()));
        let (code, out, err) = output(&updater, false);
        assert_eq!(code, 0, "{out}{err}");
        println!("{out}{err}");
        assert_eq!(dir.siblings(), ["txmerge"]);
    }
}
