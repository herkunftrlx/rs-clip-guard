pub const DEFAULT_EXPIRE_SECS: u64 = 30;
const MAX_EXPIRE_SECS: u64 = 3600;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Command {
    Run { expire_secs: u64 },
    Help,
}

pub fn usage_text() -> &'static str {
    "Usage: clip-guard [--expire-secs <1..=3600>]\n\
     Hotkeys:\n\
       Ctrl+Alt+V        Show history popup (last 10 items)\n\
       Ctrl+Alt+Shift+V  Paste normalized plain text (no trailing newline)"
}

pub fn parse_args<I: IntoIterator<Item = String>>(args: I) -> Result<Command, String> {
    let mut iter = args.into_iter();
    let _bin = iter.next();
    let mut expire_secs = DEFAULT_EXPIRE_SECS;

    while let Some(arg) = iter.next() {
        match arg.as_str() {
            "-h" | "--help" | "help" => return Ok(Command::Help),
            "--expire-secs" => {
                let raw = iter
                    .next()
                    .ok_or_else(|| String::from("missing value for --expire-secs"))?;
                let val = raw
                    .parse::<u64>()
                    .map_err(|_| format!("invalid --expire-secs '{raw}'"))?;
                if val == 0 || val > MAX_EXPIRE_SECS {
                    return Err(format!(
                        "--expire-secs must be between 1 and {MAX_EXPIRE_SECS} (got {val})"
                    ));
                }
                expire_secs = val;
            }
            other => return Err(format!("unknown argument '{other}'")),
        }
    }

    Ok(Command::Run { expire_secs })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn s(items: &[&str]) -> Vec<String> {
        items.iter().map(|i| i.to_string()).collect()
    }

    #[test]
    fn parses_default_and_custom_expire_secs() {
        assert_eq!(
            parse_args(s(&["clip-guard"])).unwrap(),
            Command::Run { expire_secs: 30 }
        );
        assert_eq!(
            parse_args(s(&["clip-guard", "--expire-secs", "5"])).unwrap(),
            Command::Run { expire_secs: 5 }
        );
        assert!(parse_args(s(&["clip-guard", "--expire-secs", "0"])).is_err());
        assert_eq!(
            parse_args(s(&["clip-guard", "--help"])).unwrap(),
            Command::Help
        );
    }
}
