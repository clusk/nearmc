# nearmc

A two-panel file manager for the terminal, written in Rust. It looks like
Midnight Commander or FAR Manager and is controlled mostly like FAR: quick
search with **`Alt+letter`**, `Ctrl+1…0` for view modes, `Ins` to select and
FAR's function keys. From Midnight Commander it takes lynx-like arrow
navigation: `→` enters a folder, `←` goes one level up.

There is also **`nearmc-desktop`**, the same panels in a window of their own,
drawn by the GPU, with a built-in terminal.

![nearmc: two panels, modern style, dark palette, simple icons](docs/img/hero.png)

> **Status: early development.** The main target is the terminal on Linux
> (developed in WSL with Windows Terminal). The Windows and macOS builds are
> built and tested in CI but have seen little real use so far. The detailed
> plan is in [PLAN.md](PLAN.md) (in English, like the rest of the repository).
>
> The interface speaks Czech and English: `F9` → *Jazyk · Language*, or
> `language = "en"` in the settings. By default it follows `LANG`. The
> screenshots below show the Czech interface.

## Features

**Panels and navigation**
- Two panels: `Tab` switches, `Ctrl+U` swaps them, `Ctrl+R` rereads.
- Lynx-like arrows. Going back up leaves the cursor on the folder you came
  from.
- **Quick search `Alt+letter`**: a character that would match nothing is
  refused; `↑`/`↓` jump between matches.
- **10 view modes `Ctrl+1…0`**: brief, medium, full, wide, detailed,
  extensions, long names, owners, links and alternative. Columns use the same
  codes as FAR (`N,S,DM,A,O,G`…). In a narrow panel they drop off from the
  right.
- Sorting `Ctrl+F3…F7` by name, extension, time or size. Numbers in names sort
  naturally (`photo2` before `photo10`) and folders always stay on top.
- **Panel filter** with masks; exclusions follow a `|`: `*.rs,*.toml|build.rs`.
- `Ctrl+H` shows or hides hidden files.
- **Panels refresh by themselves** when the folder changes on disk. This also
  works on Windows drives in WSL (`/mnt/c`), on network drives and in FUSE,
  where changes are found by checking regularly. When a folder disappears, the
  panel moves to the nearest existing parent.
- `Alt+F1`/`Alt+F2`: home, root, drives (`C:`, `D:`… in WSL and on Windows)
  and **favorite folders**. `Ins` adds, `Del` removes, `1–9` jump.
- `Alt+F12` folder history, and mouse support.

**Selection and file operations**
- Selection: `Ins`, `Shift+arrows`, `+` and `-` by mask, `*` inverts it. The
  bottom of the panel shows the total of the selection.
- **`F5` copy, `F6` move** with a progress window: the current file and the
  whole, speed and time left. An operation can be paused, sent to the
  background (`F12` brings it back) and cancelled.
- **Existing target:** ask, overwrite, skip, overwrite older, rename to
  `name (2)`, append, each also "for all the rest". On errors: Retry, Skip,
  Skip all or Cancel.
- Copies keep permissions, owner, times, extended attributes, sparse files and
  hard links. On btrfs and XFS they use reflinks, on macOS `clonefile`. A
  cancelled copy leaves no half-written file, and a move deletes the source
  only after the copy is on disk.
- `Shift+F5`/`Shift+F6` copy and rename the item under the cursor,
  `Shift+F4` new file, `F7` new folder (also `a/b/c`), `Alt+F6` symbolic or
  hard link, `Ctrl+A` permissions.
- `F8` to the trash, `Shift+Del` permanently, `Alt+Del` overwrite with zeros
  and delete.
- `F3` on a folder counts its size.
- `F4` opens a file in the built-in editor, `Alt+F4` in `$EDITOR` and
  `Alt+F3` in `$PAGER`. `Enter` opens a file in its default application; in
  WSL, in the Windows one.
- **File associations:** masks like `*.png` or `*.md` can get commands of
  their own for `Enter`, `F3` and `F4` in the settings.

**Viewer**
- **The built-in viewer `F3`** opens even files of several GB at once. It only
  reads the blocks around the screen, never the whole file.
