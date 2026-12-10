//! `DotNetRandom` against .NET's seeded `System.Random` (Rust-only; `trace
//! --walks --seed` depends on it). `data/dotnet-random.txt` was written by a
//! scratch .NET 11 console: for each seed (0, 1, 42, 20261210, int.MaxValue,
//! int.MinValue, -7), each line from a fresh `new Random(seed)`:
//!
//! ```text
//! seed S next    1000 x Next()
//! seed S next7   1000 x Next(7)
//! seed S range   1000 x Next(-5, 9)
//! seed S mixed   200 x { Next(int.MinValue, int.MaxValue), Next(0, 0), Next(1),
//!                        BitConverter.DoubleToInt64Bits(NextDouble()) }
//! ```

use ff_testkit::{Trial, case, run};
use ffsolve::dotnet_random::DotNetRandom;

const DATA: &str = include_str!("data/dotnet-random.txt");

fn main() {
    let mut trials: Vec<Trial> = Vec::new();
    for line in DATA.lines().filter(|l| !l.is_empty()) {
        let mut fields = line.split(' ');
        assert_eq!(fields.next(), Some("seed"));
        let seed: i32 = fields.next().unwrap().parse().unwrap();
        let kind = fields.next().unwrap().to_string();
        let expected: Vec<i64> = fields.map(|f| f.parse().unwrap()).collect();
        trials.push(case(format!("DotNetRandom::matches_dotnet::{kind},{seed}"), move || {
            let mut rng = DotNetRandom::new(seed);
            let actual: Vec<i64> = match kind.as_str() {
                "next" => (0..1000).map(|_| rng.next_int() as i64).collect(),
                "next7" => (0..1000).map(|_| rng.next_max(7) as i64).collect(),
                "range" => (0..1000).map(|_| rng.next_range(-5, 9) as i64).collect(),
                "mixed" => (0..200)
                    .flat_map(|_| {
                        [
                            rng.next_range(i32::MIN, i32::MAX) as i64,
                            rng.next_range(0, 0) as i64,
                            rng.next_max(1) as i64,
                            rng.next_double().to_bits() as i64,
                        ]
                    })
                    .collect(),
                other => panic!("unknown sequence {other}"),
            };
            assert_eq!(actual.len(), expected.len(), "{kind} seed {seed}: count");
            for (i, (a, e)) in actual.iter().zip(&expected).enumerate() {
                assert_eq!(a, e, "{kind} seed {seed}: value {i}");
            }
        }));
    }

    run(trials);
}
