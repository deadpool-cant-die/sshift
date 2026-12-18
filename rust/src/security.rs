use regex::Regex;
use serde_json::Value;
use std::path::{Path, PathBuf};
use std::sync::LazyLock;
use std::time::Duration;

pub(crate) fn permit_path(base: Option<&Path>, terminal: &Value) -> Option<PathBuf> {
    let address = terminal["address"].as_str()?.rsplit('/').next()?;
    let id = address.strip_prefix('t')?;
    let created = terminal["created_ms"].as_u64()?;
    if id.is_empty()
        || id.len() > 32
        || !id.bytes().all(|b| b.is_ascii_alphanumeric())
        || created == 0
    {
        return None;
    }
    Some(base?.join(format!("{address}-{created}.preview")))
}

pub(crate) fn permitted(path: Option<&Path>) -> bool {
    path.and_then(|p| p.symlink_metadata().ok())
        .filter(|m| m.is_file() && m.len() == 0)
        .and_then(|m| m.modified().ok()?.elapsed().ok())
        .is_some_and(|age| age < Duration::from_secs(900))
}

pub(crate) fn sensitive(line: &str) -> bool {
    static WORD: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(concat!(
        r"(?i)(?:^|[^a-z0-9])(?:pass\s*(?:word|phrase|code|key)|secret|pin|otp|totp|2fa|mfa|token|api[ _-]*key|",
        r"(?:access|secret|private)[ _-]*key|one[ -]*time(?:[ -]*code)?|",
        r"(?:verification|authentication|security|recovery|backup|login|device|confirmation)[ -]*code)|",
        r"비밀\s*번호|패스키|패스워드|암호|토큰|핀\s*번호|(?:인증|보안|일회용)\s*(?:번호|코드|문자)|",
        r"(?:API|비밀|개인)\s*키"
    )).unwrap()
    });
    static REQUEST: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"(?i)\b(?:enter|type|paste|provide|input|confirm|verify)\b").unwrap()
    });
    static PREFIX: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(
            r"(?i)^(?:(?:access|secret|personal access|auth|security|login|user|your)[ _-]*)?$",
        )
        .unwrap()
    });
    static SUFFIX: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"(?i)^([:：=]|(?:을|를)?\s*입력|for\b.*[:：])").unwrap());
    let line = line.trim();
    WORD.find_iter(line).any(|m| {
        let before = &line[..m.start()];
        let after = &line[m.end()..];
        !after.starts_with(|c: char| c.is_ascii_alphanumeric())
            && (SUFFIX.is_match(after.trim_start())
                || REQUEST.is_match(before)
                || (after.is_empty() && PREFIX.is_match(before.trim())))
    })
}
