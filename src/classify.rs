use std::collections::HashMap;
use std::sync::OnceLock;

use regex::Regex;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SecretKind {
    GitHubToken,
    OpenAiKey,
    AnthropicKey,
    AwsKey,
    GoogleKey,
    SlackToken,
    Jwt,
    PrivateKey,
    HighEntropy,
    PasswordManager,
}

impl SecretKind {
    pub fn as_str(self) -> &'static str {
        match self {
            SecretKind::GitHubToken => "github_token",
            SecretKind::OpenAiKey => "openai_key",
            SecretKind::AnthropicKey => "anthropic_key",
            SecretKind::AwsKey => "aws_key",
            SecretKind::GoogleKey => "google_key",
            SecretKind::SlackToken => "slack_token",
            SecretKind::Jwt => "jwt",
            SecretKind::PrivateKey => "private_key",
            SecretKind::HighEntropy => "high_entropy",
            SecretKind::PasswordManager => "password_manager",
        }
    }
}

struct Patterns {
    private_key: Regex,
    anthropic: Regex,
    openai: Regex,
    github_classic: Regex,
    github_pat: Regex,
    aws: Regex,
    google: Regex,
    slack: Regex,
    jwt: Regex,
}

fn compile(pattern: &str) -> Regex {
    match Regex::new(pattern) {
        Ok(re) => re,
        Err(err) => panic!("invalid built-in regex `{pattern}`: {err}"),
    }
}

fn patterns() -> &'static Patterns {
    static PATTERNS: OnceLock<Patterns> = OnceLock::new();
    PATTERNS.get_or_init(|| Patterns {
        private_key: compile(r"-----BEGIN [A-Z ]*PRIVATE KEY-----"),
        anthropic: compile(r"sk-ant-[A-Za-z0-9_-]{20,}"),
        openai: compile(r"sk-(?:proj-)?[A-Za-z0-9_-]{20,}"),
        github_classic: compile(r"gh[pousr]_[A-Za-z0-9]{36,}"),
        github_pat: compile(r"github_pat_[A-Za-z0-9_]{22,}"),
        aws: compile(r"AKIA[0-9A-Z]{16}"),
        google: compile(r"AIza[0-9A-Za-z_-]{35}"),
        slack: compile(r"xox[baprs]-[A-Za-z0-9-]{10,}"),
        jwt: compile(r"eyJ[A-Za-z0-9_-]{10,}\.[A-Za-z0-9_-]{10,}\.[A-Za-z0-9_-]{10,}"),
    })
}

/// Computes Shannon entropy in bits per Unicode scalar value.
pub fn entropy(input: &str) -> f64 {
    let mut counts: HashMap<char, usize> = HashMap::new();
    let mut total = 0usize;
    for ch in input.chars() {
        *counts.entry(ch).or_insert(0) += 1;
        total += 1;
    }
    if total == 0 || counts.len() <= 1 {
        return 0.0;
    }
    let len = total as f64;
    let mut h = 0.0f64;
    for &count in counts.values() {
        let p = count as f64 / len;
        h -= p * p.log2();
    }
    h
}

fn starts_with_drive_letter(s: &str) -> bool {
    let b = s.as_bytes();
    b.len() >= 3 && b[0].is_ascii_alphabetic() && b[1] == b':' && (b[2] == b'\\' || b[2] == b'/')
}

fn is_high_entropy_secret(input: &str) -> bool {
    let char_count = input.chars().count();
    if !(20..=256).contains(&char_count) {
        return false;
    }
    if input.chars().any(char::is_whitespace) {
        return false;
    }
    if input.contains("://") || input.starts_with('/') || starts_with_drive_letter(input) {
        return false;
    }

    let mut has_lower = false;
    let mut has_upper = false;
    let mut has_digit = false;
    let mut has_symbol = false;
    for ch in input.chars() {
        if ch.is_ascii_lowercase() {
            has_lower = true;
        } else if ch.is_ascii_uppercase() {
            has_upper = true;
        } else if ch.is_ascii_digit() {
            has_digit = true;
        } else {
            has_symbol = true;
        }
    }
    let classes =
        u8::from(has_lower) + u8::from(has_upper) + u8::from(has_digit) + u8::from(has_symbol);
    if classes < 3 {
        return false;
    }

    entropy(input) >= 4.2
}

