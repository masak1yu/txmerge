//! 行の中の違いを、単語ごとに比べる

use std::time::Instant;

use similar::{Algorithm, ChangeTag, TextDiff};
use unicode_width::UnicodeWidthChar;

use super::engine::DiffOptions;
use crate::models::diff_line::WordDiffSegment;

#[derive(Clone, Copy, PartialEq)]
enum Kind {
    Word,
    Space,
    Kanji,
    Hiragana,
    Katakana,
    Symbol,
}

fn kind(c: char) -> Kind {
    match c {
        '\u{3041}'..='\u{309f}' => Kind::Hiragana,
        // 長音記号を含む
        '\u{30a1}'..='\u{30ff}' | '\u{31f0}'..='\u{31ff}' | '\u{ff66}'..='\u{ff9f}' => {
            Kind::Katakana
        }
        '々' | '\u{3400}'..='\u{9fff}' | '\u{f900}'..='\u{faff}' | '\u{20000}'..='\u{3ffff}' => {
            Kind::Kanji
        }
        _ if c.is_whitespace() => Kind::Space,
        _ if c.is_alphanumeric() || c == '_' => Kind::Word,
        _ => Kind::Symbol,
    }
}

/// 同じ種類の文字が続く範囲に分ける。記号は 1 文字ずつ。
/// 日本語は空白で区切られないので、文字の種類の変わり目を単語の切れ目とみなす。
fn tokenize(text: &str) -> Vec<&str> {
    let mut starts = Vec::new();
    let mut previous = None;
    let mut joined = false;
    for (at, c) in text.char_indices() {
        // 結合文字や絵文字のつなぎを離すと、別の文字として表示される
        let combining = c.width() == Some(0) && !c.is_control();
        if previous.is_some() && (combining || joined) {
            joined = c == '\u{200d}';
            continue;
        }
        joined = false;
        let current = kind(c);
        if previous != Some(current) || current == Kind::Symbol {
            starts.push(at);
        }
        previous = Some(current);
    }
    let ends = starts.iter().skip(1).copied().chain([text.len()]);
    starts.iter().zip(ends).map(|(s, e)| &text[*s..e]).collect()
}

/// 比べるときの形。無視する違いは、強調もしない
fn key(token: &str, options: &DiffOptions) -> String {
    if options.ignore_whitespace && token.trim().is_empty() {
        " ".to_string()
    } else if options.ignore_case {
        token.to_lowercase()
    } else {
        token.to_string()
    }
}

/// `deadline` を過ぎると、残りをまとめて「違う」とみなす
pub(super) fn compute_word_diff(
    left: &str,
    right: &str,
    options: &DiffOptions,
    deadline: Instant,
) -> (Vec<WordDiffSegment>, Vec<WordDiffSegment>) {
    let (left, right) = (tokenize(left), tokenize(right));
    let keys =
        |tokens: &[&str]| -> Vec<String> { tokens.iter().map(|t| key(t, options)).collect() };
    let (left_keys, right_keys) = (keys(&left), keys(&right));
    let left_refs: Vec<&str> = left_keys.iter().map(String::as_str).collect();
    let right_refs: Vec<&str> = right_keys.iter().map(String::as_str).collect();
    let diff = TextDiff::configure()
        .algorithm(Algorithm::Myers)
        .deadline(deadline)
        .diff_slices(&left_refs, &right_refs);

    let (mut left_segs, mut right_segs) = (Vec::new(), Vec::new());
    for change in diff.iter_all_changes() {
        let changed = change.tag() != ChangeTag::Equal;
        if let Some(i) = change.old_index() {
            push_segment(&mut left_segs, left[i], changed);
        }
        if let Some(i) = change.new_index() {
            push_segment(&mut right_segs, right[i], changed);
        }
    }
    (left_segs, right_segs)
}

