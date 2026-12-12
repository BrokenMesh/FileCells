# FileCells

Portable disk usage analyzer for Windows — a lightweight alternative to TreeSize Free.
One self-contained `filecells.exe` (~6 MB), no runtime, writes no settings files. Runs portable,
or installs itself into Program Files with one click.

- **Fast parallel scan** of any folder or drive (multi-threaded, symlinks/junctions are not followed).
- **Tree view**: size, % of parent (bar), file and folder counts. Virtualized, so folders with
  hundreds of thousands of entries stay smooth. Resizable down to name + size, can be hidden
  completely (**Tree view** button), **Collapse all** / **Expand all**.
- **Cell view** (treemap): nested squarified cells colored by file type, GPU-rendered.
  Smooth zoom with the mouse wheel down to individual files, pan by dragging.
- Full path, size and percentages of the selected item in the status bar.
- **Show in Explorer**, **Open**, **Copy path** from the status bar or the right-click menu (both views).

## Usage

1. Type a folder path, click **Browse…**, or click one of the drive buttons.
2. Press **Scan** (or Enter in the path field).

You can also pass a folder on the command line or drop a folder onto the exe:
`filecells.exe "D:\Data"`.

| Cell view | |
|---|---|
| Mouse wheel / pinch | Zoom around the cursor |
| Drag (left or middle button) | Pan |
| Click | Select (the tree view follows) |
| Double-click | Zoom into folder (on a file: into its folder) |
| Right-click | Show in Explorer / Open / Copy path / Zoom |
| Breadcrumb buttons | Jump to a parent level |

| Keyboard | |
|---|---|
| ↑ ↓ PgUp PgDn | Move selection in the tree |
| → / ← | Expand / collapse (or go to parent) |
| Enter | Zoom the cell view to the selected item |
| Backspace | Zoom out one level |
| Esc | Reset zoom |

Sizes are logical file sizes (the "Size" column in Explorer), not allocated size on disk.

### Installing (optional)

**Install** in the toolbar copies the running exe to `C:\Program Files\FileCells\FileCells.exe`,
adds a Start Menu shortcut for all users and an entry in *Settings > Apps* (version, size,
uninstall). Windows asks for administrator permission. Running a newer download shows
**Update install**, which replaces the installed copy. The button is hidden in the installed copy.

Uninstall via *Settings > Apps > Installed apps > FileCells*, or `FileCells.exe --uninstall`.

## Why it stays fast

- The scan result is stored as a compact flat array (children contiguous, sorted by size);
  names live in one shared string buffer.
- The treemap layout is computed once per tree (and again in the background only if the view's
  aspect ratio changes). Every cell stores its rect relative to its parent, so zooming never
  recomputes the layout and stays precise at extreme zoom levels.
- Each frame only visits cells that are on screen and at least about one pixel large; everything
  is drawn as a single vertex mesh. Frame cost depends on what is visible, not on the number
  of files.

## Building

Native on Windows (MSVC toolchain, CRT linked statically via `.cargo/config.toml`):

```
cargo build --release
```

Cross-compiling from Linux:

```
rustup target add x86_64-pc-windows-gnu
sudo apt install gcc-mingw-w64-x86-64
cargo build --release --target x86_64-pc-windows-gnu
```

The exe is at `target/<target>/release/filecells.exe`. The GitHub Actions workflow
(`.github/workflows/build.yml`) builds it on every push and uploads it as an artifact.

Requires OpenGL 2.0+ (any GPU driver from the last 15 years).
