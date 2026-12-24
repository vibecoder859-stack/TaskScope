# TaskScope performance on Windows

## Results

The shipped build used 91.4% less private resident memory than the original in the first 30 measured seconds. The table compares the same length of time for each run. The final quick check used a five-second warmup, versus ten for both baselines. The three runs occurred at different times. The regular test suite ran separately on the machine during part of the final check.

| First 30 measured seconds | Private working set | Total working set | Private commit | CPU share | Mean handles |
| --- | ---: | ---: | ---: | ---: | ---: |
| Original TaskScope | 108.42 MiB | 184.69 MiB | 203.44 MiB | 0.1475% | 1,564 |
| Shipped TaskScope | 9.35 MiB | 28.79 MiB | 10.24 MiB | 0.1258% | 354 |
| Windows Task Manager | 75.23 MiB | 166.40 MiB | 91.38 MiB | 0.7158% | 1,984 |

The final check recorded a 1120 × 740 client at all 30 observations. One second accounted for 250 ms of the 453 ms total processor time. The source of that spike was not isolated. The full 90-second original averaged 111.01 MiB private and 0.1128% CPU. Native averaged 76.49 MiB and 0.7088%. The short final run therefore beats both on memory and the native app on CPU, but does not conclusively establish a sustained CPU gain over the original.

During a 21-second tab cycle after a three-second warmup, the shipped app averaged 9.88 MiB private and 0.1982% CPU. All 21 sidebar checks confirmed the intended tab. The first 21 seconds of the original click sequence averaged 0.2480% CPU, and all 42 seconds averaged 0.1860%. The old OpenGL surface did not return a readable selection via the client DC. Treat that workload comparison as indicative only. The final script probes visible sidebar pixels instead.

The [raw measurements](benchmarks/) include the original (`before2.csv`), native (`windows.csv`), shipped (`paced.csv`, `paced-tabs.csv`) and original interaction (`original-tabs.csv`) runs. Intermediate builds are included for transparency. The segment heap trial (`after2.csv`) averaged 7.68 MiB private and 0.0521% CPU over 90 seconds. The subsequent pre-pacing build (`final.csv`) averaged 9.63 MiB and 0.3385% with several bursts in the first 26 seconds. Its last 60 seconds averaged 0.0651% CPU. Its 42-second interaction run (`final-tabs.csv`) averaged 0.2138% CPU. These intermediate results are not the shipped binary.

## Test design

Tests ran on Windows x64 build 26300 with 12 logical processors and AMD Radeon 740M and NVIDIA GeForce RTX 4050 Laptop graphics. The original is the supplied standalone executable. The optimized executable is a release build made with Rust 1.100.1 for x86_64-pc-windows-gnu. Both were launched under the same desktop account. No priorities, affinities, Windows settings or process working-set limits were changed.

The longer test opens one visible window at a time, allows ten seconds for startup, then samples once a second for 90 seconds. Both TaskScope versions open on Processes with the same requested 1120 × 740 logical size, two-second process and chart updates, and five-second inventory refresh. A separate 42-second run sends a sidebar click every three seconds for two passes through the seven TaskScope tabs.

Windows Task Manager runs with its saved UI and update settings. That comparison describes the cost of running each app as configured on this desktop. Task Manager has a different feature set and potentially a different sampling cadence, window size and privilege level. Background processes and machine load vary over time. This is a single-host comparison.

### Reading the counters

- **Private working set** measures resident memory private to the process. **Working set** includes shared pages such as DLLs. **Private commit** measures the process's private committed memory, which can exceed resident memory. All three use MiB and come from GetProcessMemoryInfo with PROCESS_MEMORY_COUNTERS_EX2.
- CPU is the change in kernel plus user processor time divided by actual wall time and the number of logical processors. One millisecond of processor time per second is about 0.00833% of this machine. Reported CPU values cover the whole timed interval. Memory, thread and handle counts are arithmetic means of one-second observations. Lifetime peaks include startup.
- These measurements exclude separate system processes, desktop composition and dedicated GPU memory. They do not measure total system power. There is no working-set trimming, manual paging, forced collection, hidden helper process, paused history or slower refresh mode.

## Changes by subsystem

