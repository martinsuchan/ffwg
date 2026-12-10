//! Parity of the window optimiser with the C# solver (phase 3-i). Not a C# test
//! file: `data/window-csharp.txt` was written by a scratch C# console running the
//! same configurations (all serial) through `FishFillets.Search`, and each case
//! here reproduces its block line for line: every window's report (pass, start,
//! end, outcome, bound, nodes expanded, states stored, FNV-1a of the window id),
//! the result (length, nodes, passes, windows searched / improved, FNV of the
//! moves), the site climb's jobs and plan lines, and the ladder's rungs.
//!
//! Regenerate the C# file only when the C# optimiser changes on purpose.
//! `FF_WINDOW_RS=<path>` writes the Rust dump there, for diffing.

use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::sync::{Arc, Mutex, OnceLock};

use ff_physics::Level;
use ff_search::site_scheduler::SiteJob;
use ff_search::solution_diff::SolutionDiff;
use ff_search::window_optimizer::{
    AtomicBlock, LadderRung, OptimizeResult, SiteClimbOptions, WindowHeuristic, WindowOptimizer, WindowOptions,
    WindowOrder, WindowReport,
};
use ff_testkit::{Trial, case, run};

fn load(name: &str) -> Arc<Level> {
    Arc::new(ff_testkit::corpus().load_level(name).unwrap_or_else(|e| panic!("{name}: {e}")))
}

fn orig(name: &str) -> String {
    ff_testkit::corpus().try_read_original_solution(name).unwrap()
}

fn best(name: &str) -> String {
    ff_testkit::corpus().try_read_solution(name).unwrap()
}

fn fnv(s: &str) -> u64 {
    let mut h: u64 = 14695981039346656037;
    for b in s.bytes() {
        h ^= b as u64;
        h = h.wrapping_mul(1099511628211);
    }

    h
}

type Out = Arc<Mutex<String>>;

fn report(out: &Out, r: &WindowReport) {
    let _ = writeln!(
        out.lock().unwrap(),
        "w;{};{};{};{};{};{};{};{:016X}",
        r.pass,
        r.start,
        r.end,
        r.outcome,
        r.bound,
        r.nodes,
        r.stored,
        fnv(&r.id)
    );
}

fn result(out: &Out, r: &OptimizeResult) {
    let _ = writeln!(
        out.lock().unwrap(),
        "result;{};{};{};{};{};{};{:016X}",
        r.moves.len(),
        r.nodes_explored,
        r.passes,
        r.windows_searched,
        r.windows_improved,
        if r.timed_out { "True" } else { "False" },
        fnv(&r.moves)
    );
}

fn reporter(out: &Out) -> ff_search::window_optimizer::WindowDoneFn {
    let out = out.clone();
    Arc::new(move |r: &WindowReport| report(&out, r))
}

fn optimize_case(label: &str, level: &str, moves: &str, options: WindowOptions) -> String {
    let out: Out = Arc::new(Mutex::new(format!("case;{label}\n")));
    let r = WindowOptimizer::new(load(level), None)
        .optimize(moves, &WindowOptions { threads: 1, window_done: Some(reporter(&out)), ..options })
        .unwrap();
    result(&out, &r);
    out.lock().unwrap().clone()
}

fn sites_case() -> String {
    let out: Out = Arc::new(Mutex::new("case;redhat-sites\n".to_string()));
    let level = load("redhat");
    let reference = best("redhat");
    let diff_level = level.clone();
    let (jobs, logs) = (out.clone(), out.clone());
    let climb = SiteClimbOptions {
        pad_step: 2,
        max_window: 30,
        started: Some(Arc::new(move |j: &SiteJob| {
            let _ = writeln!(
                jobs.lock().unwrap(),
                "job;{};{};{};{};{};{};{};{};{}",
                j.id,
                j.start,
                j.end,
                j.span_start,
                j.span_end,
                j.pad,
                j.sites,
                j.first_site,
                j.last_site
            );
        })),
        log: Some(Arc::new(move |s: &str| {
            // Without the timing in the first parentheses, as the C# dump.
            let (open, close) = (s.find('(').unwrap(), s.find(')').unwrap());
            let _ = writeln!(logs.lock().unwrap(), "log;{}{}", &s[..open], &s[close..]);
        })),
        ..SiteClimbOptions::new(Arc::new(move |m: &str| {
            SolutionDiff::sites(&diff_level, m, &reference)
                .unwrap()
                .into_iter()
                .map(|(s, e)| (s as i32, e as i32))
                .collect()
        }))
    };
    let r = WindowOptimizer::new(level, None)
        .optimize_sites(
            &orig("redhat"),
            &WindowOptions { threads: 1, window_done: Some(reporter(&out)), ..WindowOptions::default() },
            &climb,
        )
        .unwrap();
    result(&out, &r);
    out.lock().unwrap().clone()
}

