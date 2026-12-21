//! Keeps the daemon small and quick to wake after a long idle.
//!
//! The daemon sits hidden for hours, so the kernel swaps its anonymous pages out and drops its
//! clean file pages. The first switch then waits on one disk read per page. This module trims
//! the heap when the switcher hides, caps arenas, and asks the kernel to read the daemon's pages
//! back ahead of time (`prefetch`), in one batch instead of one fault at a time.

use std::{
    fs,
    sync::atomic::{AtomicBool, Ordering},
    time::Duration,
};

/// How often the hidden daemon checks whether the kernel took pages away.
pub const WARM_INTERVAL: Duration = Duration::from_secs(30);

/// Caps malloc arenas at two. Call before any thread exists, so worker threads share arenas
/// instead of each growing its own.
pub fn limit_arenas() {
    // SAFETY: mallopt only sets an allocator parameter.
    unsafe {
        libc::mallopt(libc::M_ARENA_MAX, 2);
    }
}

/// Gives free heap pages back to the kernel.
pub fn trim_heap() {
    // SAFETY: malloc_trim only releases free memory.
    unsafe {
        libc::malloc_trim(0);
    }
}

/// Kilobytes of this process the kernel has swapped out, from a `smaps_rollup` text.
pub fn swapped_kb(smaps_rollup: &str) -> u64 {
    smaps_rollup
        .lines()
        .find_map(|line| line.strip_prefix("Swap:"))
        .and_then(|rest| rest.split_whitespace().next())
        .and_then(|kb| kb.parse().ok())
        .unwrap_or(0)
}

/// Address ranges of `/proc/self/maps` worth reading back: readable, and not one of the
/// kernel's special mappings.
pub fn readable_ranges(maps: &str) -> Vec<(usize, usize)> {
    maps.lines()
        .filter_map(|line| {
            let mut fields = line.split_whitespace();
            let (range, perms) = (fields.next()?, fields.next()?);
            let name = fields.nth(3).unwrap_or("");
            if !perms.starts_with('r') || matches!(name, "[vvar]" | "[vvar_vclock]" | "[vdso]" | "[vsyscall]") {
                return None;
            }
            let (start, end) = range.split_once('-')?;
            Some((
                usize::from_str_radix(start, 16).ok()?,
                usize::from_str_radix(end, 16).ok()?,
            ))
        })
        .collect()
}

fn advise_all(advice: libc::c_int) {
    let Ok(maps) = fs::read_to_string("/proc/self/maps") else {
        return;
    };
    for (start, end) in readable_ranges(&maps) {
        // SAFETY: the range is a mapping of this process, and WILLNEED and PAGEOUT only move
        // pages between memory and swap or the page cache; contents never change.
        unsafe {
            libc::madvise(start as *mut libc::c_void, end - start, advice);
        }
    }
}

/// Test hook: turns `prefetch` into a no-op, to measure what it saves.
static PREFETCH_OFF: AtomicBool = AtomicBool::new(false);

pub fn disable_prefetch() {
    PREFETCH_OFF.store(true, Ordering::Relaxed);
}

/// Asks the kernel to read this process's swapped and dropped pages back, in the background.
pub fn prefetch() {
    if PREFETCH_OFF.load(Ordering::Relaxed) {
        return;
    }
    advise_all(libc::MADV_WILLNEED);
}

/// Reads the pages back only when the kernel has swapped some out.
pub fn keep_warm() {
    let swapped = fs::read_to_string("/proc/self/smaps_rollup").map(|text| swapped_kb(&text));
    if swapped.is_ok_and(|kb| kb > 0) {
        prefetch();
    }
}

/// Test hook: pushes every page of this process out to swap or the page cache, as long idle
/// memory pressure would. Enabled by `FARO_TEST_PAGEOUT=1` (`cold` also turns
/// `prefetch` off); SIGUSR1 triggers it.
pub fn page_out() {
    advise_all(libc::MADV_PAGEOUT);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn swapped_kb_reads_the_swap_line_only() {
        let text = "Rss:  100 kB\nSwapPss:  7 kB\nSwap:   2048 kB\nLocked: 0 kB\n";
        assert_eq!(swapped_kb(text), 2048);
        assert_eq!(swapped_kb("Rss: 5 kB\n"), 0);
        assert_eq!(swapped_kb(""), 0);
    }

    #[test]
    fn readable_ranges_skip_unreadable_and_special_mappings() {
        let maps = "\
00400000-00452000 r-xp 00000000 08:01 1234 /usr/bin/faro
7ffd0000-7ffd2000 rw-p 00000000 00:00 0 [stack]
7ffe0000-7ffe4000 r--p 00000000 00:00 0 [vvar]
7ffe4000-7ffe6000 r-xp 00000000 00:00 0 [vdso]
7fff0000-7fff1000 ---p 00000000 00:00 0
7fff1000-7fff3000 rw-p 00000000 00:00 0
";
        assert_eq!(
            readable_ranges(maps),
            vec![(0x400000, 0x452000), (0x7ffd0000, 0x7ffd2000), (0x7fff1000, 0x7fff3000)]
        );
    }
}
