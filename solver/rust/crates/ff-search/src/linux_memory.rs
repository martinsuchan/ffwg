//! Port of `LinuxMemory.cs`: a [`MemorySample`] from `/proc` and the cgroup limits.
//!
//! Each figure matches its Windows counterpart (solver/docs/041):
//! - **available**: `MemAvailable` from `/proc/meminfo`, capped inside every
//!   limited cgroup level by that limit minus the group's usage, with the group's
//!   reclaimable `inactive_file` cache added back; the tightest wins;
//! - **total**: `MemTotal`, or the tightest cgroup limit below it;
//! - **commit**: `CommitLimit - Committed_AS` with `vm.overcommit_memory = 2`;
//!   otherwise available + `SwapFree` (just available inside a cgroup limit);
//! - **private bytes**: `RssAnon + VmSwap` from `/proc/self/status`;
//! - **working set**: `RssAnon`, so private minus working set is exactly `VmSwap`.
//!
//! The parsing is split from the file reads (pure functions of the files' text)
//! so the tests can feed it text on any OS.

use std::collections::HashMap;

use crate::memory_status::MemorySample;

/// One cgroup level's memory limit, usage and reclaimable cache, in bytes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CgroupLimit {
    pub max: i64,
    pub current: i64,
    pub inactive_file: i64,
}

impl CgroupLimit {
    pub fn new(max: i64, current: i64, inactive_file: i64) -> CgroupLimit {
        CgroupLimit { max, current, inactive_file }
    }
}

/// A reading on Linux; `None` elsewhere or when `/proc` cannot be read.
pub fn try_read() -> Option<MemorySample> {
    #[cfg(target_os = "linux")]
    {
        let meminfo = read::try_read_text("/proc/meminfo")?;
        let status = read::try_read_text("/proc/self/status")?;
        compose(
            &meminfo,
            &status,
            read::try_read_text("/proc/sys/vm/overcommit_memory").as_deref(),
            &read::read_cgroup_limits(),
        )
    }

    #[cfg(not(target_os = "linux"))]
    {
        None
    }
}

/// Builds a reading from the files' text; `None` if `/proc/meminfo` has no `MemTotal`.
pub fn compose(meminfo: &str, status: &str, overcommit: Option<&str>, limits: &[CgroupLimit]) -> Option<MemorySample> {
    let mem = parse_key_values(meminfo, true);
    let get = |m: &HashMap<String, i64>, k: &str| m.get(k).copied().unwrap_or(0);
    let mut total = match mem.get("MemTotal") {
        Some(&t) if t > 0 => t,
        _ => return None,
    };

    // MemAvailable is there since Linux 3.14; before it, free + buffers + cache
    // is the usual estimate.
    let mut available = match mem.get("MemAvailable") {
        Some(&a) => a,
        None => get(&mem, "MemFree") + get(&mem, "Buffers") + get(&mem, "Cached"),
    };

    for limit in limits {
        total = total.min(limit.max);
        available = available.min(0.max(limit.max - limit.current + limit.inactive_file));
    }

    let commit = if overcommit.map(str::trim) == Some("2") {
        get(&mem, "CommitLimit") - get(&mem, "Committed_AS")
    } else if !limits.is_empty() {
        available
    } else {
        available + get(&mem, "SwapFree")
    };

    let me = parse_key_values(status, true);
    let resident = match me.get("RssAnon") {
        Some(&anon) => anon,
        None => get(&me, "VmRSS"),
    };
    let swapped = get(&me, "VmSwap");

    Some(MemorySample {
        available_physical: available,
        total_physical: total,
        available_commit: commit.max(0),
        private_bytes: resident + swapped,
        working_set: resident,
    })
}

