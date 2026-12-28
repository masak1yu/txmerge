//! 実行ファイルを新しい版に入れ替える。
//!
//! 照合がすべて済むまで、今の実行ファイルには触れない。
//! SHA-256 は配布ファイルと同じ GitHub から取るので、破損は分かるがリリース自体の改ざんは分からない。

use std::fs::{self, File};
use std::io::{self, Read, Write};
use std::path::{Component, Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::Arc;
use std::sync::atomic::{AtomicU8, AtomicU64, Ordering};
use std::sync::mpsc::{self, RecvTimeoutError};
use std::thread;
use std::time::{Duration, Instant, SystemTime};

use flate2::read::GzDecoder;
use sha2::{Digest, Sha256};

use crate::update::Package;

const BINARY_NAME: &str = "txmerge";
const STAGING_PREFIX: &str = ".txmerge-update-";
const MAX_BINARY_BYTES: u64 = 200 * 1024 * 1024;
const TICK: Duration = Duration::from_millis(50);
const LOCK_NAME: &str = "lock";
/// lock の無い作業フォルダを、持ち主がいないとみなすまでの時間。ダウンロードの上限より長くする
const STALE_STAGING: Duration = Duration::from_secs(24 * 60 * 60);

pub type Source = Box<dyn Read + Send>;
pub type Download = dyn Fn(&str) -> Result<Source, String> + Send + Sync;

#[derive(Debug, Clone, Copy)]
pub struct Limits {
    /// この間まったく受け取れなければ打ち切る
    pub idle: Duration,
    pub verify: Duration,
}

impl Default for Limits {
    fn default() -> Self {
        Self {
            idle: Duration::from_secs(60),
            // macOS は初めて動かすバイナリの検査に時間がかかることがある
            verify: Duration::from_secs(30),
        }
    }
}

/// 中止と入れ替えは、先に取った方だけが成立する。
#[derive(Debug, Default)]
pub struct Gate(AtomicU8);

impl Gate {
    const RUNNING: u8 = 0;
    const CANCELLED: u8 = 1;
    const COMMITTED: u8 = 2;

    fn take(&self, state: u8) -> bool {
        self.0
            .compare_exchange(Self::RUNNING, state, Ordering::SeqCst, Ordering::SeqCst)
            .map_or_else(|now| now == state, |_| true)
    }

    /// 入れ替えが始まっていれば false
    pub fn cancel(&self) -> bool {
        self.take(Self::CANCELLED)
    }

    fn commit(&self) -> bool {
        self.take(Self::COMMITTED)
    }

    fn check(&self) -> Result<(), String> {
        if self.0.load(Ordering::SeqCst) == Self::CANCELLED {
            return Err("cancelled".to_string());
        }
        Ok(())
    }
}

/// アプリ内で更新できない理由
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Blocker {
    UnsupportedPlatform,
    CargoBuildOutput,
    CargoInstalled,
    NotWritable,
    MissingPackage,
    UnknownExecutable,
}

impl std::fmt::Display for Blocker {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::UnsupportedPlatform => "in-app update is not supported on this platform",
            Self::CargoBuildOutput => "this executable is a cargo build output",
            Self::CargoInstalled => "installed with cargo install (run cargo install again)",
            Self::NotWritable => "the folder of the executable is not writable",
            Self::MissingPackage => "the release has no verifiable package for this platform",
            Self::UnknownExecutable => "cannot locate the running executable",
        })
    }
}

/// `cargo install` の置き場所の候補
pub fn cargo_bin_dirs() -> Vec<PathBuf> {
    let env = |name| std::env::var_os(name).map(PathBuf::from);
    [
        env("CARGO_HOME").map(|d| d.join("bin")),
        env("HOME").map(|d| d.join(".cargo").join("bin")),
    ]
    .into_iter()
    .flatten()
    .map(|d| d.canonicalize().unwrap_or(d))
    .collect()
}