/// Classifies clipboard text as a known secret token or a high-entropy credential.
pub fn classify(input: &str) -> Option<SecretKind> {
    let p = patterns();
    if p.private_key.is_match(input) {
        return Some(SecretKind::PrivateKey);
    }
    // Check Anthropic before OpenAI so `sk-ant-...` keeps its specific kind.
    if p.anthropic.is_match(input) {
        return Some(SecretKind::AnthropicKey);
    }
    if p.openai.is_match(input) {
        return Some(SecretKind::OpenAiKey);
    }
    if p.github_classic.is_match(input) || p.github_pat.is_match(input) {
        return Some(SecretKind::GitHubToken);
    }
    if p.aws.is_match(input) {
        return Some(SecretKind::AwsKey);
    }
    if p.google.is_match(input) {
        return Some(SecretKind::GoogleKey);
    }
    if p.slack.is_match(input) {
        return Some(SecretKind::SlackToken);
    }
    if p.jwt.is_match(input) {
        return Some(SecretKind::Jwt);
    }
    if is_high_entropy_secret(input.trim()) {
        return Some(SecretKind::HighEntropy);
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn computes_shannon_entropy() {
        assert_eq!(entropy("aaaa"), 0.0);
        assert!((entropy("abcd") - 2.0).abs() < 1e-12);
        assert_eq!(entropy(""), 0.0);
    }

    #[test]
    fn classifies_known_token_patterns() {
        let gh = format!("ghp_{}", "aBcDeFgHiJkLmNoPqRsTuVwXyZ0123456789");
        assert_eq!(classify(&gh), Some(SecretKind::GitHubToken));

        let gh_pat = format!("github_pat_{}", "aB1_cD2_eF3_gH4_iJ5_kL");
        assert_eq!(classify(&gh_pat), Some(SecretKind::GitHubToken));

        assert_eq!(
            classify("sk-ant-api03-1234567890abcdefghij1234"),
            Some(SecretKind::AnthropicKey)
        );
        assert_eq!(
            classify("sk-proj-1234567890abcdefghij1234"),
            Some(SecretKind::OpenAiKey)
        );
        assert_eq!(classify("AKIAIOSFODNN7EXAMPLE"), Some(SecretKind::AwsKey));
        assert_eq!(
            classify(&format!("AIza{}", "0123456789abcdefghijklmnopqrstuvwxy")),
            Some(SecretKind::GoogleKey)
        );
        assert_eq!(
            classify("xoxb-1234567890-abcdef"),
            Some(SecretKind::SlackToken)
        );
        assert_eq!(
            classify("eyJhbGciOiJIUzI1NiJ9.eyJzdWIiOiIxMjM0NTY3ODkwIn0.dozjgNryP4J3jVmNHl0w5N_XgL0n3I9PlFUP0THsR8U"),
            Some(SecretKind::Jwt)
        );
        assert_eq!(
            classify("-----BEGIN OPENSSH PRIVATE KEY-----"),
            Some(SecretKind::PrivateKey)
        );
    }

    #[test]
    fn distinguishes_high_entropy_secrets_from_benign_text() {
        assert_eq!(classify("hello world"), None);
        assert_eq!(classify("correct horse battery staple"), None);
        assert_eq!(
            classify("Zx9#kQ2!vL7@pR4$wT8&yN3*bM6^cF1%"),
            Some(SecretKind::HighEntropy)
        );
        let sha256_hex = "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855";
        assert_eq!(classify(sha256_hex), None);
        assert_eq!(classify("https://example.com/aB3$xY9!qW2@"), None);
        assert_eq!(classify(r"C:\aB3$xY9!qW2@zT8&yN3*bM6"), None);
        assert_eq!(classify("/usr/local/aB3$xY9!qW2@zT8&yN3*"), None);
    }
}