- Text and **hex mode** (`F4`). Binary files open in hex right away. Word wrap
  (`F2`), horizontal scrolling, tabs and wide characters.
- **Encodings, guessed** (`F8`): UTF-8, UTF-16 LE/BE (also without a BOM),
  Windows-1250, ISO-8859-2, CP852, Windows-1252, ISO-8859-1/15,
  Windows-1251, KOI8-R, CP866 and CP437. Czech in the Windows, ISO and DOS
  encodings is recognized by letter frequencies.
- **Search `F7`**: text, or bytes in hex, case-sensitive or not, whole words,
  backwards. `Shift+F7`/`Alt+F7` find the next and previous match. Searching
  runs in chunks in the background, so the screen does not freeze and `Esc`
  stops it. It gets through 2 GB in a fraction of a second.
- **Go to a position** (`F5`, `Alt+F8`): `50%`, `0x1F00`, `1F00h` or bytes.
- **A growing file is followed** like `tail -f` while its end is in view.
  `F6` switches to the editor.

**Plugins**
- **Plugins in Rust, compiled in:** `F11` offers their commands, panel view
  modes take their columns, and they can watch or stop file operations.
  Each is a cargo feature, so a build can leave it out, and `F11` →
  Plugins… turns them on and off.
- **checksum:** SHA-256 of the selected files and folders, writing
  `SHA256SUMS`, checking files against such a list.
- **git:** the `GIT` column with each file's state (`M`, `A`, `?`, `*` for a
  folder with changes inside) and commands for status, changes and history
  of the current file.

**Editor**
- **The built-in editor `F4`** with keys as in FAR's editor. `F6` switches
  between it and the viewer, `Shift+F4` starts a new file.
- **Undo and redo** (`Ctrl+Z`, `Ctrl+Shift+Z`) by words and whole operations.
- **Blocks:** stream blocks with `Shift`+arrows, column blocks with
  `Alt+Shift`+arrows. Copy, cut and paste (`Ctrl+C/X/V`, `Ctrl+Ins`,
  `Shift+Del`, `Shift+Ins`); a copied column block is pasted as a column.
  `Alt+I`/`Alt+U` indent and unindent lines.
- **Search `F7` and replace `Ctrl+F7`**: case, whole words, regular expressions
  with `$1` groups in the replacement, backwards; replace one by one or all
  at once.
- **Encodings and line endings are kept** when saving: UTF-8, UTF-16 (with a
  BOM or without), the Windows, ISO and DOS code pages; LF, CRLF or CR.
  `Shift+F2` saves under another name, encoding or line endings. A file
  changed on disk in the meantime, characters the encoding cannot express and
  broken bytes from loading are asked about before saving.
- Saving writes a new file beside the old one and only then replaces it, so a
  failure never leaves half a file.
- Tabs, wide characters, auto-indent; `Ctrl+Y` deletes a line, `Ctrl+K` to the
  end of the line, `Alt+F8` goes to a line and column.

**Panels beside the files**
- **`Ctrl+Q` quick view**: the other panel shows the file under the cursor
  (for a folder the number of files and their size, counted in the
  background).
- **`Ctrl+L` info panel**: mount, device, file system, free space, memory and a
  summary of the folder.
- **`Ctrl+T` folder tree**: the other panel follows the folder selected in the
  tree, `→`/`←` open and close branches. `F5` copies to the folder selected in
  the tree.

**Find, compare and the user menu**
- **`Alt+F7` find files** (crate `nearmc-find`): masks, text case-sensitive or
  not, whole words, **regular expressions** or bytes in hex, in a chosen
  encoding (automatic, all, UTF-8, Windows-1250, UTF-16). Also size from–to and
  date modified (`1.12.2026`, `today`, `7d`, `12h`), subfolders, hidden files,
  links and **`.gitignore`**.
- It walks on all cores at once, and results come in as they are found,
  together with the matching line. Big files are read in 1 MiB blocks, so
  gigabyte logs are no problem.