/// `exe`（リンクをたどった後のパス）を入れ替えられるか調べる。
pub fn find_target(
    exe: &Path,
    package_name: Option<&str>,
    cargo_bins: &[PathBuf],
) -> Result<PathBuf, Blocker> {
    if package_name.is_none() {
        return Err(Blocker::UnsupportedPlatform);
    }
    let parent = exe.parent().ok_or(Blocker::UnknownExecutable)?;
    // フォルダ名の target では見ない: CARGO_TARGET_DIR で変わる。cargo は出力先に .cargo-lock を置く
    if exe
        .ancestors()
        .skip(1)
        .any(|d| d.join(".cargo-lock").exists())
    {
        return Err(Blocker::CargoBuildOutput);
    }
    if cargo_bins.iter().any(|d| d == parent) {
        return Err(Blocker::CargoInstalled);
    }
    // 権限の値からは ACL などを読み切れないので、実際に作って確かめる
    Staging::create(parent).map_err(|_| Blocker::NotWritable)?;
    Ok(exe.to_path_buf())
}

/// 実行ファイルの隣に作る作業フォルダ。同じファイルシステムなので rename が原子的になる。
struct Staging {
    dir: PathBuf,
    /// 生きている間は排他ロックを持つ。掃除する側はこれで使用中かを見分ける
    _lock: Option<File>,
}

impl Staging {
    fn create(parent: &Path) -> io::Result<Self> {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let n = NEXT.fetch_add(1, Ordering::Relaxed);
        let nanos = SystemTime::now()
            .duration_since(SystemTime::UNIX_EPOCH)
            .map_or(0, |d| d.as_nanos());
        let dir = parent.join(format!(
            "{STAGING_PREFIX}{}-{nanos}-{n}",
            std::process::id()
        ));
        fs::create_dir(&dir)?;
        Ok(Self {
            _lock: lock(&dir),
            dir,
        })
    }
}

/// ロックを取ってから名前を付ける: 未ロックの lock が一瞬でも見えると消されうる。
/// ロックできないファイルシステムでは None で、古さだけで判断される。
fn lock(dir: &Path) -> Option<File> {
    let tmp = dir.join("lock.tmp");
    let file = File::create_new(&tmp).ok()?;
    file.try_lock().ok()?;
    fs::rename(&tmp, dir.join(LOCK_NAME)).ok()?;
    Some(file)
}

impl Drop for Staging {
    fn drop(&mut self) {
        // Windows は開いたままのファイルがあると消せないことがある
        self._lock = None;
        let _ = fs::remove_dir_all(&self.dir);
    }
}

/// Ctrl+C などで残った作業フォルダを消す。別の更新が使っているものは残す。
fn remove_stale_staging(parent: &Path) {
    let Ok(entries) = fs::read_dir(parent) else {
        return;
    };
    for entry in entries.flatten() {
        let ours = entry
            .file_name()
            .to_string_lossy()
            .starts_with(STAGING_PREFIX);
        // file_type はリンクをたどらない
        if !ours || !entry.file_type().is_ok_and(|t| t.is_dir()) {
            continue;
        }
        let abandoned = match File::open(entry.path().join(LOCK_NAME)) {
            Ok(file) => file.try_lock().is_ok(),
            Err(_) => entry
                .metadata()
                .and_then(|m| m.modified())
                .is_ok_and(|t| t.elapsed().is_ok_and(|age| age > STALE_STAGING)),
        };
        if abandoned {
            let _ = fs::remove_dir_all(entry.path());
        }
    }
}

fn text(e: io::Error) -> String {
    e.to_string()
}

