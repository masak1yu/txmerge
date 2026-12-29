//! ファイルの文字コード。保存で中身を失わないように、元のバイト列へ正確に戻せるものだけを扱う。

use chardetng::EncodingDetector;
use encoding_rs::{Encoding, ISO_2022_JP, UTF_8, UTF_16BE, UTF_16LE};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FileEncoding {
    encoding: &'static Encoding,
    bom: bool,
}

pub const PLAIN_UTF_8: FileEncoding = FileEncoding {
    encoding: UTF_8,
    bom: false,
};

impl FileEncoding {
    /// 画面に出す名前。普通の UTF-8 なら None
    pub fn label(self) -> Option<String> {
        if self == PLAIN_UTF_8 {
            None
        } else if self.encoding == UTF_8 {
            Some("UTF-8 BOM".to_string())
        } else {
            Some(self.encoding.name().to_string())
        }
    }

    /// 表せない文字があれば、置き換えずにエラーにする
    pub fn encode(self, text: &str) -> Result<Vec<u8>, String> {
        let mut bytes = Vec::new();
        if self.bom {
            bytes.extend_from_slice(self.bom_bytes());
        }
        // encoding_rs は UTF-16 への変換に対応していない（UTF-8 になる）
        if self.encoding == UTF_16LE {
            bytes.extend(text.encode_utf16().flat_map(u16::to_le_bytes));
        } else if self.encoding == UTF_16BE {
            bytes.extend(text.encode_utf16().flat_map(u16::to_be_bytes));
        } else {
            let (encoded, _, unmappable) = self.encoding.encode(text);
            if unmappable {
                let c = text
                    .chars()
                    .find(|c| self.encoding.encode(c.encode_utf8(&mut [0; 4])).2)
                    .unwrap_or('\u{fffd}');
                return Err(format!(
                    "'{c}' (U+{:04X}) cannot be written in {}",
                    c as u32,
                    self.encoding.name()
                ));
            }
            bytes.extend_from_slice(&encoded);
        }
        Ok(bytes)
    }

    fn bom_bytes(self) -> &'static [u8] {
        if self.encoding == UTF_16LE {
            b"\xff\xfe"
        } else if self.encoding == UTF_16BE {
            b"\xfe\xff"
        } else {
            b"\xef\xbb\xbf"
        }
    }

    fn decode_exactly(self, bytes: &[u8]) -> Option<String> {
        let body = if self.bom {
            bytes.strip_prefix(self.bom_bytes())?
        } else {
            bytes
        };
        let text = self
            .encoding
            .decode_without_bom_handling_and_without_replacement(body)?;
        // 誤りなく読めても、同じ文字に複数の符号があると元に戻らないことがある
        (self.encode(&text).ok()? == bytes).then(|| text.into_owned())
    }
}

const UNKNOWN: &str = "unknown text encoding or binary file";

/// `region` は国の 2 文字（`jp` など）。短い文章の判定を助ける。
pub fn decode(bytes: &[u8], region: Option<&str>) -> Result<(String, FileEncoding), String> {
    for encoding in [UTF_8, UTF_16LE, UTF_16BE] {
        let candidate = FileEncoding {
            encoding,
            bom: true,
        };
        if bytes.starts_with(candidate.bom_bytes()) {
            let text = candidate
                .decode_exactly(bytes)
                .ok_or_else(|| format!("invalid {}", encoding.name()))?;
            return check_text(text, candidate);
        }
    }
    if bytes.contains(&0) {
        return Err("binary file".to_string());
    }
    let plain = |encoding| FileEncoding {
        encoding,
        bom: false,
    };
    // ISO-2022-JP は ASCII の範囲だけで書かれるので、UTF-8 としても正しい
    if bytes.windows(2).any(|w| w == b"\x1b$")
        && let Some(text) = plain(ISO_2022_JP).decode_exactly(bytes)
    {
        return Ok((text, plain(ISO_2022_JP)));
    }
    if let Ok(text) = std::str::from_utf8(bytes) {
        return Ok((text.to_string(), PLAIN_UTF_8));
    }
    let mut detector = EncodingDetector::new();
    detector.feed(bytes, true);
    let found = plain(detector.guess(region.map(str::as_bytes), false));
    let text = found.decode_exactly(bytes).ok_or(UNKNOWN)?;
    // 1 バイトの文字コードはどんなバイト列でも読めるので、制御文字でバイナリを見分ける
    if text.chars().any(|c| {
        c.is_control() && !matches!(c, '\t' | '\n' | '\r' | '\x0b' | '\x0c' | '\x1b' | '\x1a')
    }) {
        return Err(UNKNOWN.to_string());
    }
    Ok((text, found))
}

fn check_text(text: String, encoding: FileEncoding) -> Result<(String, FileEncoding), String> {
    if text.contains('\0') {
        return Err("binary file".to_string());
    }
    Ok((text, encoding))
}

