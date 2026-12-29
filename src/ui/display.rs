//! 端末に出す文字列。バッファと保存内容は変えない。

use ratatui::text::{Line, Span};
use unicode_width::{UnicodeWidthChar, UnicodeWidthStr};

const TAB_WIDTH: usize = 4;

/// タブを空白に広げ、制御文字を見える記号に置き換える。`column` は書き始めの桁で、書き終わりの桁に進む。
fn expand(text: &str, column: &mut usize) -> String {
    let mut out = String::with_capacity(text.len());
    // 直前のタブの後ろからの部分。幅は文字ごとに足さない: 結合した絵文字などは合計と違う
    let mut run = 0;
    for c in text.chars() {
        match c {
            '\t' => {
                *column += out[run..].width();
                let spaces = TAB_WIDTH - *column % TAB_WIDTH;
                out.extend(std::iter::repeat_n(' ', spaces));
                *column += spaces;
                run = out.len();
            }
            // そのまま出すと、ファイルの中のエスケープシーケンスを端末が実行してしまう
            '\0'..='\x1f' => out.push(char::from_u32(0x2400 + c as u32).unwrap_or('\u{fffd}')),
            '\x7f' => out.push('\u{2421}'),
            '\u{80}'..='\u{9f}' => out.push('\u{fffd}'),
            _ => out.push(c),
        }
    }
    *column += out[run..].width();
    out
}

pub fn expand_text(text: &str) -> String {
    expand(text, &mut 0)
}

/// 先頭の行番号を除いて広げる。タブの位置は span をまたいで数える。
pub fn expand_line(line: Line<'static>) -> Line<'static> {
    let mut column = 0;
    let spans = line.spans.into_iter().enumerate().map(|(i, span)| {
        if i == 0 {
            span
        } else {
            Span::styled(expand(&span.content, &mut column), span.style)
        }
    });
    Line::from(spans.collect::<Vec<_>>())
}

/// `index` 文字目の桁
pub fn column_of(text: &str, index: usize) -> usize {
    let prefix: String = text.chars().take(index).collect();
    let mut column = 0;
    expand(&prefix, &mut column);
    column
}

/// `column` 桁にある文字の番号。行末より右なら文字数
pub fn index_at(text: &str, column: usize) -> usize {
    let mut end = 0;
    for (i, c) in text.chars().enumerate() {
        end += match c {
            '\t' => TAB_WIDTH - end % TAB_WIDTH,
            _ if c.is_control() => 1,
            _ => c.width().unwrap_or(0),
        };
        if column < end {
            return i;
        }
    }
    text.chars().count()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tabs_reach_the_next_stop() {
        // What: タブは次の 4 桁の区切りまで広がる。全角は 2 桁と数える。
        assert_eq!(expand_text("\ta"), "    a");
        assert_eq!(expand_text("ab\tc\td"), "ab  c   d");
        assert_eq!(expand_text("abcd\te"), "abcd    e");
        assert_eq!(expand_text("あ\tb"), "あ  b");
    }

    #[test]
    fn control_characters_become_visible() {
        // What: ESC などは端末に渡らず、1 桁の記号になる。
        let shown = expand_text("a\x1b[31m\x07\x7f\u{9b}\r");
        assert_eq!(shown, "a␛[31m␇␡\u{fffd}␍");
        assert!(!shown.chars().any(char::is_control));
        assert_eq!(shown.width(), 10);
    }

    #[test]
    fn tabs_continue_across_spans() {
        // What: 色の違う部分に分かれていても、行の先頭からの桁で広がる。行番号は数えない。
        let line = Line::from(vec![
            "   1 ".into(),
            "ab".into(),
            "\tc".into(),
            "\td".into(),
        ]);
        let text: Vec<_> = expand_line(line)
            .spans
            .iter()
            .map(|s| s.content.to_string())
            .collect();
        assert_eq!(text, ["   1 ", "ab", "  c", "   d"]);
    }

    #[test]
    fn columns_and_indexes_match() {
        // What: 文字の桁と、桁から求めた文字が対応する。
        let text = "a\tあ\x1bb";
        let columns: Vec<_> = (0..=5).map(|i| column_of(text, i)).collect();
        assert_eq!(columns, [0, 1, 4, 6, 7, 8]);
        for (i, column) in columns.into_iter().enumerate() {
            assert_eq!(index_at(text, column), i);
        }
        // タブの途中と全角の右半分は、その文字
        assert_eq!((index_at(text, 3), index_at(text, 5)), (1, 2));
        assert_eq!(index_at(text, 100), 5);
        assert_eq!(index_at("", 3), 0);
    }
}