/// ダウンロード、照合、展開、起動確認をして `target` を置き換える。
#[allow(clippy::too_many_arguments)]
pub fn install(
    target: &Path,
    version: &str,
    package: &Package,
    download: Arc<Download>,
    gate: &Gate,
    received: &AtomicU64,
    limits: Limits,
) -> Result<(), String> {
    let parent = target.parent().ok_or("no parent folder")?;
    remove_stale_staging(parent);
    let staging = Staging::create(parent).map_err(text)?;

    let archive = staging.dir.join("archive");
    let digest = save(
        download,
        version,
        &archive,
        package.size,
        gate,
        received,
        limits.idle,
    )?;
    if !digest.eq_ignore_ascii_case(&package.sha256) {
        return Err("SHA-256 mismatch".to_string());
    }

    let binary = staging.dir.join(BINARY_NAME);
    extract(&archive, &binary)?;
    copy_permissions(target, &binary)?;
    verify(&binary, version, &staging.dir, gate, limits.verify)?;

    if !gate.commit() {
        return Err("cancelled".to_string());
    }
    fs::rename(&binary, target).map_err(text)
}

/// `path` に書いて SHA-256 を返す。
fn save(
    download: Arc<Download>,
    version: &str,
    path: &Path,
    size: u64,
    gate: &Gate,
    received: &AtomicU64,
    idle: Duration,
) -> Result<String, String> {
    // 別スレッドで読む: 接続や read で止まっていても、中止と打ち切りを効かせるため
    let (tx, rx) = mpsc::sync_channel::<Result<Vec<u8>, String>>(4);
    let version = version.to_string();
    thread::spawn(move || {
        let mut source = match download(&version) {
            Ok(source) => source,
            Err(e) => return drop(tx.send(Err(e))),
        };
        loop {
            let mut chunk = vec![0; 64 * 1024];
            let result = source.read(&mut chunk).map_err(text).map(|n| {
                chunk.truncate(n);
                chunk
            });
            let last = result.as_ref().map_or(true, Vec::is_empty);
            if tx.send(result).is_err() || last {
                break;
            }
        }
    });

    let mut file = File::create_new(path).map_err(text)?;
    let mut hasher = Sha256::new();
    let mut total = 0;
    let mut last_received = Instant::now();
    loop {
        gate.check()?;
        let chunk = match rx.recv_timeout(TICK) {
            Ok(result) => result?,
            Err(RecvTimeoutError::Timeout) if last_received.elapsed() < idle => continue,
            Err(RecvTimeoutError::Timeout) => return Err("the download stalled".to_string()),
            Err(RecvTimeoutError::Disconnected) => return Err("the download failed".to_string()),
        };
        if chunk.is_empty() {
            break;
        }
        last_received = Instant::now();
        total += chunk.len() as u64;
        // 照合は最後なので、ここで止めないとディスクを使い切るまで書き続けうる
        if total > size {
            return Err("the download is larger than expected".to_string());
        }
        hasher.update(&chunk);
        file.write_all(&chunk).map_err(text)?;
        received.store(total, Ordering::Relaxed);
    }
    Ok(hasher
        .finalize()
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect())
}

/// 通常ファイル `txmerge` だけを取り出す。
fn extract(archive: &Path, binary: &Path) -> Result<(), String> {
    let file = File::open(archive).map_err(text)?;
    let mut archive = tar::Archive::new(GzDecoder::new(file));
    for entry in archive.entries().map_err(text)? {
        let entry = entry.map_err(text)?;
        let wanted = entry
            .path()
            .map_err(text)?
            .components()
            .filter(|c| *c != Component::CurDir)
            .eq([Component::Normal(BINARY_NAME.as_ref())]);
        if !wanted {
            continue;
        }
        if !entry.header().entry_type().is_file() {
            return Err(format!("{BINARY_NAME} is not a regular file"));
        }
        let size = entry.size();
        if size > MAX_BINARY_BYTES {
            return Err(format!("{BINARY_NAME} is too large"));
        }
        // Entry::unpack は使わない: アーカイブ側の権限や種別を引き継いでしまう
        let mut out = File::create_new(binary).map_err(text)?;
        let copied = io::copy(&mut entry.take(size), &mut out).map_err(text)?;
        if copied != size {
            return Err("the archive is truncated".to_string());
        }
        // 入れ替え直後に電源が落ちても、中身の無いファイルを残さない
        return out.sync_all().map_err(text);
    }
    Err(format!("{BINARY_NAME} is not in the archive"))
}