- From the results: `Enter` goes to the file, `F3` opens it in the viewer right
  at the match (and `Shift+F7` searches on), `F4` in the editor. **`P` puts the
  results into a temporary panel**, where all operations work (`F5`, `F8`,
  selection…) and `..` leads back to the folder.
- **Compare folders** (`F9`): selects what the other panel lacks and,
  depending on the choice, newer files, files of another size, or files with
  other contents (compared in the background with a progress window).
- **Archives as folders:** `Enter` on a zip or tar (also `.tar.gz`, `.tar.xz`,
  `.tar.zst`, `.tar.bz2`) opens it like a folder, `F5` unpacks the selection
  into the other panel and `F3` shows a file from the archive. **`Shift+F1`
  packs** the selection into a new archive or adds it to an existing one; `F5`
  into a panel showing an archive adds to it.
- **SFTP:** `Alt+F1`/`Alt+F2` offer the servers from `~/.ssh/config` and a new
  connection (`[user@]host[:port]`); `cd sftp://host/path` works too. It logs
  in like `ssh`: ssh-agent, keys (also encrypted ones, asking for the
  passphrase), password; `ProxyJump` through other servers. An unknown host key
  is shown with its fingerprint and written to `~/.ssh/known_hosts`; a changed
  key is refused. On a server `F5`/`F6` work in both directions (whole folders
  too), as do `Shift+F6`, `F7`, `F8` and `F3`. Pure Rust (russh): no `ssh` or
  OpenSSL needed.
- **User menu `F2`** from `menu.toml` next to the settings (`F4` in the menu
  opens it): keys, submenus, masks, macros `%f %p %d %n %s` for the active and
  `%F %P %D %N %S` for the other panel, and questions `%{Question:default}`.

**Command line and shell**
- **A persistent shell** (bash or zsh): one shell runs behind the panels the
  whole time, so variables, aliases, functions and history survive between
  commands. Your `~/.bashrc` or `~/.zshrc` is loaded.
- **`Ctrl+O`** hides the panels and shows the shell, with the output of earlier
  commands. You can work in it as usual; `Ctrl+O` at an empty prompt brings
  the panels back.
- **The folder is kept in sync both ways:** a command from the panels runs in
  the panel's folder, and after a `cd` in the shell the panel follows. When the
  shell cannot enter the panel's folder, the command does not run and nearmc
  says why.
- Interactive programs (`htop`, `vim`, `less`, `ssh`…) run right in the
  terminal. When the command ends, the panels come back by themselves.
- History: `Ctrl+E`/`Ctrl+X`. **`Alt+F8` searches as you type (fuzzy)**:
  `crgts` finds `cargo test --workspace`.
- `Ctrl+Enter` (or `Ctrl+J`) inserts the name under the cursor, `Ctrl+F` the
  full path.
- Other shells (fish, sh…), and the terminal version on Windows, still run each
  command separately through `$SHELL -c`. The window runs PowerShell and cmd
  persistently too.

**Appearance**
- 5 line styles: modern, minimal, bold, edges and FAR classic. With each of
  them, 5 palettes: dark, FAR blue, light, MC and Dracula. All of it switches
  in `F9` and is saved at once. The colors of a palette can be changed one by
  one in `F9` → *Edit colors…* (a sample, `#rrggbb`, visible at once).
- File colors by masks, set in the settings.
- Icons in two sets. *Simple* ones are common characters every font has.
  *Nerd Font* ones need a Nerd Font in the terminal.

## Screenshots

