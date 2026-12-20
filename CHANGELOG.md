# Changelog

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.1.0/),
and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [Unreleased]

Towards 1.0: tests and speed.

### Changed
- Sorting by name and extension is about 40 % faster (natural order
  without allocations); selecting by a mask and quick search compile the
  pattern once instead of for every entry. A directory of 100,000 entries
  is listed about 40 % faster, and so is a change of the panel filter.

### Added
- Property tests (`proptest`) of sorting, masks, quick search and
  selection, snapshot tests (`insta`) of the main screens and dialogs, and
  benchmarks (`criterion`) of a directory of 100,000 entries and of drawing
  a frame.
- Property tests of the editor: random edits against a plain model, undo
  and redo that always lead back to the same text, and files saved and
  read again in every encoding and line ending; and of the viewer's search
  across the edge of the block it reads at a time.
- More file operation tests: names that are not UTF-8, symlink loops,
  moves across file systems cancelled in the middle or with an unreadable
  file, read-only targets and folders that cannot be emptied.

## [0.12.0] – 2026-12-20

Phase 11: packages and installation.

### Added
- An application icon: in the window's title bar and taskbar, in the
  Windows exe files, the Linux menu and the macOS app.
- **Linux packages** built for every release: deb, rpm, Arch and an
  AppImage, with a menu entry (`io.github.clusk.nearmc.desktop`), AppStream
  data and icons. The archive carries them in `share/` too.
- **macOS:** `nearmc.app` in a dmg (signed ad hoc, not notarized).
- **Windows:** `nearmc-desktop.exe` offers to install itself for the user
  (Start menu, Settings → Apps with Uninstall, `Path`), or to update the
  installed copy; `--install` and `--uninstall` on the command line.
- Each release carries ready manifests for winget, the AUR (`nearmc-bin`)
  and a Homebrew tap (formula `nearmc`, cask `nearmc-desktop`) for anyone who
  wants to submit them. The programs are not signed.
- CI builds and tries the packages on every push.

## [0.11.0] – 2026-12-20

Phase 10: the built-in editor and plugins in Rust.

### Added
- **Built-in editor `F4`** (new crate `nearmc-editor`, text on a rope) with
  keys as in FAR's editor: undo and redo, stream blocks (`Shift`+arrows) and
  column blocks (`Alt+Shift`+arrows), copy, cut and paste, indenting blocks
  (`Alt+I`/`Alt+U`), `Ctrl+Y`, `Ctrl+K`, go to a line (`Alt+F8`), insert and
  overwrite mode, auto-indent.
- Search (`F7`, `Shift+F7`, `Alt+F7`; it goes on from the other end) and
  replace (`Ctrl+F7`) in the editor: case, whole words, regular expressions
  with `$1` groups, backwards; one by one or all at once.
- The editor keeps the file's encoding, byte order mark and line endings
  (LF, CRLF, CR). `F8` picks another encoding, `Shift+F2` saves under another
  name, encoding or line endings. Before saving it asks about a file changed
  on disk, characters the encoding cannot express and broken bytes.
- Saving writes a new file beside the old one and replaces it only when it is
  complete (in place for files with several hard links).
- `[editor]` in the config: `tab_size`, `expand_tabs`, `auto_indent`.
- Copying in the terminal version reaches the system clipboard through the
  terminal (OSC 52); the window uses the system clipboard.
- **Plugins in Rust, compiled in** (new crate `nearmc-plugins`): commands in
  the `F11` menu run as background jobs with progress, columns for the panel
  view modes (`columns = "N,GIT,S"`), hooks told about directory changes and
  file operations, which may stop an operation. Each plugin is a cargo
  feature of `nearmc-app`; `F11` → Plugins… turns them on and off
  (`[plugins] disabled` in the config).
- Plugin **checksum**: SHA-256 of the selected files and folders, writing
  `SHA256SUMS`, checking files against such a list.
- Plugin **git**: the `GIT` column with each file's state in git, and
  commands for status, changes and history of the current file.