#[cfg(unix)]
fn copy_permissions(from: &Path, to: &Path) -> Result<(), String> {
    use std::os::unix::fs::PermissionsExt;
    let mode = fs::metadata(from).map_err(text)?.permissions().mode();
    // setuid などは引き継がない
    let permissions = fs::Permissions::from_mode((mode & 0o777) | 0o100);
    fs::set_permissions(to, permissions).map_err(text)
}

#[cfg(not(unix))]
fn copy_permissions(_from: &Path, _to: &Path) -> Result<(), String> {
    Ok(())
}

/// 起動できて `version` を名乗ることを確かめる。
fn verify(
    binary: &Path,
    version: &str,
    dir: &Path,
    gate: &Gate,
    limit: Duration,
) -> Result<(), String> {
    let output = dir.join("version");
    let mut command = Command::new(binary);
    // pipe にしない: 子が残したプロセスが握ると読み終わらない
    command
        .arg("--version")
        .stdin(Stdio::null())
        .stdout(File::create_new(&output).map_err(text)?)
        .stderr(Stdio::null());
    let mut retries = 0;
    let mut child = loop {
        match command.spawn() {
            // 別スレッドの fork が書き込み中の fd を一瞬引き継ぐと起きる
            Err(e) if e.kind() == io::ErrorKind::ExecutableFileBusy && retries < 20 => {
                retries += 1;
                thread::sleep(TICK);
            }
            result => break result.map_err(|e| format!("the new version does not start: {e}"))?,
        }
    };
    let started = Instant::now();
    let status = loop {
        if let Some(status) = child.try_wait().map_err(text)? {
            break status;
        }
        let stop = gate.check().and_then(|()| {
            (started.elapsed() < limit)
                .then_some(())
                .ok_or_else(|| "the new version did not respond".to_string())
        });
        if let Err(e) = stop {
            let _ = child.kill();
            let _ = child.wait();
            return Err(e);
        }
        thread::sleep(TICK);
    };
    if !status.success() {
        return Err(format!("the new version does not start: {status}"));
    }
    let mut found = Vec::new();
    File::open(&output)
        .and_then(|f| f.take(256).read_to_end(&mut found))
        .map_err(text)?;
    let found = String::from_utf8_lossy(&found);
    if found.trim() != format!("{BINARY_NAME} {version}") {
        return Err(format!("the new version is not {version}"));
    }
    Ok(())
}

#[cfg(test)]
pub mod tests {
    use super::*;

    pub struct Dir(pub PathBuf);

    impl Dir {
        pub fn new(name: &str) -> Self {
            let dir = std::env::temp_dir().join(format!("txm-upd-{name}-{}", std::process::id()));
            let _ = fs::remove_dir_all(&dir);
            fs::create_dir_all(dir.join("bin")).unwrap();
            Self(dir.canonicalize().unwrap())
        }

        pub fn exe(&self) -> PathBuf {
            self.0.join("bin").join(BINARY_NAME)
        }

        /// 実行ファイルの隣にあるものの名前
        pub fn siblings(&self) -> Vec<String> {
            let mut names: Vec<String> = fs::read_dir(self.0.join("bin"))
                .unwrap()
                .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
                .collect();
            names.sort();
            names
        }
    }

