# timelapse4sai2

Record PaintTool SAI 2 canvases as MP4 timelapses, similar to Procreate's
time-lapse feature. The project includes a Rust core, a CLI, and a desktop GUI,
so you can use it as either a command-line tool or a GUI application.

**Supported platforms: Windows x64 and Linux x64.** Both the CLI and desktop GUI
run natively on both operating systems. On Linux, SAI2 itself runs under Wine,
Bottles, or Flatpak.

## SAI2 version support

This project reads SAI2's in-memory canvas data instead of capturing the screen,
so it is tied to specific executable layouts. The following 64-bit builds are
known and tested:

| Build | MD5 | Session RVA |
| --- | --- | --- |
| Preview 2026-07-02b | `6f3f351303cf3896f4c2977925c994c2` | `0x32eb20` |
| Major Renovated 2026-10-19 | `44aee0ba61ea9f215b1b4dcb4d6d23e0` | `0x47a380` |

Unknown **Renovated** builds can be recognized by signature scanning, but they
must have a canvas open before runtime layout validation can complete. SAI
updates may change memory layouts, so automatic matching is not guaranteed.
Other unknown builds are rejected.

If you are using a version older than Preview 2026-07-02b, consider upgrading.

## Requirements

- [PaintTool SAI Ver.2 64-bit](https://www.systemax.jp/en/sai/devdept.html),
  running natively on Windows or under Wine on Linux.
- [FFmpeg](https://ffmpeg.org/download.html) with `libx264` or `h264_nvenc` in
  `PATH` for video export.
- Linux process access: the tool reads SAI memory through `process_vm_readv`.
  `EPERM`/`EACCES` usually means `ptrace_scope`, container permissions, or a
  different user.
- Linux input watching: read access to `/dev/input/event*`. Use
  `--no-input-watch` to record on a timer instead.
- GUI: an X11 or Wayland session with a working OpenGL driver.

## Usage

### Releases

Download the Windows x64 ZIP ending in `-gui.zip` from the releases page and
extract it to a folder. Open `timelapse4sai2-gui.exe` for the desktop app.
The separate `-cli.zip` contains `timelapse4sai2.exe` for terminal use.
Linux releases also provide separate `-gui.tar.gz` and `-cli.tar.gz` archives.
The Linux GUI is also available as an `.AppImage`:

```sh
chmod +x timelapse4sai2-*-linux-x64-gui.AppImage
./timelapse4sai2-vVERSION-linux-x64-gui.AppImage
```

Linux release binaries require glibc 2.35 or newer.

### Windows launcher

Build with `cargo build --release --locked` and keep `sai2-launcher.exe`
next to `timelapse4sai2.exe`. Launch via the former to open SAI2 and the
dashboard together. On first use it finds a running SAI2 or prompts for
`sai2.exe`. Use `--settings` to remember a mode (both, SAI2 only, or ask),
`--path` to change the executable, or `--sai-only` / `--both` for one launch.
Preferences live in the shared file below.
The launcher exits after starting the programs. Opening SAI2 directly is
unaffected. Recording still starts manually.

### Shared preferences

Windows uses `%APPDATA%/timelapse4sai2/config.toml`. Linux uses
`$XDG_CONFIG_HOME/timelapse4sai2/config.toml` (default `~/.config/timelapse4sai2/config.toml`).
The first launch imports the old launcher and recording directory JSON files.
The GUI imports its appearance and recent sessions on first use. Window
geometry remains in eframe storage. Run `timelapse4sai2 config` to print
the active path and defaults.

In the idle dashboard, press S for settings. Use Up/Down to select,
Left/Right to adjust, or type numbers directly. Enter saves, Esc discards.
R reloads the file while idle. GUI recording and export edits are saved
automatically. Restart other open clients to pick up changes.
Use `record 0` to start a fresh session under the configured directory.
Explicit CLI paths and flags override preferences for that run only.
Use `--input-watch` or `--include-provisional` to reverse saved switches.
File overwrite and canvas mismatch permissions are never persisted.

### Terminal dashboard

Run `timelapse4sai2` without arguments in a terminal or use `--tui`.
The dashboard uses Chinese labels and reads `recordings/` in the working
directory by default. Press R after opening or closing canvases.
Press D while idle to choose a recording directory. The dashboard remembers
this folder across launches. Existing sessions stay in their original folders.

- Select a canvas with the arrow keys. Enter resumes the newest session
  with a matching path or starts a new one. N always starts a new one.
- During recording, Enter saves and pauses the active recording even
  when browsing another canvas. Q saves and exits.
- Tab opens history. Select a session and press Enter to resume it with
  the matching canvas open, or E to export it independently. F changes
  frame rate, G changes quality, Enter starts and Esc returns. MP4 files
  go inside the session directory. Space cancels an export.
- Use `--interactive` for the plain menu or build with `--no-default-features`
  to omit the dashboard dependencies.

### Lossless storage

New sessions use adaptive XOR (format v2) with an 8 MiB raw tile cache and
up to 8 delta links by default. In the dashboard press S and adjust
`adaptive_xor`, `cache_size_mb` (1 to 256), and `max_delta_depth` (1 to 16)
under `[recording]`. Use `--full-tiles` for a new v1 session if you need to
open it with older releases. Existing sessions keep their original format.

In history, O makes a verified v2 copy of a stopped session. Space cancels.
The source stays intact, so initially both copies consume space. The copy is
selected and becomes the newest matching session for automatic resume.
Exported videos are separate and are not copied. CLI equivalents:

```sh
timelapse4sai2 optimize recordings/original recordings/optimized --adaptive-xor --cache-size-mb 8 --max-delta-depth 8
timelapse4sai2 optimize recordings/optimized recordings/legacy --full-tiles
```

The destination must be new. Optimization compares the decoded bytes for
every referenced tile before publishing the new manifest.

### Build and CLI usage

Build the CLI:

```sh
cargo build --release --locked
```

With SAI2 running:

```sh
# Show the detected build and module base.
./target/release/timelapse4sai2 detect

# List open canvases. The index is only valid for the current canvas list.
./target/release/timelapse4sai2 canvases

# Export one canvas to PNG.
./target/release/timelapse4sai2 dump 0 test.png

# Record canvas 0 into an incremental session.
./target/release/timelapse4sai2 record 0 recordings/my-session
```

Use `--pid 1234` before the subcommand when multiple SAI processes are running.
Stop a recording with Ctrl-C or SIGTERM; the recorder drains pending captures
before exiting.

Inspect, verify, or export a finished session without SAI running:

```sh
./target/release/timelapse4sai2 info recordings/my-session
./target/release/timelapse4sai2 verify recordings/my-session
./target/release/timelapse4sai2 export recordings/my-session artwork.mp4

# Larger output, faster playback, final-artwork preview, and end hold.
./target/release/timelapse4sai2 export recordings/my-session artwork-high.mp4 \
  --size 1080 --pace 60 --preview-end 2 --hold-end 3
```

Useful export options:

```text
--fps 30                 Output FPS
--pace 15                Playback pace in visual captures per second
--encoder auto|nvenc|x264
--quality draft|balanced|high|archival
--size auto|720|1080|1440|2160|50%
--canvas-mode max|initial
--skip-provisional       Export stable captures only
```

`--size` sets the longest edge in pixels, or a percentage of the logical canvas.
See `./target/release/timelapse4sai2 --help` for all options.

### Desktop GUI

```sh
cargo run --release --features gui --bin timelapse4sai2-gui
```

The GUI lets you select a live canvas, record to a session directory, preview
the artwork, and export video. Configure the export parameters first; pressing
**Export video** opens the save dialog and then runs FFmpeg.

## Build and development

```sh
# Include the GUI and run all tests.
cargo test --all-features --locked

# Build the GUI release binary.
cargo build --release --all-features --locked
```

The CLI-only release build is `cargo build --release --locked`.

### NixOS

Build and run the packaged GUI and CLI from a checkout:

```sh
nix-build
./result/bin/timelapse4sai2-gui
./result/bin/timelapse4sai2 --help
```

The package includes FFmpeg and the GUI runtime library paths. Run the GUI
in your desktop session; no `nix-shell` is needed. Use a recent nixpkgs with
Rust 1.89 or newer.

For a CLI-only package:

```sh
nix-build --arg withGui false
```

To install through a NixOS configuration, point `callPackage` at your checkout:

```nix
environment.systemPackages = [
  (pkgs.callPackage /path/to/timelapse4sai2/default.nix { })
];
```

For development, enter the shell with `nix-shell` or `nix develop --file shell.nix`
and run the Cargo commands above. The shell puts build artifacts under
`target/nix/<toolchain-key>` so a Nix toolchain upgrade gets a fresh Cargo cache.
An explicit `CARGO_TARGET_DIR` or `CARGO_BUILD_TARGET_DIR` overrides this path.

## Recording notes

Sessions use incremental tile blobs rather than full frames. Only changed tiles
are written, and export replays them deterministically. Capture is not an atomic
snapshot while SAI is actively painting, so prefer idle moments for validation.
The storage format and recovery guarantees are documented in
[docs/recording-format.md](docs/recording-format.md).

## Acknowledgements

The following projects and documentation informed the implementation and design:

- [cromachina/art-timelapse](https://github.com/cromachina/art-timelapse) —
  reference for SAI2 memory layout, offsets, and the reverse-engineering approach.
- [Krita documentation](https://docs.krita.org/) — engineering reference for
  timelapse recording, replay, and session/storage design.

## License

This project is licensed under the
[GNU General Public License v3.0 only](LICENSE) (GPL-3.0-only).

## Using the SAI 2 reader in another Rust project

See [sai2-reader](crates/sai2-reader/README.md) for the standalone crate and a
canvas-reading example.
