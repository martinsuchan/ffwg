//! `ffsolve results [--unsolved]` and `results --rebuild [--separator ...]`
//! (Program.cs `Results`, `ParseSeparator`): the record in solver/docs, same
//! text as C#. `--rebuild` rewrites results.csv and window-results.csv; the
//! workbooks (xlsx) stay C#'s job, which a warning line says.

use ff_physics::Corpus;

use crate::cli::{CommandResult, has_flag, pad_left, pad_right, take_option};
use crate::format::{fixed, n0};
use crate::results_file::{LevelResult, ResultsFile};
use crate::window_results::WindowResults;
use crate::{errln, outln};

/// C# `ParseSeparator`: a literal character, a name, or "culture" for the
/// local Windows list separator. `None` means "leave it alone".
pub(crate) fn parse_separator(text: Option<&str>) -> Option<char> {
    match text?.to_lowercase().as_str() {
        "culture" | "windows" | "local" => Some(ResultsFile::culture_separator()),
        "comma" | "," => Some(','),
        "semicolon" | ";" => Some(';'),
        "tab" | "\t" => Some('\t'),
        _ => None,
    }
}

pub(crate) fn results(corpus: &Corpus, args: &[String]) -> CommandResult {
    let runs = ResultsFile::load(corpus.docs_dir())?;
    let path = ResultsFile::path_for(corpus.docs_dir());

    if has_flag(args, "--rebuild") {
        // The derived columns are recomputed on every write anyway; this just
        // forces one without a search.
        let text = take_option(args, "--separator");
        let separator = parse_separator(text);
        if separator.is_none()
            && let Some(bad) = text
        {
            errln!("--separator must be one of: comma , semicolon ; tab, or culture (got '{bad}')");
            return Ok(2);
        }

        ResultsFile::update(corpus, |_| {}, separator)?;
        if let Some(warning) = WindowResults::rebuild(corpus)? {
            errln!("warning: {warning}");
        }

        let used = ResultsFile::detect_separator(&path)?.unwrap_or(',');
        outln!(
            "rebuilt {} ({} recorded runs, {}-separated)",
            path.display(),
            runs.len(),
            match used {
                '\t' => "tab",
                ';' => "semicolon",
                _ => "comma",
            }
        );
        return Ok(0);
    }

    let rows = ResultsFile::rows(corpus, &runs)?;
    let unsolved_only = has_flag(args, "--unsolved");

    outln!("{}", path.display());
    outln!();
    outln!(
        "{} {}   {} {} {} {} {} {} {}  status",
        pad_right("level", 14),
        pad_left("our", 5),
        pad_left("best", 5),
        pad_left("bundled", 7),
        pad_left("bound", 5),
        pad_left("method", 6),
        pad_left("expanded", 10),
        pad_left("stored", 10),
        pad_left("sec", 8)
    );

    let (mut solved, mut proven, mut matches_record, mut beats_bundled, mut proves_record) = (0, 0, 0, 0, 0);
    let mut branch = String::new();
    let none = LevelResult::default();

    for row in &rows {
        let r = row.run.as_ref().unwrap_or(&none);

        // A simplified room is shown, but does not count towards what the
        // solver has achieved on the game.
        if !row.is_derived && r.moves > 0 {
            solved += 1;
            if r.proven {
                proven += 1;
            }
            if row.best > 0 && r.moves <= row.best {
                matches_record += 1;
            }
            if row.bundled > 0 && r.moves < row.bundled {
                beats_bundled += 1;
            }
        }

        // A bound that reaches the record proves the record optimal - only on
        // the real level.
        let bound_proves_record = !row.is_derived && row.best > 0 && r.bound >= row.best;
        if bound_proves_record && r.moves == 0 {
            proves_record += 1;
        }

        if unsolved_only && r.moves > 0 {
            continue;
        }

        if row.branch != branch {
            branch = row.branch.clone();
            outln!();
            let shown = if branch.is_empty() { "not on the map" } else { branch.as_str() };
            outln!("-- {shown} {}", "-".repeat(100usize.saturating_sub(branch.encode_utf16().count())));
        }

        let mark = if r.moves > 0 && r.proven {
            " *"
        } else if bound_proves_record {
            " ~"
        } else {
            ""
        };
        let our = if r.moves > 0 { r.moves.to_string() } else { "-".to_string() };
        let source = if r.source.is_empty() { String::new() } else { format!(" (on {})", r.source) };
        outln!(
            "{} {}{} {} {} {} {} {} {} {}  {}{source}",
            pad_right(&row.name, 14),
            pad_left(&our, 5),
            pad_right(mark, 2),
            pad_left(&row.best.to_string(), 5),
            pad_left(&row.bundled.to_string(), 7),
            pad_left(&r.bound.to_string(), 5),
            pad_left(&r.method, 6),
            pad_left(&n0(r.expanded), 10),
            pad_left(&n0(r.stored), 10),
            pad_left(&fixed(r.seconds, 1), 8),
            r.status
        );
    }

    outln!();
    outln!(
        "{solved} solved, {proven} proven shortest (*), {matches_record} match or beat the hall of fame, {beats_bundled} shorter than the bundled solution"
    );
    if proves_record > 0 {
        outln!(
            "{proves_record} more (~) have a bound that reaches the hall-of-fame number, which proves that number optimal even though we did not find the moves"
        );
    }

    Ok(0)
}
