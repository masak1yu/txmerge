//! 行バッファは改行を持たないので、読み込んだときの改行を覚えて保存時に戻す。

use std::cmp::Reverse;
use std::time::{Duration, Instant};

use similar::{Algorithm, DiffOp, capture_diff_slices_deadline};

/// 超えると行の対応が粗くなり、混在ファイルで一部の改行が最多のものに変わりうる
const DIFF_TIMEOUT: Duration = Duration::from_secs(2);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Eol {
    Lf,
    CrLf,
    Cr,
}

impl Eol {
    fn as_str(self) -> &'static str {
        match self {
            Self::Lf => "\n",
            Self::CrLf => "\r\n",
            Self::Cr => "\r",
        }
    }
}

/// 改行ごとに分けた内容。空のファイルは 0 行、改行 1 つだけのファイルは空の 1 行になる。
#[derive(Debug, Clone, Default)]
pub struct Text {
    pub lines: Vec<String>,
    /// 末尾に改行が無ければ、`lines` より 1 つ少ない
    eols: Vec<Eol>,
}

impl Text {
    pub fn parse(text: &str) -> Self {
        let mut parsed = Self::default();
        let mut rest = text;
        while let Some(at) = rest.find(['\r', '\n']) {
            let eol = if rest[at..].starts_with("\r\n") {
                Eol::CrLf
            } else if rest[at..].starts_with('\r') {
                Eol::Cr
            } else {
                Eol::Lf
            };
            parsed.lines.push(rest[..at].to_string());
            parsed.eols.push(eol);
            rest = &rest[at + eol.as_str().len()..];
        }
        if !rest.is_empty() {
            parsed.lines.push(rest.to_string());
        }
        parsed
    }

    /// 最も多い改行。同数なら先に出てきたもの
    fn main_eol(&self) -> Option<Eol> {
        [Eol::Lf, Eol::CrLf, Eol::Cr]
            .into_iter()
            .filter_map(|eol| {
                let first = self.eols.iter().position(|e| *e == eol)?;
                let count = self.eols.iter().filter(|e| **e == eol).count();
                Some((count, Reverse(first), eol))
            })
            .max_by_key(|(count, first, _)| (*count, *first))
            .map(|(.., eol)| eol)
    }

    fn ends_with_eol(&self) -> bool {
        self.eols.len() == self.lines.len()
    }