    impl Drop for Dir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn only_an_installed_executable_can_be_updated() {
        // What: 配布外の環境、cargo の出力、cargo install は対象外。調べた跡は残さない。
        let dir = Dir::new("where");
        let exe = dir.exe();
        let name = Some("x.tar.gz");
        assert_eq!(find_target(&exe, name, &[]), Ok(exe.clone()));
        assert!(dir.siblings().is_empty());
        assert_eq!(
            find_target(&exe, None, &[]),
            Err(Blocker::UnsupportedPlatform)
        );
        assert_eq!(
            find_target(&exe, name, &[dir.0.join("bin")]),
            Err(Blocker::CargoInstalled)
        );
        assert_eq!(
            find_target(&dir.0.join("missing").join(BINARY_NAME), name, &[]),
            Err(Blocker::NotWritable)
        );
        fs::write(dir.0.join(".cargo-lock"), "").unwrap();
        assert_eq!(find_target(&exe, name, &[]), Err(Blocker::CargoBuildOutput));
        let this_test = std::env::current_exe().unwrap();
        assert_eq!(
            find_target(&this_test, name, &[]),
            Err(Blocker::CargoBuildOutput)
        );
    }

    #[test]
    fn only_abandoned_staging_folders_are_removed() {
        // What: 持ち主のいない作業フォルダだけを消す。使用中や無関係のものは残す。
        let dir = Dir::new("stale");
        let bin = dir.0.join("bin");
        let running = Staging::create(&bin).unwrap();
        let abandoned = bin.join(format!("{STAGING_PREFIX}dead"));
        fs::create_dir(&abandoned).unwrap();
        File::create(abandoned.join(LOCK_NAME)).unwrap();
        // lock を作る前かもしれない新しいもの
        let starting = bin.join(format!("{STAGING_PREFIX}new"));
        fs::create_dir(&starting).unwrap();
        let other = bin.join("other");
        fs::create_dir(&other).unwrap();
        File::create(other.join(LOCK_NAME)).unwrap();

        remove_stale_staging(&bin);
        assert!(!abandoned.exists());
        assert!(running.dir.exists() && starting.exists() && other.exists());
    }

    #[cfg(unix)]
    #[test]
    fn an_old_staging_folder_without_a_lock_is_removed() {
        // What: lock の無いものは十分に古ければ消す。
        let dir = Dir::new("old");
        let old = dir.0.join("bin").join(format!("{STAGING_PREFIX}old"));
        fs::create_dir(&old).unwrap();
        let past = SystemTime::now() - STALE_STAGING - Duration::from_secs(60);
        File::open(&old).unwrap().set_modified(past).unwrap();
        remove_stale_staging(&dir.0.join("bin"));
        assert!(!old.exists());
    }

    #[test]
    fn cancel_and_commit_are_exclusive() {
        // What: 中止が先なら入れ替えず、入れ替えが先なら中止できない。
        let gate = Gate::default();
        assert!(gate.cancel());
        assert!(!gate.commit());
        let gate = Gate::default();
        assert!(gate.commit());
        assert!(!gate.cancel());
    }

    #[cfg(unix)]
    pub use unix::{fake_release, write_exe};

    #[cfg(unix)]
    mod unix {
        use std::os::unix::fs::PermissionsExt;
        use std::sync::atomic::AtomicBool;

        use flate2::Compression;
        use flate2::write::GzEncoder;

        use super::*;

        pub fn write_exe(path: &Path, script: &str) {
            fs::write(path, script).unwrap();
            fs::set_permissions(path, fs::Permissions::from_mode(0o755)).unwrap();
        }

        fn version_script(version: &str) -> String {
            format!("#!/bin/sh\necho txmerge {version}\n")
        }

        fn archive(entries: &[(&str, tar::EntryType, &str)]) -> Vec<u8> {
            let mut builder = tar::Builder::new(GzEncoder::new(Vec::new(), Compression::fast()));
            for (name, kind, content) in entries {
                let mut header = tar::Header::new_gnu();
                header.set_entry_type(*kind);
                header.set_mode(0o644);
                if kind.is_symlink() {
                    header.set_size(0);
                    builder.append_link(&mut header, name, content).unwrap();
                } else {
                    header.set_size(content.len() as u64);
                    builder
                        .append_data(&mut header, name, content.as_bytes())
                        .unwrap();
                }
            }
            builder.into_inner().unwrap().finish().unwrap()
        }

