//! `ffsolve-rs trace` against the C# `ffsolve trace` (Rust-only). Its JSON
//! lines are read by transformer/fft (verify.py, jobs.py) and
//! solver/report/render-levels.py, so they must be byte-identical.
//!
//! `FF_TRACE_CS` names a directory of C# dumps, one subdirectory per variant,
//! one `<level>.jsonl` per level, written with `ffsolve trace <level> ... --out`:
//!
//! ```text
//! default/     (no options)                                every level of index.json
//! distances/   --distances --walks 1 --length 0            every level (what transformer/fft runs)
//! walks/       --walks 3 --length 50 --seed 7              any levels (System.Random walks)
//! empty/       --moves ""                                  any levels (render-levels.py)
//! ```
//!
//! Each variant's trial runs the same command in process for every file
//! present and compares the bytes. Without `FF_TRACE_CS` the trials are
//! inconclusive (ignored).

use std::path::{Path, PathBuf};

use ff_testkit::{Completion, Trial, corpus, ignorable, inconclusive, run};

const VARIANTS: [(&str, &[&str]); 4] = [
    ("default", &[]),
    ("distances", &["--distances", "--walks", "1", "--length", "0"]),
    ("walks", &["--walks", "3", "--length", "50", "--seed", "7"]),
    ("empty", &["--moves", ""]),
];

fn main() {
    let mut trials: Vec<Trial> = Vec::new();
    for (variant, options) in VARIANTS {
        trials.push(ignorable(format!("TraceParity::matches_csharp::{variant}"), move || {
            let Ok(root) = std::env::var("FF_TRACE_CS") else {
                return inconclusive("set FF_TRACE_CS to a directory of C# trace dumps to compare");
            };

            let dir = Path::new(&root).join(variant);
            let mut files: Vec<PathBuf> = std::fs::read_dir(&dir)
                .unwrap_or_else(|e| panic!("{}: {e}", dir.display()))
                .map(|e| e.unwrap().path())
                .filter(|p| p.extension().is_some_and(|x| x == "jsonl"))
                .collect();
            files.sort();
            if matches!(variant, "default" | "distances") {
                let levels = corpus().level_names().unwrap();
                assert_eq!(files.len(), levels.len(), "{variant}: expected a dump of every level");
            }

            let scratch = std::env::temp_dir().join(format!("ffwg-trace-parity-{}-{variant}", std::process::id()));
            std::fs::create_dir_all(&scratch).unwrap();
            let mut differ: Vec<String> = Vec::new();
            for file in &files {
                let level = file.file_stem().unwrap().to_string_lossy().into_owned();
                let out = scratch.join(format!("{level}.jsonl"));
                let mut args: Vec<String> = vec!["trace".into(), level.clone()];
                args.extend(options.iter().map(|s| s.to_string()));
                args.extend(["--out".to_string(), out.to_string_lossy().into_owned()]);
                // The exit code may be 2 (ending has no solution): the header is still written, as in C#.
                ffsolve::run(&args);
                if std::fs::read(&out).ok() != std::fs::read(file).ok() {
                    differ.push(level);
                }
            }

            let _ = std::fs::remove_dir_all(&scratch);
            assert!(
                differ.is_empty(),
                "{variant}: {} of {} files differ: {}",
                differ.len(),
                files.len(),
                differ.join(", ")
            );
            Ok(Completion::Completed)
        }));
    }

    run(trials);
}