/// 端末のロケール（`ja_JP.UTF-8` など）の国
pub fn locale_region() -> Option<String> {
    ["LC_ALL", "LC_CTYPE", "LANG"]
        .iter()
        .filter_map(|name| std::env::var(name).ok())
        .find(|value| !value.is_empty())
        .and_then(|value| region_of(&value))
}

fn region_of(locale: &str) -> Option<String> {
    let region = locale.split_once('_')?.1.get(..2)?;
    // chardetng は小文字の ASCII 以外を渡すと panic する
    region
        .bytes()
        .all(|b| b.is_ascii_alphabetic())
        .then(|| region.to_ascii_lowercase())
}

#[cfg(test)]
mod tests {
    use super::*;
    use encoding_rs::{EUC_JP, SHIFT_JIS, WINDOWS_1252};

    fn name(bytes: &[u8], region: Option<&str>) -> Result<String, String> {
        let (text, encoding) = decode(bytes, region)?;
        assert_eq!(encoding.encode(&text).unwrap(), bytes);
        Ok(encoding.label().unwrap_or("UTF-8".into()))
    }

    #[test]
    fn encodings_are_detected_and_restored() {
        // What: 日本語の主な文字コードを見分け、同じバイト列に戻せる。
        for (encoding, expected) in [
            (SHIFT_JIS, "Shift_JIS"),
            (EUC_JP, "EUC-JP"),
            (ISO_2022_JP, "ISO-2022-JP"),
            (UTF_8, "UTF-8"),
        ] {
            for text in [
                "日本\n",
                "// 初期化\r\nint a = 0;\r\n",
                "名前,住所\n山田,東京\n",
            ] {
                let bytes = encoding.encode(text).0;
                assert_eq!(name(&bytes, Some("jp")).as_deref(), Ok(expected), "{text}");
                assert_eq!(decode(&bytes, Some("jp")).unwrap().0, text);
            }
        }
        // 2 バイト目が ASCII の記号と重なる文字
        let bytes = SHIFT_JIS.encode("表示 ソ 能 ｱｲｳ\n").0;
        assert_eq!(name(&bytes, Some("jp")).as_deref(), Ok("Shift_JIS"));
        let bytes = WINDOWS_1252.encode("naïve résumé\n").0;
        assert_eq!(name(&bytes, None).as_deref(), Ok("windows-1252"));
        assert_eq!(name(b"", None).as_deref(), Ok("UTF-8"));
        assert_eq!(name(b"\x1b[1mbold\n", None).as_deref(), Ok("UTF-8"));
    }

    #[test]
    fn a_bom_is_not_part_of_the_text() {
        // What: BOM は本文に含めず、保存で戻す。UTF-16 はサロゲートペアも戻せる。
        for (bytes, label) in [
            (&b"\xef\xbb\xbfa\n"[..], "UTF-8 BOM"),
            (b"\xff\xfea\0\n\0", "UTF-16LE"),
            (b"\xfe\xff\0a\0\n", "UTF-16BE"),
        ] {
            assert_eq!(name(bytes, None).as_deref(), Ok(label));
            assert_eq!(decode(bytes, None).unwrap().0, "a\n");
        }
        assert_eq!(
            name(b"\xff\xfe\x3d\xd8\x00\xde", None).as_deref(),
            Ok("UTF-16LE")
        );
    }

    #[test]
    fn files_that_cannot_be_restored_are_refused() {
        // What: バイナリ、壊れた文字、元のバイト列に戻せないものは開かない。
        for bytes in [
            &b"\x00\x01\xff\xfe"[..],
            b"a\0b\n",
            b"\xff\xfea",
            b"\xff\xfe\x00\xd8",
            b"\xff\xfe\0\0",
            b"\xef\xbb\xbf\xff\n",
            b"\x01\x02\x03\xff\xfe\x04",
        ] {
            assert!(decode(bytes, Some("jp")).is_err(), "{bytes:?}");
        }
        // NEC 選定 IBM 拡張文字の「纊」。別の符号の同じ文字になってしまう
        let mut bytes = SHIFT_JIS.encode("日本語の文章です\n").0.into_owned();
        bytes.extend(b"\xed\x40\n");
        assert!(decode(&bytes, Some("jp")).is_err());
    }

    #[test]
    fn unmappable_characters_are_errors() {
        // What: 表せない文字は置き換えず、その文字を知らせる。
        let (_, sjis) = decode(&SHIFT_JIS.encode("日本\n").0, Some("jp")).unwrap();
        assert_eq!(
            sjis.encode("日本😀\n").unwrap_err(),
            "'😀' (U+1F600) cannot be written in Shift_JIS"
        );
    }

    #[test]
    fn the_region_is_taken_from_the_locale() {
        // What: 国の 2 文字だけを取り出し、無い・不正なら使わない。
        assert_eq!(region_of("ja_JP.UTF-8").as_deref(), Some("jp"));
        assert_eq!(region_of("de_DE@euro").as_deref(), Some("de"));
        for locale in ["C", "C.UTF-8", "ja", "x_", "x_1", "x_日本"] {
            assert_eq!(region_of(locale), None, "{locale}");
        }
    }
}