        fn package_of(bytes: &[u8]) -> Package {
            Package {
                size: bytes.len() as u64,
                sha256: Sha256::digest(bytes)
                    .iter()
                    .map(|b| format!("{b:02x}"))
                    .collect(),
            }
        }

        fn release_with(script: &str) -> (Vec<u8>, Package) {
            let file = tar::EntryType::Regular;
            let bytes = archive(&[("LICENSE", file, "MIT"), (BINARY_NAME, file, script)]);
            let package = package_of(&bytes);
            (bytes, package)
        }

        pub fn fake_release(version: &str) -> (Vec<u8>, Package) {
            release_with(&version_script(version))
        }

        fn source(bytes: Vec<u8>) -> Arc<Download> {
            Arc::new(move |_| Ok(Box::new(io::Cursor::new(bytes.clone())) as Source))
        }

        /// 何も返さず止まったままの接続
        struct Stalled;

        impl Read for Stalled {
            fn read(&mut self, _: &mut [u8]) -> io::Result<usize> {
                thread::sleep(Duration::from_secs(60));
                Ok(0)
            }
        }

        fn stalled() -> Arc<Download> {
            Arc::new(|_| Ok(Box::new(Stalled) as Source))
        }

        fn limits() -> Limits {
            Limits {
                idle: Duration::from_secs(20),
                verify: Duration::from_secs(20),
            }
        }

        fn run(
            dir: &Dir,
            package: &Package,
            download: Arc<Download>,
            limits: Limits,
        ) -> Result<(), String> {
            install(
                &dir.exe(),
                "9.0.0",
                package,
                download,
                &Gate::default(),
                &AtomicU64::new(0),
                limits,
            )
        }

        fn old_exe(dir: &Dir) -> String {
            let old = version_script("0.0.1");
            write_exe(&dir.exe(), &old);
            old
        }

        fn assert_untouched(dir: &Dir, old: &str) {
            assert_eq!(fs::read_to_string(dir.exe()).unwrap(), old);
            assert_eq!(dir.siblings(), [BINARY_NAME]);
        }

        #[test]
        fn a_verified_update_replaces_the_executable() {
            // What: 中身が新しい版になり、権限は元のまま。作業フォルダは残らない。
            let dir = Dir::new("ok");
            old_exe(&dir);
            fs::set_permissions(dir.exe(), fs::Permissions::from_mode(0o750)).unwrap();
            let (bytes, package) = fake_release("9.0.0");
            let received = AtomicU64::new(0);
            let gate = Gate::default();
            install(
                &dir.exe(),
                "9.0.0",
                &package,
                source(bytes),
                &gate,
                &received,
                limits(),
            )
            .unwrap();
            assert_eq!(
                fs::read_to_string(dir.exe()).unwrap(),
                version_script("9.0.0")
            );
            let mode = fs::metadata(dir.exe()).unwrap().permissions().mode();
            assert_eq!(mode & 0o7777, 0o750);
            assert_eq!(received.into_inner(), package.size);
            assert_eq!(dir.siblings(), [BINARY_NAME]);
            assert!(!gate.cancel());
        }

