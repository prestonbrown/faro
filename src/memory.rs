//! Keeps the hidden daemon small: caps malloc arenas and gives free heap pages back when the
//! switcher hides. The `page-out-test` feature adds a test hook that pushes the daemon's pages
//! out to swap, for `tools/memory-check.sh`.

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

/// Address ranges of `/proc/self/maps` worth paging out: readable, and not one of the
/// kernel's special mappings.
#[cfg(feature = "page-out-test")]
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

/// Test hook: pushes every page of this process out to swap or the page cache, as long idle
/// memory pressure would. Enabled by `FARO_TEST_PAGEOUT=1`; SIGUSR1 triggers it.
#[cfg(feature = "page-out-test")]
pub fn page_out() {
    let Ok(maps) = std::fs::read_to_string("/proc/self/maps") else {
        return;
    };
    for (start, end) in readable_ranges(&maps) {
        // SAFETY: the range is a mapping of this process, and PAGEOUT only moves pages
        // between memory and swap or the page cache; contents never change.
        unsafe {
            libc::madvise(start as *mut libc::c_void, end - start, libc::MADV_PAGEOUT);
        }
    }
}

#[cfg(all(test, feature = "page-out-test"))]
mod tests {
    use super::*;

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