fn ladder_case(pruned: bool) -> String {
    let mut out = format!("case;linux-ladder-{}\n", if pruned { "True" } else { "False" });
    let starts: Vec<i32> = (0..13).map(|k| k * 50).collect();
    let results = WindowOptimizer::new(load("linux"), None)
        .ladder(
            &orig("linux"),
            &starts,
            10,
            4,
            22,
            &WindowOptions { threads: 1, ..WindowOptions::default() },
            None,
            pruned,
        )
        .unwrap();
    for s in &results {
        for (kind, rungs) in [("f", &s.fresh), ("i", &s.incremental)] {
            for g in rungs.iter() {
                let g: &LadderRung = g;
                let _ = writeln!(
                    out,
                    "rung;{};{kind};{};{};{};{};{};{};{};{}",
                    s.start,
                    g.window,
                    g.outcome,
                    g.bound,
                    g.shortcut.as_deref().unwrap_or("-"),
                    g.expanded,
                    g.skipped,
                    g.rescored,
                    g.stored
                );
            }
        }
    }

    out
}

fn heuristic_name(h: WindowHeuristic) -> &'static str {
    match h {
        WindowHeuristic::None => "None",
        WindowHeuristic::Manhattan => "Manhattan",
        WindowHeuristic::Walls => "Walls",
        WindowHeuristic::WallsAndItems => "WallsAndItems",
    }
}

/// The cases, in the C# dump's order: label and how to produce the block.
fn cases() -> Vec<(String, Box<dyn Fn() -> String + Send + Sync>)> {
    let d = WindowOptions::default;
    let mut cases: Vec<(String, Box<dyn Fn() -> String + Send + Sync>)> = Vec::new();
    let mut add = |label: &str, f: Box<dyn Fn() -> String + Send + Sync>| cases.push((label.to_string(), f));
    add(
        "linux-w18",
        Box::new(move || optimize_case("linux-w18", "linux", &orig("linux"), WindowOptions { window: 18, ..d() })),
    );
    add(
        "hole-w18",
        Box::new(move || optimize_case("hole-w18", "hole", &orig("hole"), WindowOptions { window: 18, ..d() })),
    );
    for h in [WindowHeuristic::None, WindowHeuristic::Manhattan, WindowHeuristic::Walls, WindowHeuristic::WallsAndItems]
    {
        let label = format!("cannons-w10-{}", heuristic_name(h));
        let l = label.clone();
        add(
            &label,
            Box::new(move || {
                optimize_case(
                    &l,
                    "cannons",
                    &orig("cannons"),
                    WindowOptions { window: 10, node_limit: i64::MAX, heuristic: h, ..d() },
                )
            }),
        );
    }

    add(
        "hole-w12-noskip",
        Box::new(move || {
            optimize_case(
                "hole-w12-noskip",
                "hole",
                &orig("hole"),
                WindowOptions { window: 12, skip_reversals: false, ..d() },
            )
        }),
    );
    add(
        "barrel-w12-nomerge",
        Box::new(move || {
            optimize_case(
                "barrel-w12-nomerge",
                "barrel",
                &orig("barrel"),
                WindowOptions { window: 12, merge_identical_items: false, ..d() },
            )
        }),
    );
    add(
        "barrel-w12-merge",
        Box::new(move || {
            optimize_case("barrel-w12-merge", "barrel", &orig("barrel"), WindowOptions { window: 12, ..d() })
        }),
    );
    add(
        "hole-w18-nodes5000",
        Box::new(move || {
            optimize_case(
                "hole-w18-nodes5000",
                "hole",
                &orig("hole"),
                WindowOptions { window: 18, node_limit: 5000, ..d() },
            )
        }),
    );
    add(
        "hole-w20-mem512k",
        Box::new(move || {
            optimize_case(
                "hole-w20-mem512k",
                "hole",
                &orig("hole"),
                WindowOptions { window: 20, node_limit: i64::MAX, window_memory_limit: Some(512 * 1024), ..d() },
            )
        }),
    );
    add(
        "cannons-w10-spread",
        Box::new(move || {
            optimize_case(
                "cannons-w10-spread",
                "cannons",
                &orig("cannons"),
                WindowOptions { window: 10, order: WindowOrder::Spread, ..d() },
            )
        }),
    );
    add(
        "cannons-w10-stride7",
        Box::new(move || {
            optimize_case(
                "cannons-w10-stride7",
                "cannons",
                &orig("cannons"),
                WindowOptions { window: 10, stride: 7, ..d() },
            )
        }),
    );
    add(
        "windoze-symbols",
        Box::new(move || {
            optimize_case(
                "windoze-symbols",
                "windoze",
                &best("windoze"),
                WindowOptions { window: 12, stride: 12, node_limit: 100_000, symbols: Some("udlrUDLR".into()), ..d() },
            )
        }),
    );
    add(
        "windoze-block",
        Box::new(move || {
            let w = best("windoze");
            let block = AtomicBlock::new(&w[163..163 + 164], '#', 11, 4);
            optimize_case(
                "windoze-block",
                "windoze",
                &w,
                WindowOptions {
                    window: 6,
                    node_limit: 200_000,
                    symbols: Some("udlrUDLR".into()),
                    block: Some(block),
                    ..d()
                },
            )
        }),
    );
    add(
        "redhat-provider",
        Box::new(move || {
            let original = orig("redhat");
            let length = original.len();
            optimize_case(
                "redhat-provider",
                "redhat",
                &original,
                WindowOptions {
                    windows: Some(Arc::new(
                        move |m: &str, _: &[String]| if m.len() == length { vec![(218, 249)] } else { vec![] },
                    )),
                    ..d()
                },
            )
        }),
    );
    add("redhat-sites", Box::new(sites_case));
    add("linux-ladder-False", Box::new(|| ladder_case(false)));
    add("linux-ladder-True", Box::new(|| ladder_case(true)));
    cases
}