fn push_segment(segs: &mut Vec<WordDiffSegment>, text: &str, changed: bool) {
    if let Some(last) = segs.last_mut()
        && last.changed == changed
    {
        last.text.push_str(text);
        return;
    }
    segs.push(WordDiffSegment {
        text: text.to_string(),
        changed,
    });
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::*;

    /// 違う部分を [ ] で囲む
    fn marked(left: &str, right: &str, options: &DiffOptions) -> (String, String) {
        let deadline = Instant::now() + Duration::from_secs(10);
        let (l, r) = compute_word_diff(left, right, options, deadline);
        let text =
            |segs: &[WordDiffSegment]| -> String { segs.iter().map(|s| s.text.as_str()).collect() };
        assert_eq!((text(&l).as_str(), text(&r).as_str()), (left, right));
        let show = |segs: Vec<WordDiffSegment>| -> String {
            segs.into_iter()
                .map(|s| {
                    if s.changed {
                        format!("[{}]", s.text)
                    } else {
                        s.text
                    }
                })
                .collect()
        };
        (show(l), show(r))
    }

    fn assert_marked(left: &str, right: &str, expected: (&str, &str)) {
        let (l, r) = marked(left, right, &DiffOptions::default());
        assert_eq!((l.as_str(), r.as_str()), expected);
    }

    #[test]
    fn identifiers_are_not_split() {
        // What: 似た綴りでも単語の途中で分けず、記号は 1 文字ずつ比べる。
        assert_marked(
            "let count = 1;",
            "let total = 1;",
            ("let [count] = 1;", "let [total] = 1;"),
        );
        assert_marked(
            "max_len(a)",
            "max_size(a)",
            ("[max_len](a)", "[max_size](a)"),
        );
        assert_marked("f(x)?;", "f(x, y)?;", ("f(x)?;", "f(x[, y])?;"));
        assert_marked("a==b", "a!=b", ("a[=]=b", "a[!]=b"));
        assert_marked("\tx", "  x", ("[\t]x", "[  ]x"));
    }

    #[test]
    fn japanese_is_split_by_script() {
        // What: 漢字・ひらがな・カタカナの変わり目で分け、変わった語だけを示す。
        assert_marked(
            "設定を変更する",
            "表示を変更する",
            ("[設定]を変更する", "[表示]を変更する"),
        );
        assert_marked(
            "サーバーを起動した。",
            "ブラウザーを起動します。",
            ("[サーバー]を起動[した]。", "[ブラウザー]を起動[します]。"),
        );
        assert_marked(
            "ポート8080で待つ",
            "ポート3000で待つ",
            ("ポート[8080]で待つ", "ポート[3000]で待つ"),
        );
    }

    #[test]
    fn joined_characters_stay_together() {
        // What: 濁点の結合文字と、つないだ絵文字は途中で分けない。
        assert_eq!(tokenize("は\u{3099}a"), ["は\u{3099}", "a"]);
        assert_eq!(tokenize("👩\u{200d}💻!"), ["👩\u{200d}💻", "!"]);
        assert_eq!(tokenize("e\u{301}t\u{e9}"), ["e\u{301}t\u{e9}"]);
        assert_eq!(tokenize("\u{301}a"), ["\u{301}", "a"]);
        assert!(tokenize("").is_empty());
    }

    #[test]
    fn ignored_differences_are_not_marked() {
        // What: 空白・大文字小文字を無視しているときは、その違いを示さない。表示は元の文字のまま。
        let options = DiffOptions {
            ignore_whitespace: true,
            ignore_case: true,
            ..DiffOptions::default()
        };
        let (l, r) = marked("Let  A = 1", "let a = 2", &options);
        assert_eq!((l.as_str(), r.as_str()), ("Let  A = [1]", "let a = [2]"));
    }

    #[test]
    fn long_lines_stop_at_the_deadline() {
        // What: 共通点の無い極端に長い行でも、期限で打ち切って全文を返す。
        let line = |c: char| -> String { (0..200_000).map(|i| format!("{c}{i} ")).collect() };
        let (left, right) = (line('a'), line('b'));
        let started = Instant::now();
        let deadline = started + Duration::from_millis(200);
        let (l, r) = compute_word_diff(&left, &right, &DiffOptions::default(), deadline);
        let length = |segs: &[WordDiffSegment]| segs.iter().map(|s| s.text.len()).sum::<usize>();
        assert_eq!((length(&l), length(&r)), (left.len(), right.len()));
        assert!(started.elapsed() < Duration::from_secs(10));
    }
}