### Changed
- `F4` opens the built-in editor; the external one (`$VISUAL`, `$EDITOR`) moved
  to `Alt+F4`. File associations for `F4` still apply. `F6` in the viewer,
  `F4` in search results and in the user menu, and `Shift+F4` open the
  built-in editor too.
- Replacements typed in the editor are remembered between runs, like searched
  texts.

## [0.10.0] – 2026-12-20

Phase 9: the GPU-drawn `nearmc-desktop` window.

### Added
- **The `nearmc-desktop` window** for Linux, Windows and macOS (wgpu and winit).
  Panels, dialogs and keys are the same as in the terminal. Box-drawing lines
  are drawn exactly to the cell in any font. Keys are read by physical key,
  so `Ctrl+digit` works on a Czech keyboard too. HiDPI works. Release archives
  contain `nearmc-desktop` alongside `nearmc`.
- **Built-in terminal** (`Ctrl+O`) on top of the persistent shell. Commands
  from the panels run in it, and the panels come back when they finish.
- **PowerShell and cmd** as the persistent shell of the window on Windows.
- **Text selection** with the mouse (a word by double-click, a line by
  triple-click), copying and pasting in the terminal and the command line.
  Programs that want the mouse get the clicks.
- **Shell choice** in `F9` → Shell and in the config as `shell`.
- **Smooth scrolling** of lists and the terminal history (`smooth_scroll`).
- **Key bar labels follow the held modifier** (Alt, Ctrl, Shift).
  They come from the key map, including changes in `[keys]`.
- **Window font** in `F9` → Font and Font size, `Ctrl+=` and `Ctrl+-`,
  in the config as `[font]`.
- On Windows, the location menu shows drives, the home directory is
  `USERPROFILE`, and the window starts in the folder from last time.

### Fixed
- The key bar shows labels from the actual key map, so a key unbound
  in `[keys]` no longer has a label.

## [0.9.0] – 2026-12-20

Phase 8: settings, palettes and their colors, memory between runs, English, key profiles.

### Added
- **English.** `F9` → “Jazyk · Language”: follow the system (`LANG`;
  empty, `C` and `POSIX` mean Czech), Czech, English. The whole interface
  is translated, including help, the viewer, error messages and the
  default user menu. In the config as `language = "auto" | "cs" | "en"`.
- **MC and Dracula palettes**, five in total.
- **Memory between runs** in `~/.config/nearmc/state.toml`: history of
  commands, of both panels' directories and of dialog fields, the active
  panel and the right panel's directory (the left one starts where the shell is).

- **FAR and MC key profiles** (`F9` → Keys, in the config as `keymap`).
  MC: `Ctrl+S` searches, `F8` deletes, two-key `Ctrl+X d/c/s/l/i/q/j/p`,
  `Alt+?` file search, `Alt+O`/`Alt+I` other panel, `Alt+.` hidden files.
- **Editing palette colors** in `F9` → Edit colors…: 44 roles with a swatch
  and a `#rrggbb` code; a change shows and is saved at once, separately for
  each palette (`[colors.dark]`, `[colors.far_blue]`…). “Restore default colors” undoes the changes.
- **Custom keys** in `[keys]`: `"Ctrl+T" = "find"`, `"Ctrl+X d" = "compare"`,
  `"F8" = ""`. Errors in them are shown after startup. The keys in effect are
  listed at the end of the `F1` help and in the `F9` menu hints.

### Changed
- Settings from `F9` are saved right after a choice, not on exit.

## [0.8.0] – 2026-12-20

Phase 7, step two: SFTP.

### Added
- **Panel on an SFTP server.** `Alt+F1`/`Alt+F2` offers servers
  from `~/.ssh/config` (including `Include`) and “New SFTP connection…”
  (`[user@]server[:port][/directory]`). `cd sftp://server/path` works too,
  as do favorite directories on a server. Panel paths have the form
  `sftp://server/path`; `..` at the server root leads back to the disk.
