# Memory budget

The daemon is resident all day, so its footprint is a requirement. `tools/memory-check.sh`
measures it in the hidden session (`tools/vdesk.sh`) from `/proc/PID/smaps_rollup` and fails
when a budget is missed. Run it on a release build with the test hook (`cargo build --release --features page-out-test`).

Budgets (software renderer, two COSMIC Terminal windows open; more windows cost more, see below):

- Hidden RSS under 40 MB, after 20 show/hide cycles and after 20 s idle.
- Anonymous memory grows under 2 MB over 20 cycles.
- First frame under 100 ms (p95), and under 150 ms after a forced page-out.

Measured on this machine in vdesk (hidden daemon, two terminal windows; "before" is
`render_backend = "Vulkan"`, what the old `Default` used):

| | Vulkan | Software |
|---|---|---|
| Hidden RSS, never opened | 169 MB | 22 MB |
| Hidden RSS, after 20 cycles | 176 MB | 29 MB |
| Hidden anonymous, after 20 cycles | 32 MB | 9 MB |
| Threads | 10-14 | 7 |
| First frame, no page-out (median) | 568 ms | 6 ms |
| First frame, after a forced page-out | 550 ms | 25 ms |

The Vulkan first frame is wgpu creating its surface against the nested compositor, which
happens on every show because the surface is destroyed on hide. It is a vdesk cost, not
measured on a real display. The page-out rows say nothing about swap for Vulkan.

With 12 windows (capture buffers are kept while hidden), hidden RSS is larger:

| Screen | Vulkan | Software |
|---|---|---|
| 5120x2160 at 125%, never opened | 220 MB | 71 MB |
| 5120x2160 at 125%, after 15 shows | 232 MB | 103 MB |
| 3440x1440 at 100%, never opened | 210 MB | 70 MB |
| 3440x1440 at 100%, after 15 shows | 225 MB | 102 MB |

Of the 103 MB, about 46 MB is the capture buffers, 31 MB heap and 9 MB the binary.

Render time per frame, 12 windows, while stepping through the selection (median / p95 / max ms).
vdesk's compositor delivers frames every 32-48 ms, so these are render costs, not
a 60 Hz measurement; a frame has 16.7 ms at 60 Hz.

| Screen, renderer | grid | fan | carousel |
|---|---|---|---|
| 5120x2160 at 125%, Software | 2.1 / 3.6 / 12.6 | 21.8 / 25.1 / 28.5 | 26.8 / 29.2 / 36.4 |
| 5120x2160 at 125%, Vulkan | 0.5 / 32.0 / 44.8 | 2.3 / 31.9 / 32.1 | 1.0 / 32.0 / 32.1 |
| 3440x1440 at 100%, Software | 2.6 / 6.0 / 21.1 | 42.8 / 63.7 / 78.1 | 58.7 / 68.8 / 105.3 |
| 3440x1440 at 100%, Vulkan | 1.4 / 24.0 / 35.2 | 3.9 / 17.9 / 33.4 | 2.0 / 15.8 / 32.9 |

Software misses 60 Hz in fan and carousel on both screens, and the Vulkan p95 near 32 ms is
vdesk's frame callback pacing. The machine was shared during the runs, which inflates the
software numbers.

What held the memory: the GPU driver stack (Vulkan/GL libraries and wgpu, about 140 MB of
file-backed pages and 20 MB of heap), and one tokio worker thread per core (32 here), each
with a stack and its own malloc arena.

How the code keeps it down:

1. `render_backend = "Default"` draws fan and carousel on the GPU and the other layouts in
   software. Changing the layout in the config restarts the daemon when the switcher is
   hidden. `Vulkan`, `Gl` and `Software` force one renderer for every layout.
2. The runtime has two worker threads and at most four blocking threads; malloc arenas are
   capped at two (`src/main.rs`, `src/memory.rs`).
3. Hiding the switcher drops its buffer and surface, then trims the heap (`malloc_trim`).

Swap test: build with `--features page-out-test`, then `FARO_TEST_PAGEOUT=1 faro daemon`
pushes all of its pages out on `SIGUSR1`. `memory-check.sh` does this and times the next
show. Release builds have no such hook. The test machine's swap is zram.
