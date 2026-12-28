//! 新しい版があるかを GitHub に問い合わせる。利用者が操作したときだけ呼ぶ。

use std::io::Read;
use std::time::Duration;

/// 応答に含まれる URL は使わない
pub const RELEASES_URL: &str = "https://github.com/masak1yu/txmerge/releases/latest";
const API_URL: &str = "https://api.github.com/repos/masak1yu/txmerge/releases/latest";
const DOWNLOAD_BASE: &str = "https://github.com/masak1yu/txmerge/releases/download";
// 版や利用状況は送らない
const USER_AGENT: &str = "txmerge";
const TIMEOUT: Duration = Duration::from_secs(10);
// 全体の上限。無通信の打ち切りと中止は受け取る側で行う
const BODY_TIMEOUT: Duration = Duration::from_secs(30 * 60);
const MAX_RESPONSE_BYTES: u64 = 1024 * 1024;
const MAX_PACKAGE_BYTES: u64 = 200 * 1024 * 1024;
const MAX_NOTES_CHARS: usize = 20_000;

/// この環境向けの配布ファイル名。配布していなければ None
pub const PACKAGE_NAME: Option<&str> = if cfg!(all(target_os = "linux", target_arch = "x86_64")) {
    Some("txmerge-linux-x86_64.tar.gz")
} else if cfg!(all(target_os = "macos", target_arch = "aarch64")) {
    Some("txmerge-macos-aarch64.tar.gz")
} else {
    None
};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CheckError {
    Network(String),
    RateLimited,
    Unexpected(String),
}