| Area | Original cost | Implementation |
| --- | --- | --- |
| Window and graphics | The original loaded OpenGL and vendor graphics modules, with additional DXGI work for GPU monitoring. | Keep the existing egui widgets and theme. Use winit, egui-winit, AccessKit and a GDI renderer for the single window. Rasterize premultiplied triangles and font atlas glyphs in 64-row strips. Pixel storage at 1120 physical pixels wide is 280 KiB. |
| Repaints | Each background update could schedule two egui passes. Unrelated inventory changes also repainted the process table. | Workers notify the window loop directly. Only visible data updates request drawing. Animation and pointer movement use the monitor refresh period while clicks and keyboard events bypass pacing. Tables borrow strings and use fixed-size arrays for visible cells. Input, timed egui events, clipboard, IME and accessibility still use the platform integration. The loop drains samples during minimization. |
| Process data | Toolhelp enumeration, retained process handles, separate queries and repeated string reconstruction. | Read a single aligned Windows process snapshot. Cache metadata by PID and exact creation time. Share strings with the UI and drop stale cache entries. Read priority, affinity and critical status through fresh limited-access handles. Check identity again for every action. |
| CPU and memory | Individual CPU counters and repeated system-time queries per process. | Read system times once per interval and physical memory once per snapshot. On multiple processor groups, query the all-group CPU average and normalize process times by elapsed capacity. |
| Disk, network and GPU | Full network address refresh and 3D adapter enumeration for counters that only need byte totals or utilization. | Keep physical-disk and GPU Engine PDH counters. Use interface octets grouped by adapter, GDI adapter identifiers and reusable aligned counter buffers. Sum valid engine samples per adapter, cap at 100%, and show the busiest adapter as before. |
| History and filtering | Cloned paths, new maps and repeated sorting or case conversion during interaction. | Reuse maps for deltas and combined peaks. Share app names and paths. Cache visible process order until the snapshot, tab, sort or search changes. Use allocation-free comparisons for ASCII and retain Unicode case conversion. |
| Inventory and actions | Large temporary service and Run-key buffers, plus periodic UI polling during actions. | Page through services with a reusable 64 KiB buffer and a larger fallback. Size registry buffers to the key. Wake the UI on completion. Keep confirmation, service state checks, startup revalidation and tree-wide preflight. |
| Packaging | The original binary occupied 14,335,488 bytes. | Thin LTO, one code generation unit, symbol stripping and a Windows segment heap manifest. The executable occupies 6,615,040 bytes. The lockfile contains 348 packages, down from 389, including dependencies for other targets. |

## Validation and remaining costs

All 17 release tests passed in a desktop session before the final frame pacing and table allocation changes, including the optional timing test. All 16 regular release tests passed again on the final code. Restricted execution also passed the regular suite, though some Windows counters were unavailable there. The live tests checked process creation time and bounded CPU and I/O totals against independent Win32 calls. They read 305 services, 16 startup entries and one session. Both GPU models appeared as the busiest adapter in different live runs. The UI test rendered all seven tabs at the minimum window size with 100%, 125%, 150% and 200% scaling and compared each strip against a single full-frame software render.

The rendering test checks strip consistency, not pixel equality with OpenGL. Real destructive actions were not executed. Confirmation tests use simulated input and disconnected action dispatch. Multiple processor groups, external GPU hot-plug, unusual display configurations, assistive technology and extended uptime remain untested.

In a live timing diagnostic with roughly 200 processes, three warm passes took 4.9–5.6 ms each for process data, 2.5–2.7 ms for the five performance graphs, 0.05–0.07 ms for history and 2.0–2.2 ms for inventory. These are elapsed times from a short diagnostic, separate from CPU accounting. Process enumeration and permission checks scale with process count. GPU counter cost depends on the number of reporting engines. History intentionally retains one entry per distinct executable or fallback name until exit. Removing old entries would lose user-visible data.

Large windows and continuous animation or scrolling require more software rasterization. Pixel storage grows with physical width, while the number of pixels drawn grows with area. egui's font atlas, text layouts, live process metadata, Windows DLLs and counter providers remain resident costs. The renderer supports the atlas and mesh primitives used by this app. Future user textures or custom paint callbacks would need additional handling.

## Reproduction

Use a 64-bit PowerShell desktop session in the project directory. Keep the test windows visible and avoid unrelated interaction. Close any existing native Task Manager before the native launch test. The benchmark never closes a process passed via `-ExistingId`. The preserved original in `target` is a local backup and will be lost if that directory is cleaned.

```powershell
.\tools\measure.ps1 -Exe .\target\TaskScope-before.exe -Seconds 90 -Csv target\old.csv
.\tools\measure.ps1 -Exe .\TaskScope.exe -Seconds 90 -Csv target\new.csv
.\tools\measure.ps1 -Exe .\TaskScope.exe -Seconds 42 -CycleTabs -Csv target\new-ui.csv
.\tools\measure.ps1 -Exe .\target\TaskScope-before.exe -Seconds 42 -CycleTabs -Csv target\old-ui.csv
.\tools\measure.ps1 -Exe "$env:SystemRoot\System32\Taskmgr.exe" -Seconds 90 -Csv target\native-repeat.csv
.\tools\summarize.ps1 -Csv target\old.csv,target\new.csv,target\native-repeat.csv | Format-List
```

Original SHA-256 `45312FADC0445AA6213BF7E820040323B39034184B215A07FEB4692A5F72076A`

Optimized SHA-256 `AA2074A77A4E0B1D1A8F0C7AE2995CFEED2F1EF3DAB750DF92EA576B3CD1B22F`