    /// `lines` に、この内容の改行を付ける。決められないときは `others` の改行に合わせる。
    pub fn restore(&self, lines: &[String], others: &[&Text]) -> String {
        let reference = others.iter().find(|t| !t.lines.is_empty());
        let eol = self
            .main_eol()
            .or_else(|| reference.and_then(|t| t.main_eol()))
            .unwrap_or(Eol::Lf);
        let ends_with_eol = if self.lines.is_empty() {
            reference.is_none_or(|t| t.ends_with_eol())
        } else {
            self.ends_with_eol()
        };

        let mut eols = vec![eol; lines.len()];
        if self.eols.iter().any(|e| *e != eol) {
            let deadline = Some(Instant::now() + DIFF_TIMEOUT);
            let ops = capture_diff_slices_deadline(Algorithm::Myers, &self.lines, lines, deadline);
            for op in ops {
                let (old, new) = match op {
                    DiffOp::Equal {
                        old_index,
                        new_index,
                        len,
                    } => (old_index..old_index + len, new_index..new_index + len),
                    DiffOp::Replace { .. } => (op.old_range(), op.new_range()),
                    _ => continue,
                };
                for (from, to) in old.zip(new) {
                    if let Some(original) = self.eols.get(from) {
                        eols[to] = *original;
                    }
                }
            }
        }

        let mut text = String::new();
        for (i, (line, eol)) in lines.iter().zip(eols).enumerate() {
            text.push_str(line);
            if i + 1 < lines.len() || ends_with_eol {
                text.push_str(eol.as_str());
            }
        }
        text
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn lines(lines: &[&str]) -> Vec<String> {
        lines.iter().map(|l| l.to_string()).collect()
    }

    #[test]
    fn unchanged_lines_are_restored_exactly() {
        // What: 変えなければ、どの改行の組み合わせでも元に戻る。
        for text in [
            "",
            "\n",
            "\r\n",
            "a",
            "a\nb",
            "a\r\nb\r\n",
            "a\r\nb\nc\rd",
            "a\rb\r",
            "\r\r\n\n",
            "a\n\r\nb",
            "日本\r\n語",
        ] {
            let parsed = Text::parse(text);
            assert_eq!(parsed.restore(&parsed.lines, &[]), text, "{text:?}");
        }
    }

    #[test]
    fn mixed_line_endings_stay_on_their_lines() {
        // What: 挿入・削除・変更をしても、他の行の改行は変わらない。
        let text = Text::parse("a\nb\r\nc\nd\r\ne\n");
        let restore = |l: &[&str]| text.restore(&lines(l), &[]);
        assert_eq!(restore(&["a", "b", "c", "d", "e"]), "a\nb\r\nc\nd\r\ne\n");
        assert_eq!(restore(&["a", "B", "c", "d", "e"]), "a\nB\r\nc\nd\r\ne\n");
        assert_eq!(
            restore(&["new", "a", "b", "c", "d", "e"]),
            "new\na\nb\r\nc\nd\r\ne\n"
        );
        assert_eq!(restore(&["b", "d", "e"]), "b\r\nd\r\ne\n");
    }

    #[test]
    fn added_lines_use_the_main_line_ending() {
        // What: 足した行には最も多い改行を使う。末尾改行の無いファイルは無いまま。
        let restore = |text: &str, l: &[&str]| Text::parse(text).restore(&lines(l), &[]);
        assert_eq!(restore("a\r\nb\r\n", &["a", "b", "c"]), "a\r\nb\r\nc\r\n");
        assert_eq!(
            restore("a\nb\r\nc\r\n", &["a", "b", "c", "d"]),
            "a\nb\r\nc\r\nd\r\n"
        );
        assert_eq!(restore("a\r\nb", &["a", "b", "c"]), "a\r\nb\r\nc");
        assert_eq!(restore("a", &["a", "b"]), "a\nb");
        // 同数なら先に出てきた改行
        assert_eq!(restore("a\r\nb\n", &["a", "b", "c"]), "a\r\nb\nc\r\n");
    }

    #[test]
    fn large_mixed_files_are_restored_quickly() {
        // What: 20 万行の混在ファイルで 1 行変えても、他の改行を保ったまま数秒で終わる。
        let text: String = (0..200_000)
            .map(|i| format!("line {i}{}", if i % 2 == 0 { "\n" } else { "\r\n" }))
            .collect();
        let parsed = Text::parse(&text);
        let mut lines = parsed.lines.clone();
        lines[100_000] = "changed".into();
        let started = Instant::now();
        let restored = parsed.restore(&lines, &[]);
        assert_eq!(restored, text.replace("line 100000\n", "changed\n"));
        assert!(started.elapsed() < Duration::from_secs(10));
    }

    #[test]
    fn a_new_file_follows_the_other_pane() {
        // What: 空のファイルは相手の改行と末尾に合わせ、相手も無ければ LF・末尾改行あり。
        let new = Text::default();
        let (crlf, open) = (Text::parse("x\r\ny\r\n"), Text::parse("x\r\ny"));
        let l = lines(&["a", "b"]);
        assert_eq!(new.restore(&l, &[&new, &crlf]), "a\r\nb\r\n");
        assert_eq!(new.restore(&l, &[&open]), "a\r\nb");
        assert_eq!(new.restore(&l, &[&new]), "a\nb\n");
        assert_eq!(new.restore(&[], &[&crlf]), "");
    }
}