- Login as with `ssh`: keys from ssh-agent, key files (`IdentityFile`,
  otherwise `id_ed25519`, `id_ecdsa`, `id_rsa`; asks for the passphrase of an
  encrypted one), password and keyboard-interactive. Passwords are typed into a
  masked field. `HostName`, `User`, `Port` and `ProxyJump` (even a chain of
  jumps) from the config apply.
- **The server key** is checked against `~/.ssh/known_hosts` (hashed
  entries and `@revoked` too). An unknown key is shown with its SHA256
  fingerprint and written after confirmation; `Enter` alone does not trust it.
  A changed key refuses the connection.
- On a server: **`F5`/`F6` in both directions** and between two servers, whole
  directories, symbolic links, prompts for existing files (including appending),
  times and permissions. An overwritten file is replaced only after the full
  transfer. A move within a server is a rename. **`Shift+F6`**, **`F7`** (also `a/b/c`),
  **`F8`** (permanent, a server has no trash) and **`F3`** (downloads to a temporary
  directory and opens in the viewer). Quick view shows a note instead of the content.
- Connections stay open until the program ends; a dropped one is
  re-established on the next visit. Commands from a panel on a server run in
  the home directory.
- New crate `nearmc-net` (russh with ring, russh-sftp), pure Rust: no `ssh`,
  OpenSSL or CMake.

### Fixed
- `F5`/`F6` on an archive file (e.g. `photos.zip`) extracted it instead of
  copying it, and a move left the original in place. Now an archive is
  copied and moved like any other file (bug from 0.7.0).

## [0.7.0] – 2026-12-20

Phase 7, step one: archives as directories, creating them and adding to them.

### Added
- **Archives as directories:** `Enter` (or `Ctrl+PgDn`) on zip and tar,
  also compressed with gzip, xz, zstd or bzip2 (`.tar.gz`, `.tgz`,
  `.tar.xz`, `.tar.zst`, `.tar.bz2`…, also `.jar` and `.apk`), opens the archive
  as a directory. `..` leads back and the cursor stays on the archive. The listing
  is read in the background only once, nothing is extracted ahead of time, and a
  changed archive is reloaded automatically. `cd` into an archive from the command
  line works too.
- Inside an archive: member sizes, times and permissions, symbolic links
  (also to directories in the archive, which can be opened); directories without
  their own entry get the time of their newest content.
- **`F5` extracts** selected files and directories to the other panel with a
  progress window, pause and prompts for existing files, as with copying.
  An overwritten file is replaced only after full extraction. Times and
  permissions (without setuid), symbolic and hard links are restored from both
  zip and tar.
- **`F3`/`Enter` on a file in an archive** extracts it to a temporary directory
  and opens it in the viewer under its name from the archive. The copies are
  deleted afterwards.
- Commands from a panel in an archive run in the directory containing the archive.
- **`Shift+F1` packs** selected files and directories into an archive next to them.
  The format is recognized from the extension (`.zip`, `.tar.gz`, `.tar.xz`, `.tar.zst`,
  `.tar.bz2`, `.tar`); the dialog suggests a name based on the item and the last
  used extension. An existing archive is added to; for files with the same
  name it asks (overwrite, skip, overwrite older, rename to
  `name (1).txt`).
- **`F5` into a panel showing an archive** adds files straight into the directory
  in the archive. Moving (`F6`) into an archive and other changes inside an archive
  are not possible; nearmc says why.
- Times, permissions and symbolic links are preserved. The archive is written to a
  temporary file next to it and replaces the original only when finished, so neither
  an error nor cancelling damages an existing archive. When adding, zip keeps the
  original compressed data; tar is rewritten. The archives open with `tar`, `unzip`,
  `xz` and `zstd`.