/// `Key: value [kB]` lines (meminfo, status) or `key value` lines (cgroup
/// memory.stat). Values in kB are converted to bytes when `kib` is set; lines
/// that are not a number are skipped.
pub fn parse_key_values(text: &str, kib: bool) -> HashMap<String, i64> {
    let mut values = HashMap::new();
    for raw in text.split('\n') {
        let line = raw.trim();
        let split = match line.find([':', ' ', '\t']) {
            Some(s) if s > 0 => s,
            _ => continue,
        };

        let key = &line[..split];
        let rest = line[split + 1..].trim();
        let number = match rest.find([' ', '\t']) {
            Some(end) => &rest[..end],
            None => rest,
        };
        if let Some(value) = parse_digits(number) {
            values.insert(key.to_string(), if kib && rest.ends_with("kB") { value * 1024 } else { value });
        }
    }

    values
}

/// One level's limit from its files' text, or `None` when it has none: cgroup v2
/// writes `max`, and cgroup v1 a number near 2^63.
pub fn parse_limit(max: Option<&str>, current: Option<&str>, stat: Option<&str>, v1: bool) -> Option<CgroupLimit> {
    let limit = parse_digits(max?.trim())?;
    if limit >= i64::MAX / 2 {
        return None;
    }

    let used = current.and_then(|c| parse_digits(c.trim())).unwrap_or(0);
    let s = stat.map(|s| parse_key_values(s, false)).unwrap_or_default();
    let inactive = s.get(if v1 { "total_inactive_file" } else { "inactive_file" }).copied().unwrap_or(0);
    Some(CgroupLimit::new(limit, used, inactive))
}

/// C# `long.TryParse(text, NumberStyles.None, InvariantCulture)`: ASCII digits only.
fn parse_digits(text: &str) -> Option<i64> {
    if text.is_empty() || !text.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }

    text.parse().ok()
}

#[cfg(target_os = "linux")]
mod read {
    use super::{CgroupLimit, parse_limit};

    const CGROUP_ROOT: &str = "/sys/fs/cgroup";

    /// The limits that apply to this process. With cgroup v2 these are every
    /// limited level from its own group (`0::/path` in `/proc/self/cgroup`) up to
    /// the root. With v1 it is the memory controller's own group.
    pub(super) fn read_cgroup_limits() -> Vec<CgroupLimit> {
        let mut limits = Vec::new();
        let membership = try_read_text("/proc/self/cgroup");
        let unified = membership
            .as_deref()
            .and_then(|m| m.split('\n').find(|l| l.starts_with("0::")))
            .map(|l| l[3..].trim().to_string());

        if let Some(unified) = unified
            && std::path::Path::new(&format!("{CGROUP_ROOT}/cgroup.controllers")).is_file()
        {
            let mut dir = if unified.len() > 1 { format!("{CGROUP_ROOT}{unified}") } else { CGROUP_ROOT.to_string() };
            while dir.starts_with(CGROUP_ROOT) {
                if let Some(limit) = parse_limit(
                    try_read_text(&format!("{dir}/memory.max")).as_deref(),
                    try_read_text(&format!("{dir}/memory.current")).as_deref(),
                    try_read_text(&format!("{dir}/memory.stat")).as_deref(),
                    false,
                ) {
                    limits.push(limit);
                }

                if dir == CGROUP_ROOT {
                    break;
                }

                match dir.rfind('/') {
                    Some(cut) => dir.truncate(cut),
                    None => break,
                }
            }

            return limits;
        }

        let v1_dir = format!("{CGROUP_ROOT}/memory");
        if let Some(limit) = parse_limit(
            try_read_text(&format!("{v1_dir}/memory.limit_in_bytes")).as_deref(),
            try_read_text(&format!("{v1_dir}/memory.usage_in_bytes")).as_deref(),
            try_read_text(&format!("{v1_dir}/memory.stat")).as_deref(),
            true,
        ) {
            limits.push(limit);
        }

        limits
    }

    /// The file's text, or `None` when it is missing or unreadable.
    pub(super) fn try_read_text(path: &str) -> Option<String> {
        std::fs::read_to_string(path).ok()
    }
}
