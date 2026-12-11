//! 登録の QR を、画面の SVG で描くための図形にする。

use qrcode::{Color, EcLevel, QrCode};
use serde::Serialize;
use std::fmt::Write;

/// 読み取りに必要な周りの余白（モジュール 4 つ分）
const QUIET_ZONE: usize = 4;

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Qr {
    /// 余白を含む一辺のモジュール数（SVG の viewBox の大きさ）
    pub size: usize,
    /// 黒いモジュールを並べた SVG の path（`d` 属性）
    pub path: String,
}

/// 文字列を QR にする。長すぎて入らない場合は None。
pub fn encode(text: &str) -> Option<Qr> {
    let code = QrCode::with_error_correction_level(text.as_bytes(), EcLevel::M).ok()?;
    let width = code.width();
    let colors = code.to_colors();
    let mut path = String::new();
    for y in 0..width {
        let row = &colors[y * width..(y + 1) * width];
        let mut x = 0;
        while x < width {
            if row[x] != Color::Dark {
                x += 1;
                continue;
            }
            // 横に続く黒を 1 つの長方形にまとめて、path を短くする
            let start = x;
            while x < width && row[x] == Color::Dark {
                x += 1;
            }
            let run = x - start;
            let _ = write!(
                path,
                "M{},{}h{run}v1h-{run}z",
                start + QUIET_ZONE,
                y + QUIET_ZONE
            );
        }
    }
    Some(Qr {
        size: width + 2 * QUIET_ZONE,
        path,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn draws_the_finder_pattern_inside_the_quiet_zone() {
        let qr =
            encode("vrcroommonitor://pair?u=https%3A%2F%2Fexample.ts.net&c=ABCD-EFGH-JKLM-NPQR")
                .unwrap();
        let width = qr.size - 2 * QUIET_ZONE;
        assert!(width >= 21 && (width - 21).is_multiple_of(4));
        // 左上の位置検出パターンの最上段は、黒が 7 つ続く
        assert!(qr.path.starts_with("M4,4h7v1h-7z"));
    }

    #[test]
    fn too_long_text_is_refused() {
        assert_eq!(encode(&"x".repeat(5000)), None);
    }
}
