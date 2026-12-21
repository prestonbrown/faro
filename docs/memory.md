# Memory budget

The daemon is resident all day, so its footprint is a requirement. `tools/memory-check.sh`
measures it in the hidden session (`tools/vdesk.sh`) from `/proc/PID/smaps_rollup` and fails
when a budget is missed. Run it on a release build (`cargo build --release`).

Budgets (software renderer, two COSMIC Terminal windows open):

- Hidden RSS under 40 MB, after 20 show/hide cycles and after 20 s idle.
- Anonymous memory grows under 2 MB over 20 cycles.
- First frame under 100 ms (p95), and under 150 ms after a forced page-out.

Measured on this machine (hidden daemon, before the change is `render_backend = "Vulkan"`,
which the old `Default` used):

| | before | after |
|---|---|---|
| Hidden RSS, never opened | 169 MB | 21 MB |
| Hidden RSS, after cycles | 170 MB | 28 MB |
| Hidden anonymous | 32 MB | 9 MB |
| Threads | 40-44 | 7 |
| First frame, after page-out | 571 ms | 10-23 ms |

What held the memory: the GPU driver stack (Vulkan/GL libraries and wgpu, about 140 MB of
file-backed pages and 20 MB of heap), and one tokio worker thread per core (32 here), each
with a stack and its own malloc arena.

How the code keeps it down:

1. `render_backend = "Default"` is the software renderer. `Vulkan` and `Gl` still draw on the GPU.
2. The runtime has two worker threads and at most four blocking threads; malloc arenas are
   capped at two (`src/main.rs`, `src/memory.rs`).
3. Hiding the switcher drops its buffer and surface, then trims the heap (`malloc_trim`).
4. While hidden, the daemon checks every 30 s whether the kernel swapped any of its pages out
   and, if so, asks it to read them back (`madvise(MADV_WILLNEED)`). A show request does the
   same before the first frame.

Swap test: `FARO_TEST_PAGEOUT=1 faro daemon` pushes all of its pages out on `SIGUSR1`
(`cold` also turns the read-back off). `memory-check.sh` does this and times the next show;
`PAGEOUT=cold` measures without the read-back. The test machine's swap is zram, so a page-in
costs microseconds; the read-back's benefit on a disk swap is not measured.
