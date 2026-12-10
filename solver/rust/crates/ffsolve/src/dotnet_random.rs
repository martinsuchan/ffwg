//! .NET's seeded `System.Random` (`new Random(seed)`), bit for bit, so that
//! `ffsolve-rs trace --walks K --seed N` draws the same random walks as the C#
//! `ffsolve` (Program.cs `Trace`) and its JSON lines stay byte-identical.
//!
//! A seeded `Random` in .NET Core / .NET 5+ keeps the legacy algorithm for
//! compatibility (`Net5CompatSeedImpl` over `CompatPrng`): Knuth's subtractive
//! generator as .NET Framework implemented it, including its quirks (the second
//! index starts at 21, not Knuth's 31; a draw of `int.MaxValue` becomes
//! `int.MaxValue - 1`). Only the members the CLI needs are ported, plus
//! `next_double` for the tests.

/// C# `new Random(seed)` (the seeded, legacy-compatible implementation).
#[derive(Clone, Debug)]
pub struct DotNetRandom {
    seed_array: [i32; 56],
    inext: usize,
    inextp: usize,
}

const MSEED: i32 = 161_803_398;

impl DotNetRandom {
    /// C# `new Random(seed)`. `i32::MIN` is taken as `i32::MAX`, as .NET does.
    pub fn new(seed: i32) -> DotNetRandom {
        let mut seed_array = [0i32; 56];
        let subtraction = if seed == i32::MIN { i32::MAX } else { seed.abs() };
        let mut mj = MSEED - subtraction;
        seed_array[55] = mj;
        let mut mk: i32 = 1;
        let mut ii = 0usize;
        for _ in 1..55 {
            // Knuth's range is [1..55]; position 0 is unused.
            ii += 21;
            if ii >= 55 {
                ii -= 55;
            }

            seed_array[ii] = mk;
            mk = mj.wrapping_sub(mk);
            if mk < 0 {
                mk = mk.wrapping_add(i32::MAX);
            }

            mj = seed_array[ii];
        }

        for _ in 1..5 {
            for i in 1..56 {
                let mut n = i + 30;
                if n >= 55 {
                    n -= 55;
                }

                seed_array[i] = seed_array[i].wrapping_sub(seed_array[1 + n]);
                if seed_array[i] < 0 {
                    seed_array[i] = seed_array[i].wrapping_add(i32::MAX);
                }
            }
        }

        DotNetRandom { seed_array, inext: 0, inextp: 21 }
    }

    /// C# `CompatPrng.InternalSample`: the next value in `[0, int.MaxValue)`.
    fn internal_sample(&mut self) -> i32 {
        let mut loc_inext = self.inext + 1;
        if loc_inext >= 56 {
            loc_inext = 1;
        }

        let mut loc_inextp = self.inextp + 1;
        if loc_inextp >= 56 {
            loc_inextp = 1;
        }

        let mut ret = self.seed_array[loc_inext].wrapping_sub(self.seed_array[loc_inextp]);
        if ret == i32::MAX {
            ret -= 1;
        }

        if ret < 0 {
            ret = ret.wrapping_add(i32::MAX);
        }

        self.seed_array[loc_inext] = ret;
        self.inext = loc_inext;
        self.inextp = loc_inextp;
        ret
    }

    /// C# `CompatPrng.Sample`: `[0.0, 1.0)`.
    fn sample(&mut self) -> f64 {
        self.internal_sample() as f64 * (1.0 / i32::MAX as f64)
    }

    /// C# `CompatPrng.GetSampleForLargeRange`.
    fn sample_for_large_range(&mut self) -> f64 {
        let mut result = self.internal_sample();
        // Two draws, so the full range is covered.
        let negative = self.internal_sample() % 2 == 0;
        if negative {
            result = -result;
        }

        let mut d = result as f64;
        d += (i32::MAX - 1) as f64;
        d /= 2.0 * i32::MAX as f64 - 1.0;
        d
    }

    /// C# `Random.Next()`: `[0, int.MaxValue)`.
    pub fn next_int(&mut self) -> i32 {
        self.internal_sample()
    }

    /// C# `Random.Next(maxValue)`: `[0, max_value)`, 0 for `max_value` 0.
    /// Panics on a negative `max_value` (C# throws `ArgumentOutOfRangeException`).
    pub fn next_max(&mut self, max_value: i32) -> i32 {
        assert!(max_value >= 0, "'maxValue' must be a non-negative value. (Parameter 'maxValue')");
        (self.sample() * max_value as f64) as i32
    }

    /// C# `Random.Next(minValue, maxValue)`: `[min_value, max_value)`,
    /// `min_value` when they are equal. Panics if `min_value > max_value`.
    pub fn next_range(&mut self, min_value: i32, max_value: i32) -> i32 {
        assert!(min_value <= max_value, "'minValue' must be less than or equal to 'maxValue'. (Parameter 'minValue')");
        let range = max_value as i64 - min_value as i64;
        if range <= i32::MAX as i64 {
            (self.sample() * range as f64) as i32 + min_value
        } else {
            ((self.sample_for_large_range() * range as f64) as i64 + min_value as i64) as i32
        }
    }

    /// C# `Random.NextDouble()`: `[0.0, 1.0)`.
    pub fn next_double(&mut self) -> f64 {
        self.sample()
    }
}