        #[test]
        fn a_rejected_download_leaves_everything_untouched() {
            // What: どの失敗でも元の実行ファイルだけが残る。
            let dir = Dir::new("reject");
            let old = old_exe(&dir);
            let (bytes, good) = fake_release("9.0.0");
            let fails = |package: &Package, download: Arc<Download>, expected: &str| {
                let error = run(&dir, package, download, limits()).unwrap_err();
                assert!(error.contains(expected), "{expected}: {error}");
                assert_untouched(&dir, &old);
            };

            let wrong_hash = Package {
                sha256: "00".repeat(32),
                ..good.clone()
            };
            fails(&wrong_hash, source(bytes.clone()), "SHA-256 mismatch");
            let too_small = Package {
                size: good.size - 1,
                ..good.clone()
            };
            fails(&too_small, source(bytes.clone()), "larger");
            let cut = bytes[..bytes.len() / 2].to_vec();
            fails(&good, source(cut.clone()), "SHA-256 mismatch");
            fails(&good, Arc::new(|_| Err("HTTP 404".to_string())), "HTTP 404");

            // digest は合うが中身が壊れているもの
            let rejects = |bytes: Vec<u8>, expected: &str| {
                fails(&package_of(&bytes), source(bytes), expected);
            };
            rejects(cut, "");
            rejects(b"not a tar.gz".to_vec(), "");
            let file = tar::EntryType::Regular;
            rejects(archive(&[("other", file, "x")]), "not in the archive");
            rejects(archive(&[("sub/txmerge", file, "x")]), "not in the archive");
            rejects(
                archive(&[(BINARY_NAME, tar::EntryType::Symlink, "/bin/sh")]),
                "not a regular file",
            );

            let rejects_script = |script: &str, expected: &str| {
                let (bytes, package) = release_with(script);
                fails(&package, source(bytes), expected);
            };
            rejects_script(&version_script("9.0.1"), "is not 9.0.0");
            rejects_script("#!/bin/sh\nexit 1\n", "does not start");
            rejects_script("#!/nonexistent\n", "does not start");
        }

        #[test]
        fn a_hung_new_version_is_killed() {
            // What: --version が返らない版は打ち切る。
            let dir = Dir::new("hang");
            let old = old_exe(&dir);
            let (bytes, package) = release_with("#!/bin/sh\nexec sleep 30\n");
            let limits = Limits {
                verify: Duration::from_millis(200),
                ..limits()
            };
            let started = Instant::now();
            let error = run(&dir, &package, source(bytes), limits).unwrap_err();
            assert!(error.contains("did not respond"), "{error}");
            assert!(started.elapsed() < Duration::from_secs(10));
            assert_untouched(&dir, &old);
        }

        #[test]
        fn a_stalled_download_times_out() {
            // What: 何も届かない接続は打ち切る。
            let dir = Dir::new("stall");
            let old = old_exe(&dir);
            let (_, package) = fake_release("9.0.0");
            let limits = Limits {
                idle: Duration::from_millis(200),
                ..limits()
            };
            let error = run(&dir, &package, stalled(), limits).unwrap_err();
            assert!(error.contains("stalled"), "{error}");
            assert_untouched(&dir, &old);
        }

        #[test]
        fn cancel_stops_a_stalled_download() {
            // What: 接続が止まっていても中止でき、作業フォルダが消える。
            let dir = Dir::new("cancel");
            let old = old_exe(&dir);
            let (_, package) = fake_release("9.0.0");
            let gate = Arc::new(Gate::default());
            let cancelled = Arc::new(AtomicBool::new(false));
            let canceller = {
                let (gate, cancelled) = (gate.clone(), cancelled.clone());
                thread::spawn(move || {
                    thread::sleep(Duration::from_millis(200));
                    cancelled.store(gate.cancel(), Ordering::SeqCst);
                })
            };
            let result = install(
                &dir.exe(),
                "9.0.0",
                &package,
                stalled(),
                &gate,
                &AtomicU64::new(0),
                limits(),
            );
            canceller.join().unwrap();
            assert_eq!(result, Err("cancelled".to_string()));
            assert!(cancelled.load(Ordering::SeqCst));
            assert_untouched(&dir, &old);
        }

        #[test]
        fn a_read_only_folder_cannot_be_updated() {
            // What: 書き込めない場所では理由を返す。
            let dir = Dir::new("readonly");
            let bin = dir.0.join("bin");
            fs::set_permissions(&bin, fs::Permissions::from_mode(0o555)).unwrap();
            // root は権限を無視して書ける
            let writable = fs::write(bin.join("probe"), "").is_ok();
            let result = find_target(&dir.exe(), Some("x"), &[]);
            fs::set_permissions(&bin, fs::Permissions::from_mode(0o755)).unwrap();
            if !writable {
                assert_eq!(result, Err(Blocker::NotWritable));
            }
        }
    }
}
