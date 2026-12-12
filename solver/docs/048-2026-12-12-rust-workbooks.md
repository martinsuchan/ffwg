# 048 — Rust writes the xlsx workbooks

## Why

The Rust port (docs/043) wrote `results.csv` and `window-results.csv` but not their
Excel views, `results.xlsx` and `window-results.xlsx`. After every Rust run the
workbooks were stale until someone ran C# `ffsolve results --rebuild`. Rust is the
primary solver now, so the views fell behind every time (the reruns of docs/047 had to
be refreshed by hand).

## What changed

`ffsolve-rs` now writes both workbooks whenever it saves a CSV, as C# does: `solve`
and `results --rebuild` write `results.xlsx`, and `improve` writes `window-results.xlsx`
(`--rebuild` writes both). The warning "results.xlsx not updated: run ffsolve results
--rebuild (C#)" is gone.

- `sheet_writer` ports `SheetWriter.cs`: typed cells, a frozen bold header, an
  AutoFilter, fitted column widths, green cells. Its zip writer is about 80 lines,
  with deflate from `miniz_oxide` (the one new dependency, pure Rust) and CRC-32 done
  by hand. Every entry carries the 2000-01-01 timestamp, as in C#, so the same table
  gives the same bytes.
- `results_workbook` ports `ResultsWorkbook.cs`: official levels only, `bound %`, and
  `time`/`memory` from the existing `results_estimate`.
- `window_results` gains the "levels" and "rounds" sheets. `record_in` and `save` now
  take the level facts (hall-of-fame and bundled lengths), as C#'s `Record` does.
- As in C#, a workbook that cannot be replaced (open in Excel) is a warning. The new
  copy is left as `.xlsx.tmp`, and the CSV, which is the record, is already written.

## Same as C#?

The XML parts are the same text, but the files are not byte-identical: .NET's deflate
and miniz produce different streams. Checked on the real record: C# `results --rebuild`,
then Rust `results --rebuild` on the same CSVs. Every part of both workbooks matched
byte for byte (6 parts of `results.xlsx`, including the 67 kB sheet; 7 of
`window-results.xlsx`, including the 350 kB rounds sheet). .NET's `ZipArchive` opens the
Rust files.

The C# workbook tests are ported, so they are no longer listed as dropped:
`TheWorkbookShowsOfficialLevelsFormatted`, `SavingAlsoWritesTheWorkbook`, the
levels-sheet assertions of `Rounds_RoundTrip_…` and those of
`WindowResults_DeepRow_IsNotCoverage`. A test helper reads a workbook back
(`sheet_writer::read_zip`, which inflates entries with miniz too).

## Open

- If C# and Rust write the same table, the xlsx files differ in their bytes but not
  in their content, so a workbook written by the other tool shows up as a binary
  change in git. Only the CSVs are diffed readably, as before.