| | |
|---|---|
| ![FAR classic style with the blue palette](docs/img/far.png) | ![Light palette, filter and columns with extension and owner](docs/img/light.png) |
| FAR classic: double lines, blue palette, medium mode with two columns | Light palette, bold lines, filter `[*.md,*.toml…]`, the extensions and owners modes |
| ![Quick search Alt+letter](docs/img/quick-search.png) | ![Copy dialog](docs/img/copy.png) |
| Quick search `Alt+letter`, minimal style without frames | `F5`: copying three selected photos, the choice for existing targets and keeping attributes |
| ![Location menu with favorite folders](docs/img/locations.png) | ![Fuzzy search in the command history](docs/img/history.png) |
| `Alt+F1`: drives and favorite folders with keys 1–9 | `Alt+F8`: command history, `crg` finds both cargo commands |
| ![Persistent shell behind Ctrl+O](docs/img/shell.png) | ![Copy progress window](docs/img/progress.png) |
| `Ctrl+O`: the persistent shell; an alias and a variable from earlier commands still hold, after `cd src` the panel follows the shell | Progress of a big copy: file and whole, speed and time left, pause and background; FAR classic |
| ![Existing target question](docs/img/conflict.png) | ![Built-in viewer with a found word](docs/img/viewer.png) |
| The target exists: sizes and dates of both versions, a choice for all the other files; light palette | `F3`: the built-in viewer with a found word, FAR classic |
| ![Viewer hex mode](docs/img/hex.png) | ![Quick view Ctrl+Q](docs/img/quickview.png) |
| A binary file opens in hex mode | `Ctrl+Q`: quick view of the file under the cursor in the other panel |
| ![Folder tree Ctrl+T](docs/img/tree.png) | ![Info panel Ctrl+L](docs/img/info.png) |
| `Ctrl+T`: folder tree; the file panel follows the selected folder | `Ctrl+L`: disk, free space, memory and a summary of the folder |
| ![Alt+F7 results with the found lines](docs/img/find.png) | ![Search results in a temporary panel](docs/img/find-panel.png) |
| `Alt+F7`: searching for "TODO", the found lines with numbers, and progress | Search results as a temporary panel with relative paths |
| ![Folder comparison with the differences selected](docs/img/compare.png) | ![User menu F2 with submenus](docs/img/usermenu.png) |
| Folder comparison: selected are the files the other panel lacks or has older | `F2`: the user menu with submenus and keys |
| ![Panel inside a tar.gz archive](docs/img/archive.png) | ![Pack dialog](docs/img/pack.png) |
| A `.tar.gz` archive open as a folder, files selected for unpacking with `F5` | `Shift+F1`: packing five photos, the format by the extension; FAR blue palette |
| ![Unknown host key question](docs/img/sftp-hostkey.png) | ![Uploading a file over SFTP](docs/img/sftp.png) |
| First connection to a server from `~/.ssh/config`: the key fingerprint, `Enter` alone does not trust it | The left panel on a server, `F5` from the local panel uploads a file |

## Installation

### Prebuilt binaries