### Fixed
- Tests on Windows expected `/` instead of `\` in relative paths.

### Security
- Member names that would lead outside the target (`..`, absolute paths) are
  skipped. Extraction never goes through a symbolic link that was just
  extracted. Encrypted files in zip are not extracted (no password support yet).
- Archives are read only by Rust code (no C libraries), so it builds the same
  way on Linux, Windows and macOS.

## [0.6.0] – 2026-12-20

Phase 6: file search, directory comparison and the user menu.

### Added
- **`Alt+F7` file search** (new crate `nearmc-find`): masks (also several,
  and with exclusions after `|`), text case-sensitive, whole words,
  as a regular expression or as hex bytes, in the encoding detected per
  file, in all encodings, or in UTF-8, Windows-1250 or UTF-16 LE.
  Size from–to (`10K`, `5M`, `1.5 GB`), modification date from–to (`1.12.2026`,
  `2026-12-01 14:30`, `today`, `yesterday`, `7d`, `12h`), subdirectories, hidden
  files, following links, searching for directories too, and **`.gitignore`**
  (in git repositories). The dialog remembers its options and field history.
- Traversal runs in parallel (the `ignore` crate); content is read in 1MiB blocks
  with overlap, so text across a block boundary is found too. `/proc`, `/sys`
  and `/dev` are skipped unless the search starts in them.
- **The results window** fills in as it goes: path and the matching line with its
  number, the directory being searched, file count, bytes read and time.
  `Enter` goes to the file, `F3` opens the viewer at the match in the right
  encoding (`Shift+F7` finds the next), `F4` the editor, `N` new search, `S` stop.
- **Temporary panel** (`P` in the results): the found files as a panel
  with relative paths. Copying, deleting, selection, quick view and
  directory sizes work in it; `Ctrl+R` and changes on disk refresh the data;
  `..` leads back to the directory.
- **Directory comparison** (`F9`): selects files the other panel lacks,
  and, as chosen, newer ones, ones of a different size or with different content
  (compared in the background with a progress window). Optionally missing
  directories too.
- **User menu `F2`** from `menu.toml` next to the config: hotkeys, submenus,
  file masks, multi-line commands, macros `%f %p %d %n %s` and `%F %P %D
  %N %S` for the other panel, prompts `%{Question:default}`. `F4` in the menu opens
  the file (and creates it with sample entries the first time).
- `F9` offers search, comparison and the user menu.

### Changed
- Form labels have hotkeys that move the cursor to the field after them;
  input fields can sit on a line next to other controls.
- Submenus cascade to the lower right of their parent menu.

## [0.5.0] – 2026-12-20

Phase 5: viewer, quick view, info panel and tree.

### Added
- **Built-in viewer `F3`** (new crate `nearmc-viewer`): files of any size
  are read in cached 64KiB blocks, never whole.
  Files reporting zero size (`/proc`) are loaded into memory.
- Text and **hex mode** (`F4`), word wrap (`F2`), horizontal
  scrolling, tabs, wide characters and combining diacritics. Binary files
  open directly in hex.
- **Encodings** (`F8`): UTF-8, UTF-16 LE/BE, Windows-1250, ISO-8859-2, CP852,
  Windows-1252, ISO-8859-1, ISO-8859-15, Windows-1251, KOI8-R, CP866
  and CP437. **Encoding detection** by BOM, distribution of zeros (UTF-16),
  UTF-8 validity and letter frequency.
- **Search** (`F7`): text or bytes in hex notation, case, whole
  words, backwards. `Shift+F7` and `Alt+F7` next and previous match. The search
  runs in chunks in the background with a progress indicator; `Esc` interrupts it.
- **Go to position** (`F5`, `Alt+F8`): `50%`, `0x1F00`, `1F00h`, `$1F00`
  or decimal.
- **Following a growing file:** when the end is visible, the viewer follows
  new lines like `tail -f`.
- `F6` in the viewer switches to the editor, `F1` shows the viewer help.
- **`Ctrl+Q` quick view** in the other panel: the file under the cursor
  (browsing with arrows, `F2`, `F4`); for a directory, file count and size
  computed in the background.
- **`Ctrl+L` info panel:** mount point, device, file system, disk size
  and free space, memory and swap, directory summary.
- **`Ctrl+T` directory tree:** the file panel next to it follows the selected
  directory, `→`/`←` expand and collapse branches, `Enter` goes to the panel.
  `F5`/`F6` and links target the directory selected in the tree.
- Mouse in the viewer and side panels: the wheel scrolls, a click selects a
  tree row, the function key bar responds to clicks.

### Changed
- `F3` opens files in the built-in viewer. `$PAGER` is on `Alt+F3`
  (file associations for `F3` still apply).

## [0.4.1] – 2026-12-20

Fixes for macOS and Windows: CI tests now run there too.

### Fixed
- macOS: the panel no longer jumps from `/var/…` to `/private/var/…` after the
  first command (the shell gets the path as the panel knows it).
- macOS: a copy without preserved attributes gets its own time. The clone
  (`clonefile`) used to carry over the source's time.
- Windows: the permissions column shows `rw-r--r--`, and `r--r--r--` for
  read-only files, instead of `rwxrwxrwx` for everything.
- CI: tests on Windows and macOS all run to the end even if some fail.

## [0.4.0] – 2026-12-19

Phase 4: file operations.

### Added
- **FAR-style dialogs:** input fields with history (`Ctrl+↓`), check boxes
  (also three-state), radio buttons, buttons, `Tab` between controls,
  highlighted letters as hotkeys.
- **Progress window:** current file and total, counts and sizes, speed,
  remaining time. An operation can be paused (`P`), sent to the background (`N`)
  and cancelled (`Esc`; it waits meanwhile). Fast operations never show the window.
- Background operations are shown on the right of the command line; `F12` brings
  them back. `F10` asks when an operation is running and cleanly interrupts it
  before exiting.
- **Copy and move (`F5`, `F6`)** with a choice of what to do with an existing
  target: ask, overwrite, skip, overwrite older, rename, append.
  The dialog remembers the options; targets have history. A trailing slash on the
  target means “into a directory”.
- **Existing-target prompt** with the sizes and dates of both files and an
  “Apply to all” option. Rename suggests a free name `name (2).ext`.
- **Error dialog:** Retry, Skip, Skip all, Cancel and, depending on the
  situation, a fallback (trash not possible → delete permanently).
- A copy preserves permissions, owner (when possible), times and extended attributes
  (ACL, SELinux). Sparse files stay sparse, hard links within the tree
  stay hard links, symbolic links are copied as links
  (or their content, when checked). On btrfs and XFS a reflink is used,
  on macOS `clonefile`.
- `Shift+F5` copies and `Shift+F6` renames the item under the cursor,
  `Shift+F4` creates a new file in the editor.
- `Alt+F6` link: symbolic, symbolic relative, hard.
- `Ctrl+A` attributes: `rwx` permissions, setuid, setgid, sticky, also for several
  items at once (differing values as `[?]`) and recursively. Only what the user
  touched is changed. On Windows only “read-only”.
- `Alt+Del` overwrites files with zeros and deletes them, names included.
- `F3` on a directory computes its size (and the size of marked directories)
  and shows it in the panel.
- CI also tests on Windows and macOS.

### Changed
- A move within one disk is just a rename. Across disks each file is first
  copied, written to disk, and only then is the source deleted.
  Directories are merged; the source directory disappears only when empty.
- An overwritten file is written next to it under a temporary name and only then
  replaces the original, so an interruption never leaves a half-written target.
- Error messages are in Czech (insufficient permissions, disk full…).

## [0.3.0] – 2026-12-19

Phase 3: command line and shell.

### Added
- **Persistent shell** (bash, zsh) in a pseudoterminal: variables, aliases and `cd`
  survive between commands; your own `~/.bashrc` or `~/.zshrc` is loaded.
- `Ctrl+O` shows the shell along with the output of earlier commands. You can
  work in it; `Ctrl+O` at an empty prompt brings back the panels.
- The directory is synchronized both ways. A command from the panels runs in the
  panel's directory; after `cd` in the shell the panel follows. When the shell
  cannot enter the directory, the command is not run and the reason is shown.
- Interactive programs (`vim`, `less`, `htop`, `ssh`…) run directly
  in the terminal. The panels come back by themselves when the command finishes.
- **File associations** in the config (`[[associations]]`): a custom command for
  `Enter`, `F3` and `F4` by mask, with macros `%f %p %d %n %s %%`.
- **`Alt+F8` searches history as you type** (fuzzy, best matches on top).

### Changed
- A half-typed line in the shell is cleared before a command from the panels, so
  commands do not get glued together.
- Shells other than bash and zsh, and Windows, still run each command separately
  via `$SHELL -c`.
- The license is now [0BSD](LICENSE) instead of “MIT or Apache-2.0”: the code can be
  used for anything with no attribution required. The `LICENSE` file is
  also in the release archives.

## [0.2.0] – 2026-12-19

Phase 2: full-featured panels.

### Added
- 10 view modes `Ctrl+1…0` with columns configurable as in FAR:
  name, size, date and time, modified/created/accessed, permissions, owner,
  group, link count, extension; several name columns side by side.
- Panel filter (`F9`, `Ctrl+I`) with masks and exclusions after `|`.
- Automatic panel refresh on disk changes. On Windows drives in WSL,
  network drives and FUSE, changes are detected by periodic polling. A deleted
  directory is left for the nearest existing parent.
- Favorite directories in `Alt+F1`/`Alt+F2` (`Ins` adds, `Del` removes, `1–9` jumps).
- File colors by masks from the config.
- Icons in two sets: simple (common characters) and Nerd Font.
- Owner and group, creation and last access time.
- README with screenshots and automatic binary releases for Linux,
  Windows and macOS.

### Changed
- Sorting by extension is about five times faster (100,000 files in 44 ms).
- Menus have hotkeys, and search by letter starts from the top.
- In the config, `icons` is now `off`, `simple` or `nerd`; the old `true`/`false`
  loads as before.

## [0.1.0] – 2026-12-19

First working prototype in the terminal.

### Added
- Two panels, brief/medium/full mode, natural sorting, hidden files.
- Lynx-style arrow navigation, quick search `Alt+letter`.
- Selection (`Ins`, `Shift+arrows`, `+ - *` with masks) with totals.
- Background copy and move with progress, new directory, rename,
  delete to trash or permanently.
- Command line with history, `Ctrl+O`, `F3`/`F4` via `$PAGER`/`$EDITOR`.
- Location menu with drives (in WSL `C:`, `D:`…), directory history, mouse.
- Five line styles and three palettes, `F1` help, saving settings.

[Unreleased]: https://github.com/clusk/nearmc/compare/v0.12.0...HEAD
[0.12.0]: https://github.com/clusk/nearmc/compare/v0.11.0...v0.12.0
[0.11.0]: https://github.com/clusk/nearmc/compare/v0.10.0...v0.11.0
[0.10.0]: https://github.com/clusk/nearmc/compare/v0.9.0...v0.10.0
[0.9.0]: https://github.com/clusk/nearmc/compare/v0.8.0...v0.9.0
[0.8.0]: https://github.com/clusk/nearmc/compare/v0.7.0...v0.8.0
[0.7.0]: https://github.com/clusk/nearmc/compare/v0.6.0...v0.7.0
[0.6.0]: https://github.com/clusk/nearmc/compare/v0.5.0...v0.6.0
[0.5.0]: https://github.com/clusk/nearmc/compare/v0.4.1...v0.5.0
[0.4.1]: https://github.com/clusk/nearmc/compare/v0.4.0...v0.4.1
[0.4.0]: https://github.com/clusk/nearmc/compare/v0.3.0...v0.4.0
[0.3.0]: https://github.com/clusk/nearmc/compare/v0.2.0...v0.3.0
[0.2.0]: https://github.com/clusk/nearmc/compare/v0.1.0...v0.2.0
[0.1.0]: https://github.com/clusk/nearmc/releases/tag/v0.1.0
