//! スマホの登録に使う一度きりの登録コード（PC の画面に QR で表示する）。
//!
//! 有効なのは [`TTL_MILLIS`] の間で、一度使うと無効になる。メモリにハッシュだけを持ち、アプリを再起動すると消える。
//! 32 種類の文字の 16 文字（80 ビット）なので、有効期限、一度きり、API の試行回数の制限と合わせて、推測はできない。

use crate::{random_bytes, sha256_hex};
use subtle::ConstantTimeEq;

/// 登録の QR に入れるリンクのスキーム（iPhone のアプリが登録する）
pub const LINK_SCHEME: &str = "vrcroommonitor";
/// 登録コードの有効期間（5 分）
pub const TTL_MILLIS: i64 = 5 * 60 * 1000;
/// 見間違えやすい I、O、0、1 を除いた 32 文字
const ALPHABET: &[u8; 32] = b"ABCDEFGHJKLMNPQRSTUVWXYZ23456789";
const LENGTH: usize = 16;
/// 同時に有効にしておく数（超えたら古いものから捨てる）
const MAX_ACTIVE: usize = 5;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewCode {
    /// 読みやすいよう 4 文字ごとに区切ったもの（例: ABCD-EFGH-JKLM-NPQR）
    pub code: String,
    pub expires_at: i64,
}

#[derive(Debug)]
struct Pending {
    hash: String,
    expires_at: i64,
}

#[derive(Debug, Default)]
pub struct PairingCodes {
    pending: Vec<Pending>,
}

impl PairingCodes {
    pub fn create(&mut self, now: i64) -> NewCode {
        self.prune(now);
        // 32 は 256 の約数なので、下位 5 ビットを使えば各文字が同じ確率で出る
        let code: String = random_bytes::<LENGTH>()
            .iter()
            .map(|byte| ALPHABET[usize::from(byte & 31)] as char)
            .collect();
        let expires_at = now + TTL_MILLIS;
        self.pending.push(Pending {
            hash: sha256_hex(&code),
            expires_at,
        });
        if self.pending.len() > MAX_ACTIVE {
            self.pending.remove(0);
        }
        NewCode {
            code: format_code(&code),
            expires_at,
        }
    }

    /// 使わなかったコードを取り下げる（設定画面で登録をやめたとき）。
    pub fn cancel(&mut self, code: &str) {
        let hash = sha256_hex(&normalize(code));
        self.pending.retain(|pending| pending.hash != hash);
    }

    /// コードを使う。有効だった場合は true を返し、以後は無効にする。
    pub fn consume(&mut self, code: &str, now: i64) -> bool {
        self.prune(now);
        let code = normalize(code);
        if code.len() != LENGTH {
            return false;
        }
        let hash = sha256_hex(&code);
        let found = self
            .pending
            .iter()
            .position(|pending| bool::from(pending.hash.as_bytes().ct_eq(hash.as_bytes())));
        match found {
            Some(index) => {
                self.pending.remove(index);
                true
            }
            None => false,
        }
    }

    fn prune(&mut self, now: i64) {
        self.pending.retain(|pending| pending.expires_at > now);
    }
}

/// 大文字にし、区切りや空白などコードに使わない文字を除く。
pub fn normalize(input: &str) -> String {
    input
        .chars()
        .map(|c| c.to_ascii_uppercase())
        .filter(|c| c.is_ascii() && ALPHABET.contains(&(*c as u8)))
        .collect()
}

/// 4 文字ごとに `-` で区切る。
pub fn format_code(code: &str) -> String {
    normalize(code)
        .as_bytes()
        .chunks(4)
        .map(|chunk| String::from_utf8_lossy(chunk).into_owned())
        .collect::<Vec<_>>()
        .join("-")
}

/// 登録の QR に入れるリンク: `vrcroommonitor://pair?u=<PC の URL>&c=<登録コード>`
pub fn link(url: &str, code: &str) -> String {
    format!(
        "{LINK_SCHEME}://pair?u={}&c={}",
        percent_encode(url),
        percent_encode(code)
    )
}

fn percent_encode(text: &str) -> String {
    text.bytes()
        .map(|byte| match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'.' | b'_' | b'~' => {
                (byte as char).to_string()
            }
            _ => format!("%{byte:02X}"),
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn code_is_formatted_and_uses_only_the_alphabet() {
        let code = PairingCodes::default().create(0).code;
        assert_eq!(code.len(), LENGTH + 3);
        assert_eq!(code.matches('-').count(), 3);
        assert_eq!(normalize(&code).len(), LENGTH);
    }

    #[test]
    fn code_works_once_and_ignores_case_and_separators() {
        let mut codes = PairingCodes::default();
        let code = codes.create(0).code;
        let typed = format!(" {} ", code.to_lowercase().replace('-', " "));
        assert!(codes.consume(&typed, 1_000));
        assert!(!codes.consume(&code, 1_000));
    }

    #[test]
    fn code_expires() {
        let mut codes = PairingCodes::default();
        let new = codes.create(0);
        assert_eq!(new.expires_at, TTL_MILLIS);
        assert!(!codes.consume(&new.code, TTL_MILLIS));
    }

    #[test]
    fn cancelled_code_is_refused() {
        let mut codes = PairingCodes::default();
        let code = codes.create(0).code;
        codes.cancel(&code);
        assert!(!codes.consume(&code, 1));
    }

    #[test]
    fn only_the_newest_codes_stay_valid() {
        let mut codes = PairingCodes::default();
        let first = codes.create(0).code;
        let rest: Vec<String> = (0..MAX_ACTIVE).map(|_| codes.create(0).code).collect();
        assert!(!codes.consume(&first, 1));
        assert!(rest.iter().all(|code| codes.consume(code, 1)));
    }

    #[test]
    fn wrong_length_is_refused_without_a_lookup() {
        let mut codes = PairingCodes::default();
        codes.create(0);
        assert!(!codes.consume("", 1));
        assert!(!codes.consume("ABCD", 1));
    }

    #[test]
    fn link_encodes_the_url_and_code() {
        assert_eq!(
            link(
                "https://vrchat-room-monitor.tail0000.ts.net",
                "ABCD-EFGH-JKLM-NPQR"
            ),
            "vrcroommonitor://pair?u=https%3A%2F%2Fvrchat-room-monitor.tail0000.ts.net&c=ABCD-EFGH-JKLM-NPQR"
        );
        assert_eq!(link("a b", "é"), "vrcroommonitor://pair?u=a%20b&c=%C3%A9");
    }
}