fn csharp_blocks() -> &'static BTreeMap<String, String> {
    static BLOCKS: OnceLock<BTreeMap<String, String>> = OnceLock::new();
    BLOCKS.get_or_init(|| {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/data/window-csharp.txt");
        let text =
            std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display())).replace("\r\n", "\n");
        let mut blocks = BTreeMap::new();
        let mut label = String::new();
        let mut block = String::new();
        for line in text.lines() {
            if let Some(next) = line.strip_prefix("case;") {
                if !label.is_empty() {
                    blocks.insert(std::mem::take(&mut label), std::mem::take(&mut block));
                }

                label = next.to_string();
            }

            block.push_str(line);
            block.push('\n');
        }

        if !label.is_empty() {
            blocks.insert(label, block);
        }

        blocks
    })
}

fn main() {
    let mut trials: Vec<Trial> = Vec::new();
    for (label, produce) in cases() {
        trials.push(case(format!("WindowParity::matches_csharp::{label}"), move || {
            let actual = produce();
            if let Ok(dir) = std::env::var("FF_WINDOW_RS") {
                std::fs::create_dir_all(&dir).unwrap();
                std::fs::write(std::path::Path::new(&dir).join(format!("{label}.txt")), &actual).unwrap();
            }

            let expected = csharp_blocks().get(&label).unwrap_or_else(|| panic!("{label}: not in the C# dump"));
            if &actual != expected {
                let (a, e): (Vec<&str>, Vec<&str>) = (actual.lines().collect(), expected.lines().collect());
                let at = (0..a.len().max(e.len())).find(|&i| a.get(i) != e.get(i)).unwrap();
                panic!(
                    "{label}: first divergence at line {} of {} (C#) / {} (Rust)\n  C#:   {}\n  Rust: {}",
                    at + 1,
                    e.len(),
                    a.len(),
                    e.get(at).unwrap_or(&"<end>"),
                    a.get(at).unwrap_or(&"<end>")
                );
            }
        }));
    }

    run(trials);
}