impl std::fmt::Display for CheckError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Network(e) => write!(f, "network error: {e}"),
            Self::RateLimited => write!(f, "GitHub rate limit exceeded. Try again later."),
            Self::Unexpected(e) => write!(f, "unexpected response: {e}"),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Package {
    pub size: u64,
    pub sha256: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Release {
    pub version: String,
    pub notes: String,
    pub package: Option<Package>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Check {
    UpToDate,
    Available(Release),
}

/// `fetch` で取った応答を `current` 版と比べる。
pub fn check(
    current: &str,
    package_name: Option<&str>,
    fetch: impl FnOnce() -> Result<String, CheckError>,
) -> Result<Check, CheckError> {
    let unexpected = |what: &str| CheckError::Unexpected(what.to_string());
    let body = fetch()?;
    let json: serde_json::Value =
        serde_json::from_str(&body).map_err(|e| CheckError::Unexpected(e.to_string()))?;
    let tag = json["tag_name"]
        .as_str()
        .ok_or_else(|| unexpected("no tag_name"))?;
    let latest = parse_version(tag).ok_or_else(|| unexpected(&format!("bad tag {tag}")))?;
    let current = parse_version(current).ok_or_else(|| unexpected("bad current version"))?;
    if latest <= current {
        return Ok(Check::UpToDate);
    }
    let (major, minor, patch) = latest;
    Ok(Check::Available(Release {
        version: format!("{major}.{minor}.{patch}"),
        notes: json["body"]
            .as_str()
            .unwrap_or_default()
            .chars()
            .take(MAX_NOTES_CHARS)
            .collect::<String>()
            .replace("\r\n", "\n"),
        package: package_name.and_then(|name| find_package(&json, name)),
    }))
}

fn find_package(release: &serde_json::Value, name: &str) -> Option<Package> {
    let asset = release["assets"]
        .as_array()?
        .iter()
        .find(|a| a["name"] == name)?;
    let size = asset["size"].as_u64()?;
    let sha256 = asset["digest"].as_str()?.strip_prefix("sha256:")?;
    let valid = size <= MAX_PACKAGE_BYTES
        && sha256.len() == 64
        && sha256.bytes().all(|b| b.is_ascii_hexdigit());
    valid.then(|| Package {
        size,
        sha256: sha256.to_ascii_lowercase(),
    })
}

/// `v1.2.3` か `1.2.3` を数の組にする。
pub fn parse_version(text: &str) -> Option<(u64, u64, u64)> {
    let mut parts = text.strip_prefix('v').unwrap_or(text).split('.');
    let mut next = || {
        let part = parts.next()?;
        // u64 の parse は "+1" も通す
        if !part.bytes().all(|b| b.is_ascii_digit()) {
            return None;
        }
        part.parse().ok()
    };
    let version = (next()?, next()?, next()?);
    parts.next().is_none().then_some(version)
}

/// リリースノートなどは外部の文字列。端末の操作や表示の偽装に使える文字を落とす。
pub fn sanitize(text: &str) -> String {
    text.replace('\t', "    ")
        .chars()
        .filter(|&c| {
            c == '\n'
                || !(c.is_control()
                    || matches!(c, '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}'))
        })
        .collect()
}

pub fn download_url(version: &str, package_name: &str) -> String {
    format!("{DOWNLOAD_BASE}/v{version}/{package_name}")
}

pub fn fetch_latest() -> Result<String, CheckError> {
    let network = |e: ureq::Error| CheckError::Network(e.to_string());
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .timeout_global(Some(TIMEOUT))
        .https_only(true)
        .http_status_as_error(false)
        .user_agent(USER_AGENT)
        .build()
        .into();
    let mut response = agent
        .get(API_URL)
        .header("Accept", "application/vnd.github+json")
        .call()
        .map_err(network)?;
    let exhausted = response
        .headers()
        .get("x-ratelimit-remaining")
        .is_some_and(|v| v.as_bytes() == b"0");
    match response.status().as_u16() {
        200 => response
            .body_mut()
            .with_config()
            .limit(MAX_RESPONSE_BYTES)
            .read_to_string()
            .map_err(network),
        status => Err(status_error(status, exhausted)),
    }
}

/// 403 は社内プロキシも返すので、残り回数が 0 のときだけ回数制限とみなす。
fn status_error(status: u16, exhausted: bool) -> CheckError {
    match status {
        429 => CheckError::RateLimited,
        403 if exhausted => CheckError::RateLimited,
        _ => CheckError::Unexpected(format!("HTTP {status}")),
    }
}

pub fn download(version: &str) -> Result<Box<dyn Read + Send>, String> {
    let name = PACKAGE_NAME.ok_or("no package for this platform")?;
    // 全体の timeout_global は使わない: 遅い回線の正常なダウンロードまで切れる
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .timeout_resolve(Some(TIMEOUT))
        .timeout_connect(Some(TIMEOUT))
        .timeout_recv_response(Some(TIMEOUT))
        .timeout_recv_body(Some(BODY_TIMEOUT))
        .https_only(true)
        .user_agent(USER_AGENT)
        .build()
        .into();
    let response = agent
        .get(&download_url(version, name))
        .call()
        .map_err(|e| e.to_string())?;
    Ok(Box::new(response.into_body().into_reader()))
}

#[cfg(test)]
mod tests {
    use super::*;

    const NAME: &str = "txmerge-linux-x86_64.tar.gz";

    fn run(current: &str, body: &str) -> Result<Check, CheckError> {
        check(current, Some(NAME), || Ok(body.to_string()))
    }

    fn release(body: &str) -> Release {
        match run("0.1.0", body) {
            Ok(Check::Available(release)) => release,
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn versions_are_compared_as_numbers() {
        // What: 0.10 は 0.9 より新しい。同じ版と古い版は「最新」。
        let body = r#"{"tag_name":"v0.10.0","body":"a\r\nb"}"#;
        let expected = Check::Available(Release {
            version: "0.10.0".into(),
            notes: "a\nb".into(),
            package: None,
        });
        assert_eq!(run("0.9.9", body), Ok(expected));
        assert_eq!(run("0.10.0", body), Ok(Check::UpToDate));
        assert_eq!(run("0.10.1", body), Ok(Check::UpToDate));
    }

    #[test]
    fn a_bad_response_is_an_error() {
        // What: JSON でない、タグが無い、タグが版でない応答は「想定外」。通信の失敗はそのまま返す。
        for body in [
            "<html>",
            "{}",
            r#"{"tag_name":"latest"}"#,
            r#"{"tag_name":"v1.2"}"#,
            r#"{"tag_name":"v1.2.3.4"}"#,
            r#"{"tag_name":"v1.+2.3"}"#,
            r#"{"tag_name":"v1.2.3-rc1"}"#,
        ] {
            assert!(
                matches!(run("0.1.0", body), Err(CheckError::Unexpected(_))),
                "{body}"
            );
        }
        let network = CheckError::Network("down".into());
        assert_eq!(
            check("0.1.0", Some(NAME), || Err(network.clone())),
            Err(network.clone())
        );
    }

    #[test]
    fn only_this_platforms_package_with_a_digest_is_used() {
        // What: 名前の合う配布ファイルだけを選ぶ。digest が無い・不正なものは使わない。
        let hash = "Ab".repeat(32);
        let body = |assets: String| format!(r#"{{"tag_name":"v9.0.0","assets":[{assets}]}}"#);
        let ours = format!(r#"{{"name":"{NAME}","size":2,"digest":"sha256:{hash}"}}"#);
        let other = ours.replace(NAME, "txmerge-windows-x86_64.zip");
        assert_eq!(
            release(&body(format!("{other},{ours}"))).package,
            Some(Package {
                size: 2,
                sha256: "ab".repeat(32)
            })
        );
        for assets in [
            other,
            ours.replace(&format!("\"sha256:{hash}\""), "null"),
            ours.replace("sha256:", "md5:"),
            ours.replace(&hash, "abc"),
        ] {
            assert_eq!(release(&body(assets)).package, None);
        }
    }

    #[test]
    fn rate_limits_are_told_apart() {
        // What: 429 と、残り 0 の 403 だけが回数制限。
        assert_eq!(status_error(429, false), CheckError::RateLimited);
        assert_eq!(status_error(403, true), CheckError::RateLimited);
        assert!(matches!(
            status_error(403, false),
            CheckError::Unexpected(_)
        ));
        assert!(matches!(status_error(500, true), CheckError::Unexpected(_)));
    }

    #[test]
    fn control_characters_are_removed() {
        // What: ESC や双方向制御は消え、改行は残る。
        assert_eq!(sanitize("a\x1b[1m\tb\r\u{202e}\n"), "a[1m    b\n");
    }

    #[test]
    fn the_download_url_is_built_from_fixed_parts() {
        // What: 検証した版と固定の名前だけから組み立てる。
        assert_eq!(
            download_url("1.2.3", NAME),
            "https://github.com/masak1yu/txmerge/releases/download/v1.2.3/txmerge-linux-x86_64.tar.gz"
        );
    }
}
