# TaskScope

TaskScope is a portable task manager for 64-bit Windows (x64). Inspect processes, watch CPU, memory, disk, network and GPU activity, and manage startup apps and services.

## Install and run

1. [Download TaskScope.exe for Windows x64](https://github.com/vibecoder859-stack/TaskScope/releases/latest/download/TaskScope.exe). You can also find it under **Assets** on the [latest release page](https://github.com/vibecoder859-stack/TaskScope/releases/latest).
2. Move the file to a folder you want to keep it in and double-click it. You can pin it to Start or the taskbar.

The app is about 6.3 MiB. You only need the EXE. No installer, Rust toolchain or source download is required. To update, close TaskScope and replace the EXE. To uninstall, close it and delete the file.

TaskScope runs as the current user and leaves Windows Task Manager and Ctrl+Shift+Esc unchanged. See [performance measurements](PERFORMANCE.md) for the comparison and its limitations.

## Controls

- **Processes** — Search by name or PID. Click a column heading to sort and click it again to reverse the order. Right-click any row for **End task** or **End process tree**. Both actions show the affected names and PIDs for confirmation.
- **Performance** — Hover over a chart to inspect a sample. The charts keep 60 readings. Use the update menu for 1, 2 or 5 seconds between samples. The default is 2 seconds. A gap indicates that no counter reading was available.
- **Details** — Select a process to copy its path or reconstructed command line, set its priority, or change its CPU affinity. The right-click menu also works here. Priorities range from Low to High. Affinity covers the mask exposed by Windows for the process's processor group.
- **Startup apps** — Select a standard Run entry or Startup folder item to enable or disable it at sign-in. Changes to all-user entries can require administrator rights. Packaged startup tasks, scheduled tasks, and policy-managed startup mechanisms are outside this list. The app preserves the original command or shortcut and updates the [Windows StartupApproved flags](https://stackoverflow.com/questions/59847480/nsis-installer-defaults-to-previous-startup-preferences). Unknown flag formats are read-only.
- **Services** — Select a service to start, stop or restart it. Stop and restart are available when the service accepts stop requests. Restart waits for Windows to report that the service has stopped. Windows may reject the subsequent start. Check the reported status if this happens.
- **Users** — Shows signed-in Windows sessions and resource totals from processes that can be associated with them. Services, startup items and sessions refresh every five seconds and on request.
- **App history** — Records CPU time, peak combined memory and read/write totals in memory since launch. History groups by executable path when available and otherwise by name. Data from completed apps remains until TaskScope closes. Processes that start and exit between samples may be missed.

Windows can restrict process information even for an administrator. A dash means a detail is unavailable. Restricted resource counters can report zero. Process I/O includes operations such as pipes and files. The Performance disk graph uses the physical disk counter. Network combines received and transmitted bytes across interfaces. GPU shows the busiest reporting adapter.

Critical processes, TaskScope itself, and processes whose identities cannot be verified are protected against changes. Tree termination checks the reviewed set before acting, using creation timestamps to guard against PID reuse. A new child created after review is excluded. Termination can lose unsaved work, and a failure partway through a tree cannot undo earlier terminations.

## Build from source

Use x64 Windows and PowerShell. If you only want to run TaskScope, use the download above. Compiling dependencies can take several GB of temporary disk space.

1. Install [Rust with rustup](https://rustup.rs/) and [MSYS2](https://www.msys2.org/). This build uses the Rust GNU toolchain.
2. In the **MSYS2 MINGW64** shell, run `pacman -S --needed mingw-w64-x86_64-gcc mingw-w64-x86_64-binutils` to install GCC and the windres resource compiler.
3. Download **Code → Download ZIP** from the repository and extract it. Open PowerShell in the folder containing Cargo.toml. Alternatively, use Git with the following commands.

```powershell
git clone https://github.com/vibecoder859-stack/TaskScope.git
cd TaskScope
```

4. Build the app. Adjust the MSYS2 path if you installed it elsewhere.

```powershell
rustup toolchain install stable-x86_64-pc-windows-gnu
$env:Path = "C:\msys64\mingw64\bin;" + $env:Path
cargo +stable-x86_64-pc-windows-gnu build --release --locked
Copy-Item .\target\release\taskmgr.exe .\TaskScope.exe
.\TaskScope.exe
```

The portable file is now in the project root. After copying it, you can run `cargo clean` to remove local build outputs. The next build will recompile dependencies.

## Development checks

From the same PowerShell session, run the tests with the locked dependencies.

```powershell
cargo +stable-x86_64-pc-windows-gnu test --release --locked
```

The optional timing diagnostic runs with `cargo test --release --locked sampler_cost -- --ignored --nocapture`. Tests use live read-only data and simulated UI events. They do not terminate processes or change system settings. Sandboxed tests may see fewer processes and unavailable counters. Use a standard desktop session for a representative measurement.

## Contributors

- [vibecoder859-stack](https://github.com/vibecoder859-stack) — Project owner and maintainer.
- **OpenAI Codex** (AI assistant) — Wrote installation and build instructions, ran the release build and tests, and published and verified the Windows executable for v0.1.0.
