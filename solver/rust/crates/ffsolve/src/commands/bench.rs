//! `ffsolve bench <level> [--rounds N]` (Program.cs `Bench`): single-level
//! physics throughput - replays the level's recorded solution N times through
//! SolutionValidator (after one warm-up replay) and reports moves per second.
//! `bench --suite` is in [`super::bench_suite`].
//!
//! "allocated" is the bytes the replays allocated on this thread, from the
//! binary's counting global allocator ([`crate::alloc`]) - C# reads
//! `GC.GetAllocatedBytesForCurrentThread()`. Expected to be 0: the engine does
//! not allocate in steady state.

use std::sync::Arc;
use std::time::Instant;

use ff_physics::{Corpus, Room, SolutionValidator};

use crate::alloc::allocated_bytes_for_current_thread;
use crate::cli::{CommandResult, has_flag, int_option};
use crate::format::fixed;
use crate::{errln, outln};

pub(crate) fn bench(corpus: &Corpus, args: &[String]) -> CommandResult {
    if has_flag(args, "--suite") {
        return super::bench_suite::bench_suite(corpus, args);
    }

    if args.len() < 2 {
        errln!("bench needs a level name, or --suite");
        return Ok(2);
    }

    let name = &args[1];
    let rounds = int_option(args, "--rounds", 200);

    let level = Arc::new(corpus.load_level(name)?);
    let Some(moves) = corpus.try_read_solution(name) else {
        errln!("no reference solution for {name} - bench replays it");
        return Ok(2);
    };

    let mut room = Room::new(Arc::clone(&level))?;

    // Warm-up replay (C# warms up the JIT; here it only touches the caches).
    SolutionValidator::validate(&mut room, &moves);

    let before = allocated_bytes_for_current_thread();
    let started = Instant::now();
    for _ in 0..rounds {
        SolutionValidator::validate(&mut room, &moves);
    }

    let elapsed = started.elapsed().as_secs_f64();
    let allocated = allocated_bytes_for_current_thread() - before;

    let length = moves.chars().count() as i64;
    let applied = rounds as i64 * length;
    outln!("level          {name} ({}x{}, {} models)", level.width, level.height, level.model_count());
    outln!("replays        {rounds} x {length} moves = {applied} moves");
    outln!("elapsed        {} ms", fixed(elapsed * 1000.0, 1));
    outln!("throughput     {} M moves/s", fixed(applied as f64 / elapsed / 1_000_000.0, 2));
    outln!("allocated      {allocated} bytes ({} per move)", fixed(allocated as f64 / applied as f64, 3));
    Ok(0)
}
