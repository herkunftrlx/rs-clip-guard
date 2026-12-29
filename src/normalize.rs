/// Normalizes line endings consistently (`CRLF -> LF -> CRLF`) and trims trailing whitespace/newlines
/// so pasted shell commands do not execute automatically.
pub fn normalize_plain(input: &str) -> String {
    let lf = input.replace("\r\n", "\n").replace('\r', "\n");
    let trimmed = lf.trim_end_matches(char::is_whitespace);
    trimmed.replace('\n', "\r\n")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normalizes_line_endings_and_trims_trailing_whitespace() {
        assert_eq!(normalize_plain("echo hi\n"), "echo hi");
        assert_eq!(normalize_plain("line1\nline2\r\n  \n"), "line1\r\nline2");
        assert_eq!(normalize_plain("line1\rline2\r\n\t "), "line1\r\nline2");
        assert_eq!(normalize_plain("   \r\n\t"), "");
    }
}
