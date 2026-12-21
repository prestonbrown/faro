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

Render time per frame, 12 windows, while stepping through the selection (median / p95 / max ms),
measured in vdesk from the daemon's trace log (`render requested` to `render complete`).
vdesk's compositor delivers frames every 32 ms, so these are render costs, not a 60 Hz
measurement; a frame has 16.7 ms at 60 Hz.

| Screen, renderer | grid | fan | carousel |
|---|---|---|---|
| 5120x2160 at 125%, Software | 1.7 / 2.5 / 11.4 | 5.6 / 6.9 / 15.9 | 5.5 / 6.7 / 7.6 |
| 5120x2160 at 125%, Software before the speed-up | 8.7 / 14.3 / 30.1 | 53.3 / 67.7 / 80.0 | 61.1 / 70.2 / 86.5 |
| 3440x1440 at 100%, Software | 1.8 / 2.6 / 6.6 | 6.3 / 9.3 / 16.9 | 5.9 / 8.5 / 20.3 |
| 3440x1440 at 100%, Software before the speed-up | 4.4 / 15.6 / 29.1 | 24.4 / 31.5 / 45.3 | 29.2 / 39.4 / 57.1 |

The "before" rows were measured with the same script on the same day while the machine was
loaded by other builds, so they are higher than the earlier table (fan 21.8, carousel 26.8 at 5K)
and 5K is not faster than 3440 in them for any reason but load: the switcher window is the same
size in points on both screens, so a 3440x1440 buffer (1536x622) has fewer pixels than the 5K one
(1920x778).

Render time under load (`swbench`, 5120x2160 at 125%, four raster threads, 12 windows, wall time of the
raster step, median / p95 / max ms; median of three runs each). The synthetic load is 30 busy-loop
processes on a 32-thread machine; "none" adds no load, but other builds were running (1-minute load 18-24).

| Load | Raster thread scheduling | fan | carousel |
|---|---|---|---|
| none (machine load 18-24) | default | 6.4 / 9.1 / 16.9 | 7.5 / 8.9 / 11.7 |
| none (machine load 18-24) | nice -10, 100 us slice | 5.9 / 7.7 / 9.7 | 7.9 / 9.4 / 14.0 |
| 30 busy loops at nice 0 (load 19-37) | default | 20.5 / 32.8 / 40.8 | 28.3 / 45.2 / 56.1 |
| 30 busy loops at nice 0 (load 19-37) | nice -10, 100 us slice | 14.9 / 23.3 / 39.0 | 23.8 / 33.0 / 53.7 |
| 30 busy loops at nice 10 (load 36-37) | default | 16.0 / 23.7 / 36.9 | 24.9 / 35.9 / 49.5 |
| 30 busy loops at nice 10 (load 36-37) | nice -10, 100 us slice | 14.5 / 24.0 / 38.4 | 20.7 / 34.9 / 52.8 |

The raster threads set a nice value of -10 and a 100 us time slice when the kernel allows it
(`RLIMIT_NICE`; the slice needs no privilege). That shortens fan and carousel frames under load by
10-30 % at the median, but not to 60 Hz: with every core busy a frame still waits for a core and shares
it with a hyper-threaded sibling. Nice alone (-5, -10) and the slice alone each gave less than both
together; setting them on the thread that builds the frame as well made no difference, so only the raster
threads are touched. Run-queue wait of a raster thread (`/proc/PID/task/TID/schedstat`) was 2.5 s
against 1.1 s of CPU in 4 s of the default run under nice-0 load, and 1.5 s against 1.9 s with the settings.

Where the time went (callgrind on a synthetic frame sequence, `examples/swbench.rs`): about half of a
fan or carousel frame was bilinear texture sampling in the per-pixel float path, then triangle row
setup (a fan thumbnail was about 600 triangles), then the per-primitive tile cache. The fixes, in order:

1. `vendor/egui_software_backend`: the upstream 0.0.3 crate, vendored. Textured rows sample in
   16.16 fixed point with packed 8-bit lerps, SSE2 for the four-texel blend inside the texture,
   no destination read for opaque pixels, and texture coordinates taken from exact edge weights.
2. Fan cards use flat meshes (an affine mapping needs no grid lines), carousel cards subdivide
   across only.
3. Rasterizing runs on a pool of up to four threads that exists only while the switcher is shown.

`swbench` (same frames, same process, 5K window, wall time of the raster step, four threads):
fan 6.5 ms and carousel 8.5 ms against 33.8 and 47.2 ms for upstream. Against the GPU renderer in vdesk,
thumbnails match; the remaining differences are the GPU's anti-aliased card outlines and text edges.
Hidden RSS with 12 windows at 5K after six shows and 20 s idle: 88.6 MB, against 88.7 MB before.

What held the memory: the GPU driver stack (Vulkan/GL libraries and wgpu, about 140 MB of
file-backed pages and 20 MB of heap), and one tokio worker thread per core (32 here), each
with a stack and its own malloc arena.

How the code keeps it down:

1. `render_backend = "Default"` is the software renderer for every layout. Changing the backend
   in the config restarts the daemon when the switcher is hidden. `Vulkan` and `Gl` use the GPU.
2. The runtime has two worker threads and at most four blocking threads; malloc arenas are
   capped at two (`src/main.rs`, `src/memory.rs`).
3. Hiding the switcher drops its buffer and surface, then trims the heap (`malloc_trim`).

Swap test: build with `--features page-out-test`, then `FARO_TEST_PAGEOUT=1 faro daemon`
pushes all of its pages out on `SIGUSR1`. `memory-check.sh` does this and times the next
show. Release builds have no such hook. The test machine's swap is zram.