The [Releases](https://github.com/clusk/nearmc/releases) page has archives for
every version. Since 0.10.0 each archive holds `nearmc` for the terminal and
`nearmc-desktop`, the window:

| File | For |
|---|---|
| `nearmc-vX.Y.Z-x86_64-unknown-linux-musl.tar.gz` | Linux x86_64. `nearmc` is linked statically and runs on any distribution and in WSL. `nearmc-desktop` needs glibc 2.35 or newer (Ubuntu 22.04, Debian 12) and graphics through Vulkan or OpenGL |
| `nearmc-vX.Y.Z-x86_64-pc-windows-msvc.zip` | Windows x86_64. `nearmc-desktop.exe` starts with a double click, without a console |
| `nearmc-vX.Y.Z-universal-apple-darwin.tar.gz` | macOS, Apple Silicon and Intel (not tried yet) |
| `SHA256SUMS` | checksums |

```sh
tar xzf nearmc-v*-x86_64-unknown-linux-musl.tar.gz
cd nearmc-v*-x86_64-unknown-linux-musl
install -m 755 nearmc nearmc-desktop ~/.local/bin/
cp -r share ~/.local/                         # menu entry and icon of the window
```

Since 0.12.0 there are also packages:

| File | For |
|---|---|
| `nearmc_X.Y.Z-1_amd64.deb` | Debian, Ubuntu (`sudo apt install ./nearmc_*.deb`) |
| `nearmc-X.Y.Z-1.x86_64.rpm` | Fedora, openSUSE (`sudo dnf install ./nearmc-*.rpm`) |
| `nearmc-X.Y.Z-1-x86_64.pkg.tar.zst` | Arch (`sudo pacman -U nearmc-*.pkg.tar.zst`) |
| `nearmc-vX.Y.Z-x86_64.AppImage` | any Linux with glibc 2.35+: `chmod +x` and run |
| `nearmc-vX.Y.Z-universal-apple-darwin.dmg` | macOS: drag `nearmc.app` to Applications |
| `package-manifests-vX.Y.Z.tar.gz` | ready manifests for winget, the AUR (`nearmc-bin`) and a Homebrew tap, for anyone who wants to submit them (nearmc itself is not in those repositories) |

**Windows:** `nearmc-desktop.exe` started from the unpacked zip offers to
install itself for the current user: into `%LOCALAPPDATA%\Programs\nearmc`
with `nearmc.exe`, the Start menu, Settings → Apps (with Uninstall) and the
user's `Path`, so `nearmc` works in a new terminal. A newer download offers
to update the installed copy. `nearmc-desktop.exe --install` does the same
without asking.

The programs are **not signed**, so the systems ask once:

- **Windows:** SmartScreen says "Windows protected your PC": More info →
  Run anyway.
- **macOS:** the first start of `nearmc.app` is refused; then System
  Settings → Privacy & Security → Open Anyway (or
  `xattr -dr com.apple.quarantine /Applications/nearmc.app`). The programs
  from the `.tar.gz` archive need the same `xattr -d com.apple.quarantine`.

### From source

You need Rust 1.100 or newer (`rustup update`).

```sh
cargo build --release                        # binaries in target/release/
cargo install --path crates/nearmc-tui       # or straight into ~/.cargo/bin
cargo install --path crates/nearmc-desktop   # the window
```

## Running

```sh
nearmc [left folder] [right folder]
nearmc --keys    # shows which keys the terminal sends
nearmc --version
```

All the keys are listed in the help under `F1`.

### The window (nearmc-desktop)

```sh
nearmc-desktop [left folder] [right folder]
```

The same panels and keys in a window of their own, drawn by the GPU (Vulkan,
Metal, DirectX 12, or OpenGL). Without arguments it starts where you left off
last time, otherwise in your home folder.

- `Ctrl+O` shows the built-in terminal. Commands from the command line run
  there, in one persistent shell: bash or zsh, on Windows PowerShell or cmd
  (`F9` → *Shell*).
- Text in the terminal is selected with the mouse and copied with
  `Ctrl+Shift+C`, or `Ctrl+C` while something is selected. Paste with
  `Ctrl+Shift+V`, `Shift+Ins` or the right mouse button.
- Holding `Alt`, `Ctrl` or `Shift` switches the labels of the key bar (as in
  FAR).
- `Ctrl+=` and `Ctrl+-` (or `Ctrl` with the wheel) change the font size. The
  font is chosen in `F9` → *Font*.

### Notes on Windows Terminal

- Without the enhanced keyboard protocol some shortcuts cannot be told apart
  from plain keys: `Ctrl+1`, `Ctrl+3`, `Ctrl+8`, `Ctrl+9` and `Ctrl+0` send
  digits or Esc, and `Ctrl+I` is the same as `Tab`. View modes and the filter
  are therefore also in the `F9` menu (in the view mode menu a digit is
  enough).
- Windows Terminal takes `Alt+Enter` for full screen.
- Nerd Font icons need a Nerd Font **installed in Windows** and set in the
  Windows Terminal profile (for example *CaskaydiaMono Nerd Font Mono*).
  Installing the font in WSL does not help. Simple icons work without
  installing anything.

## Settings

Settings are saved in `~/.config/nearmc/config.toml`. It holds everything that
can be changed in `F9`, and also:

```toml
language = "auto"                     # auto (from LANG) | cs | en
keymap = "far"                        # far | mc (Midnight Commander's keys)
smooth_scroll = true                  # the window slides lists smoothly
shell = ""                            # empty = $SHELL, on Windows PowerShell; else bash | zsh | pwsh | cmd | a path
icons = "simple"                      # off | simple | nerd
favorites = ["/home/user/projects", "/mnt/c/Users"]

[font]                                # the window only (nearmc-desktop); F9 → Font, Ctrl+= / Ctrl+-
family = "JetBrains Mono"             # without family the first of Cascadia Mono, Consolas, Menlo…
size = 14                             # points, times the display scale
line_height = 1.25

[editor]                              # the built-in editor (F4)
tab_size = 8
expand_tabs = false                   # Tab inserts spaces
auto_indent = true                    # a new line keeps the indentation

[plugins]
disabled = ["git"]                    # plugins turned off (F11 → Plugins…)

[[views]]                             # 10 modes, in the order Ctrl+1 … Ctrl+0
name = "Full"
columns = "N,S,D,T"                   # N name, S size, D date, T time,
widths = "0,8,8,5"                    # DM/DC/DA modified/created/accessed,
                                      # A permissions, O owner, G group,
                                      # LN link count, X extension, plugin
                                      # columns (GIT); 0 = flexible, an empty
                                      # width = the column's own

[[highlight]]                         # the first matching rule wins
masks = "*.rs,*.toml"
color = "#f0a050"                     # or a palette role: archive, media, doc, code…

[[associations]]                      # Enter, F3 and F4 by mask
masks = "*.png,*.jpg,*.webp"
open = "feh %f"                       # %f name, %p full path, %d folder,
view = "chafa %p"                     # %n name without extension, %s the
                                      # selected files, %% a %
[[associations]]
masks = "*.md"
view = "glow -p %f"                   # what a rule lacks, the next rule gives
edit = "code %f"                      # or the default behavior

[colors.dark]                         # custom palette colors (F9 → Edit colors…)
dir = "#ffcc00"                       # roles: dir, exec, archive, cursor_bg,
panel_bg = "#101418"                  # dialog_bg… (the list is in F9)

[keys]                                # changes to the key profile
"Ctrl+T" = "find"                     # key → action
"Ctrl+X d" = "compare"                # two keys in a row
"Shift+F8" = ""                       # the key does nothing
```

The panel keys come in two profiles, switched in `F9` → *Keys*. *FAR*:
`Alt+letter` searches, `F8` moves to the trash. *MC*: `Ctrl+S` searches, `F8`
deletes permanently, `Ctrl+X` starts two-key commands (`Ctrl+X d` compare,
`Ctrl+X c` attributes, `Ctrl+X s` link), `Alt+O`/`Alt+I` send the other panel
to the folder under the cursor or to the same folder. The keys in effect right
now, including the changes from `[keys]`, are at the end of the `F1` help
together with the action names for the settings.

The `F2` user menu lives in `~/.config/nearmc/menu.toml`. When the file is
missing, `F4` in the menu creates it with sample items:

```toml
[[item]]
key = "a"
label = "Pack selected into an archive"
command = "tar czvf %{Archive name:archive.tar.gz} %s"

[[item]]
key = "x"
label = "Unpack ZIP archive"
masks = "*.zip"                       # only when the file under the cursor matches
command = "unzip %f"

[[item]]
key = "g"
label = "Git"                         # a submenu
[[item.items]]
key = "s"
label = "Status"
command = ["git status", "git stash list"]   # the lines run one after another
```

## Roadmap

- [x] **Phase 1:** skeleton, two panels, quick search, basic operations (v0.1.0)
- [x] **Phase 2:** full panels: view modes, filter, watching for changes,
      favorites, highlighting, icons (v0.2.0)
- [x] **Phase 3:** command line and shell: a persistent shell behind `Ctrl+O`,
      folder sync between the shell and the panel, interactive programs,
      fuzzy history, file associations (v0.3.0)
- [x] **Phase 4:** file operations in full: conflict and error dialogs
      ("for all the rest"), keeping owner, times and xattrs, sparse files,
      fast copies (reflink), pause, background, links, attributes (v0.4.0)
- [x] **Phase 5:** built-in viewer (text, hex, encodings, search, big and
      growing files), quick view, info panel, tree (v0.5.0)
- [x] **Phase 6:** find files `Alt+F7` with a temporary panel, compare
      folders, user menu `F2` (v0.6.0)
- [x] **Phase 7:** archives as folders: browsing, unpacking, creating and
      adding (v0.7.0); SFTP with ~/.ssh/config, the agent, keys and ProxyJump
      (v0.8.0)
- [x] **Phase 8:** settings in `F9`, more palettes, Czech and English, key
      profiles (v0.9.0)
- [x] **Phase 9:** the GPU window `nearmc-desktop` for Linux, Windows and macOS
      with a built-in terminal, text selection, shell choice, smooth scrolling
      and font settings (v0.10.0)
- [x] **Phase 10:** built-in editor and plugins in Rust (v0.11.0; later perhaps
      WASM plugins and syntax highlighting)
- [x] **Phase 11:** packages: deb, rpm, Arch, AppImage, macOS dmg, Windows
      self-install, manifests for winget, AUR and Homebrew (v0.12.0)

## Versions and releases

Versions follow [semantic versioning](https://semver.org/) with tags
`vX.Y.Z`. Until 1.0, every finished phase raises the minor version (`0.3.0`)
and bug fixes the patch version (`0.3.1`). Changes are listed in
[CHANGELOG.md](CHANGELOG.md).

Releasing a new version:

1. Raise `version` in `Cargo.toml` and add a section to `CHANGELOG.md`.
2. Commit, then `git tag -a vX.Y.Z -m "nearmc vX.Y.Z"` and `git push --follow-tags`.
3. GitHub Actions ([release.yml](.github/workflows/release.yml)) builds the
   binaries for Linux, Windows and macOS and publishes a release with the
   notes from the changelog. When the tag does not match the version in
   `Cargo.toml`, no release is made.

## Development

```sh
cargo test --workspace
cargo clippy --workspace --all-targets
cargo fmt --all
cargo bench -p nearmc-core -p nearmc-vfs -p nearmc-app   # 100,000 entries, one frame
```

Beside the unit tests there are property tests (`proptest`) of sorting,
masks, quick search and selection, of editing, undo and saving in the
editor, and of the viewer's search, snapshot tests of the main screens and
dialogs (`insta`, Linux; after an intended change of the drawing:
`INSTA_UPDATE=always cargo test -p nearmc-app snapshots` and check the diff)
and file operations tested on a real file system: names that are not
UTF-8, symlink loops, missing permissions, cancelling in the middle.
What only a person can check (terminals, windows, keyboards, installing)
is in [docs/manual-tests.md](docs/manual-tests.md).

| Crate | Contents |
|---|---|
| `nearmc-core` | panel model, sorting, masks, view modes; no I/O |
| `nearmc-vfs` | file systems, archives, SFTP, file operations, watching for changes |
| `nearmc-net` | SSH and SFTP: ssh_config, known_hosts, agent, keys, ProxyJump; a blocking interface |
| `nearmc-ui` | drawing into a buffer, themes, dialogs |
| `nearmc-viewer` | the viewer: reading in blocks, encodings, search, hex |
| `nearmc-editor` | the editor: text on a rope (`ropey`), undo, blocks, search and replace, encodings and line endings |
| `nearmc-plugins` | the plugin interface: commands, panel columns, hooks; the registry |
| `plugins/checksum` | plugin: SHA-256, `SHA256SUMS` |
| `plugins/git` | plugin: the `GIT` column and git commands |
| `nearmc-find` | finding files: parallel walk, `.gitignore`, contents, regex |
| `nearmc-app` | the application logic, independent of the frontend |
| `nearmc-shell` | the persistent shell in a pseudoterminal, prompt hooks for bash, zsh, PowerShell and cmd |
| `nearmc-tui` | the terminal frontend (crossterm) |
| `nearmc-desktop` | the window frontend (wgpu, winit, cosmic-text) with a built-in terminal (alacritty_terminal) |

The code uses no `unsafe`, and clippy runs in a strict mode (`unwrap` and
`expect` are forbidden outside tests). The inspiration comes from FAR Manager 3
and Midnight Commander; no code is taken from them.

## License

[0BSD](LICENSE) (Zero-Clause BSD): you may use, change and share the code for
any purpose, commercial too, with no need to credit the author or keep the
license.
