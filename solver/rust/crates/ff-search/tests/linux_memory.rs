//! Port of `LinuxMemoryTests.cs`: the Linux reading behind `MemoryStatus`
//! (solver/docs/041), fed the text of `/proc` and cgroup files so it runs on any OS.

use ff_search::linux_memory::{self, CgroupLimit};
use ff_search::memory_status::MemoryStatus;
use ff_testkit::{Trial, case, run};

const KIB: i64 = 1024;
const GB: i64 = 1 << 30;

// Trimmed from a real 32 GB machine; the tabs and padding are as the kernel writes them.
const MEMINFO: &str = "MemTotal:       33554432 kB\n\
MemFree:         2097152 kB\n\
MemAvailable:   16777216 kB\n\
Buffers:          524288 kB\n\
Cached:         12582912 kB\n\
SwapTotal:       8388608 kB\n\
SwapFree:        6291456 kB\n\
CommitLimit:    25165824 kB\n\
Committed_AS:   20971520 kB\n\
HugePages_Total:       0\n";

const STATUS: &str = "Name:\tffsolve\n\
Uid:\t1000\t1000\t1000\t1000\n\
VmRSS:\t 5242880 kB\n\
RssAnon:\t 4194304 kB\n\
RssFile:\t 1048576 kB\n\
VmSwap:\t  524288 kB\n\
Threads:\t12\n";

const CLASS: &str = "LinuxMemoryTests";

fn main() {
    let trials: Vec<Trial> = vec![
        case(format!("{CLASS}::Compose_NoCgroupLimit_MatchesTheWindowsFigures"), || {
            let s = linux_memory::compose(MEMINFO, STATUS, Some("0\n"), &[]).expect("a reading");
            assert_eq!(32 * GB, s.total_physical);
            assert_eq!(16 * GB, s.available_physical, "MemAvailable, page cache included");
            assert_eq!((16 + 6) * GB, s.available_commit, "heuristic overcommit: what RAM and swap can still take");
            assert_eq!(4 * GB + (512 * 1024 * KIB), s.private_bytes, "RssAnon + VmSwap");
            assert_eq!(4 * GB, s.working_set, "RssAnon, so private - working set = VmSwap");
        }),
        case(format!("{CLASS}::Compose_StrictOvercommit_UsesTheCommitLimit"), || {
            let s = linux_memory::compose(MEMINFO, STATUS, Some("2"), &[]).expect("a reading");
            assert_eq!(4 * GB, s.available_commit, "CommitLimit - Committed_AS");
        }),
        case(format!("{CLASS}::Compose_TightestCgroupLimitWins_WithItsReclaimableCacheAddedBack"), || {
            let limits = [
                CgroupLimit::new(8 * GB, 6 * GB, GB),  // the container: 3 GB left
                CgroupLimit::new(24 * GB, 10 * GB, 0), // a parent slice: 14 GB left
            ];
            let s = linux_memory::compose(MEMINFO, STATUS, Some("0"), &limits).expect("a reading");
            assert_eq!(8 * GB, s.total_physical);
            assert_eq!(3 * GB, s.available_physical);
            assert_eq!(3 * GB, s.available_commit, "inside a limit, no swap is counted on");
        }),
        case(format!("{CLASS}::Compose_OldKernel_EstimatesAvailable_AndOldStatusFallsBackToVmRss"), || {
            let meminfo = "MemTotal: 1048576 kB\nMemFree: 262144 kB\nBuffers: 65536 kB\nCached: 131072 kB\n";
            let s = linux_memory::compose(meminfo, "VmRSS:\t 102400 kB\n", None, &[]).expect("a reading");
            assert_eq!((262144 + 65536 + 131072) * KIB, s.available_physical);
            assert_eq!(102400 * KIB, s.working_set);
            assert_eq!(102400 * KIB, s.private_bytes);
        }),
        case(format!("{CLASS}::Compose_NoMemTotal_IsNotAReading"), || {
            assert!(linux_memory::compose("garbage\n", STATUS, None, &[]).is_none());
        }),
        case(format!("{CLASS}::ParseLimit_V2AndV1_UnlimitedIsNone"), || {
            assert_eq!(None, linux_memory::parse_limit(Some("max\n"), Some("123"), None, false));
            assert_eq!(None, linux_memory::parse_limit(Some("9223372036854771712\n"), Some("123"), None, true));
            assert_eq!(None, linux_memory::parse_limit(None, None, None, false));

            assert_eq!(
                Some(CgroupLimit::new(4 * GB, 3 * GB, 512)),
                linux_memory::parse_limit(
                    Some(&format!("{}\n", 4 * GB)),
                    Some(&format!("{}\n", 3 * GB)),
                    Some("anon 100\ninactive_file 512\nactive_file 9\n"),
                    false
                )
            );
            assert_eq!(
                Some(CgroupLimit::new(2 * GB, GB, 64)),
                linux_memory::parse_limit(
                    Some(&format!("{}", 2 * GB)),
                    Some(&format!("{GB}")),
                    Some("inactive_file 1\ntotal_inactive_file 64\n"),
                    true
                )
            );
        }),
        sample_on_this_machine(),
    ];

    run(trials);
}

/// Whichever path this OS takes (Windows API or /proc), the reading must be
/// usable by the guard. Elsewhere the Rust fallback is "unknown" (no GC to ask),
/// which has no private-bytes figure: inconclusive there.
fn sample_on_this_machine() -> Trial {
    let name = format!("{CLASS}::Sample_OnThisMachine_IsSane");
    if !(cfg!(windows) || cfg!(target_os = "linux")) {
        return ff_testkit::inconclusive_trial(name, "no memory reading on this OS (fallback is unknown)");
    }

    case(name, || {
        let s = MemoryStatus::sample();
        assert!(s.total_physical > 0);
        assert!(s.available_physical > 0);
        assert!(s.available_physical <= s.total_physical);
        assert!(s.private_bytes > 0);
    })
}
