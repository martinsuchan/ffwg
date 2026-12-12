//! Golden test of `ffsolve-rs trace` (Rust-only). Its JSON lines are read by
//! transformer/fft (verify.py, jobs.py) and solver/report/render-levels.py, so
//! they must not change by accident. The outputs (16 MB) are not checked in:
//! `tests-data/golden/trace.sha256` pins the SHA-256 of each, `<hash>  <file>`
//! per line (line ends folded to LF before hashing, so the hashes do not
//! depend on the platform's newline). The initial hashes are those of the C#
//! `ffsolve trace` at the `rust-parity` tag (byte-identical then).
//!
//! One trial per variant and level runs the command in process with `--out`:
//!
//! ```text
//! default/     (no options)                         every level of index.json
//! distances/   --distances --walks 1 --length 0     every level (what transformer/fft runs)
//! walks/       --walks 3 --length 50 --seed 7       TEN (System.Random walks)
//! empty/       --moves ""                           TEN (render-levels.py)
//! ```
//!
//! `UPDATE_BASELINE=1` rewrites the hashes from Rust's output:
//! `cargo test --release -p ffsolve --test trace_golden`.

use std::fmt::Write as _;
use std::sync::Arc;

use ff_testkit::golden::BlockFile;
use ff_testkit::{Trial, case, corpus, run};
use sha2::{Digest, Sha256};

const VARIANTS: [(&str, &[&str]); 4] = [
    ("default", &[]),
    ("distances", &["--distances", "--walks", "1", "--length", "0"]),
    ("walks", &["--walks", "3", "--length", "50", "--seed", "7"]),
    ("empty", &["--moves", ""]),
];

/// The levels of the walks/ and empty/ variants.
const TEN: [&str; 10] =
    ["start", "briefcase", "hole", "linux", "windoze", "cannons", "society", "library", "wreck", "atlantis"];

const PREAMBLE: &str = "\
# SHA-256 of `ffsolve-rs trace <level> <options> --out <file>`, line ends folded to LF.
# Checked by crates/ffsolve/tests/trace_golden.rs; regenerate with UPDATE_BASELINE=1.
# default/    (no options)                         every level of index.json
# distances/  --distances --walks 1 --length 0     every level of index.json
# walks/      --walks 3 --length 50 --seed 7       start briefcase hole linux windoze cannons society library wreck atlantis
# empty/      --moves \"\"                           start briefcase hole linux windoze cannons society library wreck atlantis
";

fn levels(variant: &str) -> Vec<String> {
    let mut levels: Vec<String> = if matches!(variant, "default" | "distances") {
        corpus().level_names().unwrap().to_vec()
    } else {
        TEN.iter().map(|s| s.to_string()).collect()
    };
    levels.sort();
    levels
}

fn main() {
    let cases: Vec<(&'static str, &'static [&'static str], String)> = VARIANTS
        .iter()
        .flat_map(|&(variant, options)| levels(variant).into_iter().map(move |level| (variant, options, level)))
        .collect();
    let order: Vec<String> = cases.iter().map(|(v, _, l)| format!("{v}/{l}.jsonl")).collect();
    let golden = Arc::new(
        BlockFile::load("trace.sha256", order, |line| {
            if line.starts_with('#') { None } else { line.split_once("  ").map(|(_, file)| file.to_string()) }
        })
        .with_preamble(PREAMBLE),
    );

    let mut trials: Vec<Trial> = Vec::new();
    let g = Arc::clone(&golden);
    trials.push(case("TraceGolden::covers_every_case", move || g.check_keys()));
    for (variant, options, level) in cases {
        let golden = Arc::clone(&golden);
        trials.push(case(format!("TraceGolden::{variant}::{level}"), move || {
            let file = format!("{variant}/{level}.jsonl");
            let out =
                std::env::temp_dir().join(format!("ffwg-trace-golden-{}-{variant}-{level}.jsonl", std::process::id()));
            let mut args: Vec<String> = vec!["trace".into(), level.clone()];
            args.extend(options.iter().map(|s| s.to_string()));
            args.extend(["--out".to_string(), out.to_string_lossy().into_owned()]);
            // The exit code may be 2 (ending has no solution): the header is still written, as in C#.
            ffsolve::run(&args);
            let bytes = std::fs::read(&out).unwrap_or_else(|e| panic!("{}: {e}", out.display()));
            let _ = std::fs::remove_file(&out);
            golden.check(&file, &format!("{}  {file}\n", sha256_lf(&bytes)));
        }));
    }

    run(trials);
}

/// SHA-256 (lowercase hex) of `bytes` with every CRLF folded to LF.
fn sha256_lf(bytes: &[u8]) -> String {
    let mut hasher = Sha256::new();
    let mut start = 0;
    for i in 0..bytes.len() {
        if bytes[i] == b'\r' && bytes.get(i + 1) == Some(&b'\n') {
            hasher.update(&bytes[start..i]);
            start = i + 1;
        }
    }
    hasher.update(&bytes[start..]);
    let mut hex = String::with_capacity(64);
    for b in hasher.finalize() {
        write!(hex, "{b:02x}").unwrap();
    }
    hex
}
