//! Argument helpers and console output shared by every command, with the C#
//! Program.cs semantics.
//!
//! Console lines end in [`NEWLINE`] (C# `Console.WriteLine` writes
//! `Environment.NewLine`: CRLF on Windows), via [`outln!`](crate::outln) and
//! [`errln!`](crate::errln), so redirected output is byte-identical to the C#
//! tool's. A `\n` inside a message stays `\n`, as in the C# string literals.

/// C# `Environment.NewLine`.
#[cfg(windows)]
pub const NEWLINE: &str = "\r\n";
/// C# `Environment.NewLine`.
#[cfg(not(windows))]
pub const NEWLINE: &str = "\n";

/// C# `Console.WriteLine(...)`: `print!` plus [`cli::NEWLINE`](crate::cli::NEWLINE).
#[macro_export]
macro_rules! outln {
    () => {
        ::std::print!("{}", $crate::cli::NEWLINE)
    };
    ($($arg:tt)*) => {
        ::std::print!("{}{}", ::std::format_args!($($arg)*), $crate::cli::NEWLINE)
    };
}

/// C# `Console.Error.WriteLine(...)`: `eprint!` plus [`cli::NEWLINE`](crate::cli::NEWLINE).
#[macro_export]
macro_rules! errln {
    () => {
        ::std::eprint!("{}", $crate::cli::NEWLINE)
    };
    ($($arg:tt)*) => {
        ::std::eprint!("{}{}", ::std::format_args!($($arg)*), $crate::cli::NEWLINE)
    };
}

/// What a command returns: an exit code, or an error that [`crate::run`] turns
/// into `error: <message>` and exit code 3 (C#'s catch-all).
pub type CommandResult = Result<i32, Box<dyn std::error::Error>>;

/// C# `TakeOption`: the value after the first `name` in the argument list
/// (`None` if absent or last).
pub fn take_option<'a>(args: &'a [String], name: &str) -> Option<&'a str> {
    args.windows(2).find(|w| w[0] == name).map(|w| w[1].as_str())
}

/// C# `argv.Contains(flag)`.
pub fn has_flag(args: &[String], flag: &str) -> bool {
    args.iter().any(|a| a == flag)
}

/// C# `int.TryParse(TakeOption(args, name), out int v) ? v : default`.
pub fn int_option(args: &[String], name: &str, default: i32) -> i32 {
    take_option(args, name).and_then(parse_int).unwrap_or(default)
}

/// C# `int.TryParse` (NumberStyles.Integer, invariant): optional surrounding
/// whitespace and a leading sign.
pub fn parse_int(text: &str) -> Option<i32> {
    let t = text.trim();
    t.strip_prefix('+').unwrap_or(t).parse().ok()
}

/// C# `long.TryParse`, same rules.
pub fn parse_long(text: &str) -> Option<i64> {
    let t = text.trim();
    t.strip_prefix('+').unwrap_or(t).parse().ok()
}

/// C# `double.TryParse(text, NumberStyles.Float, InvariantCulture)` on an
/// option's value (`None` if absent or not a number).
pub fn parse_double(text: Option<&str>) -> Option<f64> {
    text.and_then(|t| t.trim().parse::<f64>().ok())
}

/// C# `int.Parse(text, InvariantCulture)`: as [`parse_int`], but a bad value
/// is an error with .NET's `FormatException` / `OverflowException` message.
pub fn parse_int_strict(text: &str) -> Result<i32, String> {
    if let Some(v) = parse_int(text) {
        return Ok(v);
    }

    let t = text.trim();
    let digits = t.strip_prefix(['+', '-']).unwrap_or(t);
    if !digits.is_empty() && digits.bytes().all(|b| b.is_ascii_digit()) {
        Err("Value was either too large or too small for an Int32.".to_string())
    } else {
        Err(format!("The input string '{text}' was not in a correct format."))
    }
}

/// C# `File.ReadAllText(path)`: the text without a UTF-8 BOM; a missing file
/// is an error with .NET's message (`Could not find file '<full path>'.`).
pub fn read_all_text(path: &str) -> Result<String, String> {
    match std::fs::read(path) {
        Ok(bytes) => {
            let bytes = bytes.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(&bytes);
            Ok(String::from_utf8_lossy(bytes).into_owned())
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            let full = std::path::absolute(path).map_or_else(|_| path.to_string(), |p| p.display().to_string());
            let parent_exists = std::path::Path::new(&full).parent().is_none_or(|p| p.is_dir());
            Err(if parent_exists {
                format!("Could not find file '{full}'.")
            } else {
                format!("Could not find a part of the path '{full}'.")
            })
        }
        Err(e) => Err(e.to_string()),
    }
}

/// C# `ReadSavedMoves`: the `saved_moves` string of a solution file's text, or `None`.
pub fn read_saved_moves(text: &str) -> Option<String> {
    let a = text.find("saved_moves")?;
    let open = a + text[a..].find('\'')?;
    let close = open + 1 + text[open + 1..].find('\'')?;
    Some(text[open + 1..close].to_string())
}

/// The solution file format every command writes (C# `File.WriteAllText`, UTF-8, no BOM).
pub fn solution_file_text(moves: &str) -> String {
    format!("\nsaved_moves = '{moves}'\n")
}

/// C# `$"{text,-width}"`: left-aligned, padded with spaces (never truncated).
/// Pads by UTF-16 length like .NET; equal to `format!("{:<w$}")` for ASCII.
pub fn pad_right(text: &str, width: usize) -> String {
    let len = text.encode_utf16().count();
    let mut out = String::from(text);
    out.extend(std::iter::repeat_n(' ', width.saturating_sub(len)));
    out
}

/// C# `$"{text,width}"`: right-aligned.
pub fn pad_left(text: &str, width: usize) -> String {
    let len = text.encode_utf16().count();
    let mut out: String = std::iter::repeat_n(' ', width.saturating_sub(len)).collect();
    out.push_str(text);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn options() {
        let args: Vec<String> = ["bench", "start", "--rounds", "50", "--x"].iter().map(|s| s.to_string()).collect();
        assert_eq!(take_option(&args, "--rounds"), Some("50"));
        assert_eq!(take_option(&args, "--x"), None);
        assert_eq!(int_option(&args, "--rounds", 200), 50);
        assert_eq!(int_option(&args, "--reps", 3), 3);
        assert!(has_flag(&args, "--x"));
        assert_eq!(parse_int(" +7 "), Some(7));
        assert_eq!(parse_int("7.5"), None);
        assert_eq!(pad_right("SOLVED", 7), "SOLVED ");
        assert_eq!(pad_left("54", 5), "   54");
    }
}
