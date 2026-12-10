//! `ffsolve-rs` - see the `ffsolve` library crate.

/// Counts allocated bytes per thread for `bench` (see `ffsolve::alloc`).
#[global_allocator]
static ALLOCATOR: ffsolve::alloc::CountingAlloc = ffsolve::alloc::CountingAlloc;

fn main() {
    // run() reports a panic as "error: <message>" (C#'s catch-all); the default
    // report with its location is printed only with FFSOLVE_TRACE set, as C#
    // prints the stack trace only then.
    if std::env::var_os("FFSOLVE_TRACE").is_none() {
        std::panic::set_hook(Box::new(|_| {}));
    }

    let args: Vec<String> = std::env::args().skip(1).collect();
    std::process::exit(ffsolve::run(&args));
}
