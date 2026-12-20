# nearmc: development plan

A two-panel file manager in the style of **FAR Manager 3** (with elements of Midnight Commander), written in **Rust**. It will run on **Linux, Windows and macOS** as a native application and render through the **GPU** (wgpu). The renderer is inspired by the uwterm project.

> Status: phases 1–11 done (v0.12.0) for both the terminal version and the GPU window: the built-in editor and plugins in Rust (step 1); syntax highlighting and WASM plugins remain optional. Phase 11 (packages) done in v0.12.0: unsigned, from GitHub Releases only. Now: stabilization towards v1.0 (the tests of section 9, speed). Details in the “Status” sections below.

---

## 1. Goals and principles

- **Look:** the FAR layout (two panels with columns, command line and F1–F10 bar at the bottom, menu on F9 at the top), but with **modern rendering**: thin lines, rounded corners, file type icons, dialog shadows (see section 5). Classic FAR with double lines `╔═╗║` and blue stays as an optional theme.
- **Controls follow FAR 3.** From MC we take only **lynx-like movement**: `→` enters a directory, `←` goes up a level when the command line is empty. Can be turned off.
- **Quick search with `Alt+letter`** as in FAR is a core feature, not an add-on.
- **Platforms:**
  - Linux, Windows and macOS as a native GPU window;
  - later also a terminal frontend.
  
  There will be no web version (WASM).
- **Speed:** instant response even in a directory with 100,000+ files. The UI never blocks and redraws only on events.
- **Inspiration, not copying:**
  - from **FAR 3** (FarGroup/FarManager, BSD-3) we take behavior and UX, **no code is taken over**;
  - far2l is not used;
  - from MC only the concept of lynx-like movement.
- **nearmc is a standalone project.** It has nothing to do with uwterm and shares no crate or dependency with it. From uwterm (MIT/Apache, our project) we only take inspiration and copy what is useful (renderer, terminal, SSH/SFTP). The copied code then lives and evolves only in nearmc.
- **License:** 0BSD (as permissive as possible: use for anything without having to credit the author).

---

## 2. Sources of inspiration

### FAR Manager 3
- **Help** (`FarEng.hlf`, Czech version) and the language files serve as the best specification of behavior and keys.
- **Sources in `far/`:**
  - file list and panels (filelist, panel);
  - quick search;
  - copying and deleting;
  - file highlighting (highlight);
  - KeyBar, dialogs;
  - viewer, editor;
  - file search, filters;
  - command line and history.
- **Behavior to study:**
  - how the cursor is kept after a refresh and after returning to the parent;
  - how long names are shortened (`}`);
  - view modes `Ctrl+1…0` and column definitions;
  - how the copy and conflict dialogs behave.

### Midnight Commander
- Lynx-like movement with arrows.
- The subshell concept (directory synchronization between shell and panel).

### uwterm (`C:\Users\clusk\Desktop\uwterm`)

Only inspiration and a source of code to copy, no link between the projects.

| Crate | What it does | What to copy from it and adapt |
|---|---|---|
| `uwterm-renderer` | wgpu grid renderer: glyph atlas (cosmic-text/swash + etagere), instanced quads (background, glyph, decoration), upload of changed rows only, correct sRGB, headless pixel tests, transition shaders | **The base of `nearmc-render`.** After copying, detach it from `ScreenSnapshot` (alacritty) and connect it to a generic cell grid (ratatui Buffer) |
| `font.rs` | shared FontSystem, cell metrics, bold fallback fix for variable fonts | Take over and add fallback fonts for Linux and macOS and a bundled font |
| `uwterm-terminal` | alacritty_terminal + portable-pty (ConPTY and unix PTY), snapshots with dirty rows, key encoding | **Built-in terminal for `Ctrl+O`** and a persistent shell |
| `uwterm-net` | russh (ring backend, no CMake on Windows), `SftpClient`, `TransferQueue`, ssh_config, known_hosts, ProxyJump | **SFTP VFS** |
| `uwterm-autocomplete` | nucleo fuzzy | Command and directory history, filtering in menus |
| `install.rs`, `instance.rs` | self-install on Windows, single instance | Distribution on Windows |
| Engineering | edition 2024, `unsafe_code = forbid`, `unwrap/expect = deny`, clippy pedantic, criterion, headless GPU tests, thin LTO | Same settings |

**iced will not be used.** The nearmc UI is entirely a character grid, so `winit` + `wgpu` directly are enough: fewer dependencies, full control over the keyboard, no tie to the wgpu version iced would force.

**No shared crate.** The renderer and other parts are copied into nearmc once and evolve only here from then on.

---

## 3. Technology

| Area | Crate | Platforms |
|---|---|---|
| Window and input | `winit` | Linux (X11/Wayland), Windows, macOS |
| GPU | `wgpu` (Vulkan / DX12 / Metal) | everywhere |
| Fonts | `cosmic-text`, `swash`, `etagere` (atlas) | everywhere |
| File type icons | bundled icon font (e.g. Nerd Fonts Symbols, MIT/OFL) | everywhere |
| Widgets and layout | `ratatui-core`, `ratatui-widgets` | everywhere |
| Terminal frontend | `crossterm` (+ kitty keyboard protocol) | everywhere |
| Async | `tokio` | everywhere |
| Channels, locks | `flume`, `parking_lot` | |
| Change watching | `notify` | everywhere |
| System calls | `rustix` (unix), `windows` (Win32) | per OS |
| uid/gid to names | `uzers` | unix |
| Masks | `globset` / `wildmatch` | everywhere |
| Sorting | `natord` | everywhere |
| Character width | `unicode-width`, `unicode-segmentation` | everywhere |
| Encodings (file viewer) | own tables of single-byte encodings (`encoding_rs` has neither CP852 nor CP437) | everywhere |
| Large files | block reads with an LRU cache (`memmap2` would need `unsafe`) | everywhere |
| Byte search | `memchr` | everywhere |
| File search | `ignore` (parallel walk, `.gitignore`), `regex` (byte regular expressions) | everywhere |
| Free disk space | `fs4` (statvfs / GetDiskFreeSpaceEx) | everywhere |
| Trash | `trash` | everywhere |
| Terminal | `alacritty_terminal`, `portable-pty` (code copied from uwterm) | everywhere |
| SSH/SFTP | `russh`, `russh-sftp` (code copied from uwterm-net) | everywhere |
| Archives | `zip`, `tar`, `flate2`, `liblzma`, `zstd`, `bzip2`, `sevenz-rust2` (prefer crates that build on Windows and macOS without CMake) | everywhere |
| Fuzzy | `nucleo` | everywhere |
| Editor | `ropey` | everywhere |
| Configuration | `serde` + `toml`, `directories` (XDG / AppData / Library) | everywhere |
| Plugins | WASM modules (`wasmtime`, component model / WIT) | everywhere |
| Logging | `tracing` + `tracing-appender` (to a file) | |
| Clipboard | `arboard` | everywhere |
| Tests | `insta`, `tempfile`, `proptest`, `criterion` | |

---

## 4. Architecture

The core and the UI do not depend on the frontend. The frontend (GPU window or terminal) supplies only **input and rendering**.

```
nearmc/
├── Cargo.toml              (workspace, shared lints and profiles)
├── crates/
│   ├── nearmc-core         model (Entry, Panel), sorting, selection, quick search,
│   │                       filters, operation planning
│   ├── nearmc-vfs          trait Vfs (synchronous, called from worker threads) + providers:
│   │                         local   (local disk, platform parts via cfg)
│   │                         sftp    (code copied from uwterm-net)
│   │                         archive (zip, tar, 7z…)
│   │                         memory  (tests)
│   ├── nearmc-ui           widgets on top of ratatui: Panel, Dialog, Menu, KeyBar, CmdLine,
│   │                       Editor → draw into a ratatui Buffer
│   ├── nearmc-viewer       viewer: block source, encodings and their detection,
│   │                       search (hex too), text and hex layout, drawing
│   ├── nearmc-find         file search: criteria, parallel walk, content in blocks
│   ├── nearmc-app          App state, Action, keymap, update loop, job engine
│   ├── nearmc-config       config, keymap profiles, themes, history
│   ├── nearmc-render       wgpu grid renderer (code copied from uwterm), fonts,
│   │                       vector frames, icons
│   ├── nearmc-term         built-in terminal (alacritty_terminal + portable-pty)
│   ├── nearmc-plugins      plugin traits (commands, VFS, columns, hooks); WASM host later
│   ├── nearmc-desktop      bin: winit + wgpu; Linux / Windows / macOS
│   └── nearmc-tui          bin: terminal frontend (crossterm)
├── assets/fonts/           bundled monospace font (OFL) and icon font
└── docs/keymap.md
```

### Data flow (Elm / TEA)

```
Input (winit / crossterm) ─┐
FS changes (notify) ───────┼─► Event ─► Keymap ─► Action ─► App::update(state)
Job progress ──────────────┤                                        │
PTY output ────────────────┘                     render(state) ─► ratatui Buffer
                                                                    │
                                          GPU renderer (desktop) or crossterm (tui)
```

### Key rules

- **The `Action` enum** holds actions such as `CursorDown`, `EnterDir`, `QuickSearchStart(char)`, `Copy`, `SortBy(Name)`… Keys map to actions through a table (`keymap.toml`), so anything can be remapped and there can be several profiles.
- **Modal layers (a stack):** panels → command line → quick search → dialog → menu. The top layer gets an event first.
- **Panel state:**
  - `vfs_path`, `entries`, `cursor`, `scroll_top`, `selection: BitVec`, `sort`, `view_mode`, `filter`, `history`;
  - after a refresh the **cursor is kept by name**;
  - when returning to the parent, the cursor lands on the directory we came from.
- **File names are `OsString`.** On Linux they need not be UTF-8. They are displayed lossily with escaping; operations work with the original bytes.
- **Every VFS provider reports its capabilities** (permissions and owners, symlinks, trash, execution and shell, change watching, fast copy). The UI turns features on and off accordingly, so one code path serves the local disk, SFTP and archives.
- **Never I/O on the UI thread.** Directory loading, operations and search run in worker threads and send results over a channel (with a sequence number; older results are dropped). `Vfs` is a **synchronous** trait: simpler code, no async in the core. The SFTP provider keeps its own tokio runtime inside and blocks the calls in its worker.
- **Event-driven redraws** (`ControlFlow::Wait`), 0 % CPU and GPU when idle.
- **The terminal frontend** restores the terminal on panic and on Ctrl+C (panic hook, RAII guard).

---

## 5. Visual style and GPU renderer

### Principle: frames by meaning, not by characters
The UI layer does not assemble frames from `═║╔` characters. It describes them by **meaning**, and the theme decides how they are drawn. The meanings are:
- panel frame, column separator, status line separator;
- dialog frame, shadow;
- cursor row, selected item.

The layout stays in the cell grid, so keyboard, mouse and columns work the same. Only the drawing changes:
- **The GPU frontend** draws frames as **vector primitives in a shader**:
  - lines exactly 1 physical pixel wide (or 1.5 / 2 px);
  - antialiased rounded corners (SDF);
  - semi-transparent shadows under dialogs;
  - a rounded highlighted cursor row.
  
  A line can run through the middle of a cell or along its edge, so a frame need not take up a whole cell.
- **The TUI frontend** maps the same to Unicode characters according to the theme.

### Line styles (part of the theme)

| Style | Characters (TUI) | GPU | Impression |
|---|---|---|---|
| **Modern (recommended default)** | thin lines `─│`, rounded corners `╭╮╰╯` | 1px lines, rounded corners, dialog shadows, no vertical column separators (just spaces and subtle row striping) | like today's TUIs (lazygit, btop, helix) and modern editors |
| Minimalist | no frames, only the panel and status line separators | panels as subtly distinct areas instead of lines | cleanest |
| Bold | `━┃┏┓┗┛` | 2px lines | striking, high contrast |
| Edge | eighth blocks `▔▁▏▕` (thin frame on the cell edge) | 1px line on the cell edge | the frame takes no space |
| FAR classic | `═║╔╗╚╝╟─` + blue palette | double 1px lines | faithful FAR look |

### Other modern elements
- **File type icons** from the bundled icon font (Nerd Fonts Symbols): folder, image, archive, code by extension. We bundle the font ourselves, so icons work everywhere. In the TUI only when the terminal supports them.
- **Selected files:** instead of yellow text (FAR) an accent bar `▌` on the left or `✓` + color. Yellow in the FAR classic style.
- **KeyBar:** instead of `1Help 2UserMn`, key “caps” (rounded rectangles) with a label. Inverse colors in the TUI.
- **Thin scrollbar** on the panel edge (`▐` in the TUI).
- **Active panel** distinguished by the accent color of its frame and title.
- **Color palettes** independent of the line style: dark modern (default), light, FAR blue, MC, Dracula.

### Renderer (code copied from uwterm and adapted)
- **From `uwterm-renderer`:** glyph atlas, instanced quads, upload of changed rows only, sRGB.
- **A new layer of vector primitives** (lines, rounded rectangles, shadows) via SDF in the fragment shader, drawn between the background and the glyphs.
- **Procedural drawing of box-drawing characters** (`U+2500–257F`, blocks `U+2580–259F`, shading `░▒▓`) as rectangles, not from the font. Applies to the FAR classic and bold styles and to file contents in the viewer. Without it there would be gaps between cells.
- **A bundled font** under the OFL license (e.g. JetBrains Mono) and an icon font as defaults. System fonts optional.
- **Window and DPI:** number of columns and rows from the window size, zoom with `Ctrl+wheel`, HiDPI and monitors with different DPI.
- **Pixel-precise mouse:**
  - click selects an item, double click enters it;
  - right button selects (marks) an item (as in FAR);
  - the wheel scrolls;
  - a click on the KeyBar or menu performs the action;
  - drag & drop between panels and dragging files from the OS into the window.
- **Animations** (smooth scrolling, cursor movement, dialog opening, inspired by the uwterm transitions), subtle and switchable off.
- **Headless pixel tests** including frames and all styles.

---

## 6. Platform differences

| | Linux | Windows | macOS |
|---|---|---|---|
| `Alt+F1/F2` (“drives”) | mount points (`/proc/self/mountinfo`), `/run/media`, home, `/`, bookmarks, SFTP | **drives C:, D:…**, network shares, **WSL distributions** (`\\wsl.localhost`), bookmarks, SFTP | `/Volumes`, home, bookmarks, SFTP |
| Attributes (`Ctrl+A`) | rwx, owner/group, xattr, times | R/H/S/A, times | rwx, xattr, quarantine |
| Hidden files | dot | H attribute | dot + `hidden` flag |
| Fast copy | reflink (`FICLONE`), `copy_file_range` | `CopyFileEx` | `clonefile` (APFS) |
| Trash | freedesktop Trash | Recycle Bin | Finder |
| Open file | `xdg-open` | `ShellExecute` | `open` |
| Shell and PTY | bash/zsh/fish, unix PTY | pwsh/cmd/WSL, ConPTY | zsh, unix PTY |
| Paths | names need not be UTF-8 | `\\?\` prefix, UTF-16 | NFD normalization |

---

## 7. Keyboard

### Platform notes

- **The GPU window (winit)** gets complete events:
  - `Alt+letter`, `Ctrl+1…0`, `Ctrl+Enter`, `Ctrl+[`;
  - numpad `+ - *` separately (`KeyLocation::Numpad`);
  - **a press of a modifier alone**, so the KeyBar switches labels while Alt, Ctrl or Shift is held, as in FAR.
- **Czech keyboard:**
  - `Ctrl+1…0` and `Ctrl+Shift+0…9` are mapped by **physical key** (`KeyCode::Digit1`), because the top row types `ěščřžýáíé`;
  - `Alt+letter` for quick search takes the **character** (`key_without_modifiers`), so that `Alt+č` works too.
- **macOS:**
  - Option as Alt produces special characters, hence `key_without_modifiers`;
  - F keys require Fn (warn on first start);
  - `Cmd+C/V` for the clipboard;
  - `Ctrl+arrows` are taken by Mission Control.
- **Collisions with the desktop environment:** some DEs take `Ctrl+F1…F12` or `Alt+F1` (workspace switching, menus). Warn about them and offer alternatives.
- **Terminal frontend** (legacy terminals do not pass everything; verified in the prototype):
  - `Alt+letter` arrives as ESC + letter (crossterm recognizes it);
  - `Ctrl+1`, `Ctrl+9`, `Ctrl+0` arrive as digits, `Ctrl+3` as ESC, `Ctrl+8` as Backspace: **they cannot be told apart**, so the view modes are also in the F9 menu (hotkeys 1–0);
  - `Ctrl+2` arrives as `Ctrl+Space` (the frontend maps it back), `Ctrl+6` and `Ctrl+7` get through;
  - `Ctrl+4` and `Ctrl+5` are the same on the wire as `Ctrl+\` and `Ctrl+]` and are treated as such;
  - `Ctrl+I` is Tab: so the panel filter is also in the F9 menu;
  - `Ctrl+Enter` cannot be told from Enter: fallback `Ctrl+J`;
  - numpad `+ - *` cannot be distinguished: they work only with an empty command line;
  - solution: kitty keyboard protocol when available (`supports_keyboard_enhancement()`), otherwise a fallback mapping; warn about menu accelerators in gnome-terminal and `escape-time` in tmux.
- **Windows Terminal (development in WSL):**
  - `Alt+Enter` toggles full screen (the terminal does not pass it to the application);
  - on the Czech keyboard `Ctrl+Alt` is the same as AltGr, so do not use `Ctrl+Alt+…` shortcuts;
  - `Ctrl` with the Czech characters of the top row is mapped to digits (`+ěščřžýáíé` → 1…0).
- **Profiles:** `keymap.{linux,windows,macos,tui}.toml` + **key diagnostics**: `nearmc --keys` prints what the terminal sent and how the frontend translated it (done in the prototype).

### Default keys (FAR profile)

**Navigation**

| Key | Action |
|---|---|
| `↑↓ PgUp PgDn Home End` | cursor movement |
| `Enter` | enter a directory or run a file (an executable runs, anything else opens by association) |
| `→` / `←` | lynx-like: in / up a level (with an empty cmdline) |
| `Ctrl+PgUp` / `Ctrl+PgDn` | up a level / in |
| `Ctrl+\` | root |
| `Tab` | switch panel |
| **`Alt+letter`** | **quick search:** a small box under the panel, the cursor jumps to the first prefix match. `*` and `?` work. `Ctrl+Enter` (fallback `↓`) goes to the next match, `Ctrl+Shift+Enter` (fallback `↑`) to the previous one. Ends with `Esc`, the arrows or Enter; Enter enters the directory right away |
| `Alt+F1` / `Alt+F2` | location menu (“drives”, see section 6) |
| `Alt+F12` | directory history |
| `Ctrl+Shift+0…9` / `Ctrl+0…9` | save / use a directory shortcut |

**Panels**

| Key | Action |
|---|---|
| `Ctrl+O` | hide the panels and show the built-in terminal |
| `Ctrl+U` | swap panels |
| `Ctrl+P` | hide the inactive panel |
| `Ctrl+F1` / `Ctrl+F2` | hide the left / right panel |
| `Ctrl+1…0` | view modes (brief, medium, full, wide, detailed, owners, links…) |
| `Ctrl+F3…F11` | sort by name, extension, mtime, size, unsorted, ctime, atime… |
| `Ctrl+F12` | sort menu |
| `Ctrl+H` | hidden files |
| `Ctrl+R` | refresh |
| `Ctrl+L` | info panel |
| `Ctrl+Q` | quick view |
| `Ctrl+T` | tree |
| `Ctrl+I` | panel filter |
| `Ctrl+B` | show / hide the KeyBar |

**Selection**

| Key | Action |
|---|---|
| `Ins`, `Shift+arrows` | select an item |
| gray `+` / `-` | select / deselect by mask |
| gray `*` | invert selection |
| `Ctrl+M` | restore the last selection |

**Operations**

| Key | Action |
|---|---|
| `F3` | viewer (on a directory it computes the size) |
| `F4` | editor |
| `Alt+F3` / `Alt+F4` | external viewer / editor |
| `F5` / `Shift+F5` | copy / copy in place |
| `F6` / `Shift+F6` | move or rename / rename in place |
| `F7` | new directory (`a/b/c` works too) |
| `F8` | delete to trash |
| `Shift+Del` | delete permanently |
| `Alt+Del` | wipe |
| `Shift+F4` | new file |
| `Alt+F6` | create a symlink or hardlink |
| `Ctrl+A` | attributes (permissions, owner, times) |
| `Alt+F7` | file search |
| `F2` | user menu |
| `F9` | menu |
| `F10` | quit |
| `F1` | help |
| `F11` | plugins |
| `Alt+Shift+F9` | settings |

**Command line**

| Key | Action |
|---|---|
| ordinary characters | are typed into the cmdline |
| `Enter` | run the command |
| `Ctrl+Enter` | insert the file name under the cursor |
| `Ctrl+F` | insert the full path |
| `Ctrl+[` / `Ctrl+]` | insert the path of the left / right panel |
| `Ctrl+E` / `Ctrl+X` | browse the history |
| `Alt+F8` | command history (fuzzy) |
| `Ctrl+Y` | delete the line |

---

## 8. Development phases

Estimates assume one full-time developer and are rough.

### Changed order: terminal first
Development happens in WSL in a normal terminal (Windows Terminal), not through WSLg. That is why the **terminal frontend `nearmc-tui` comes first** and the GPU frontend (`nearmc-render` + `nearmc-desktop`) after it. The architecture does not change: the UI draws into a ratatui `Buffer`, so the GPU frontend later just replaces input and rendering.

### Status: working TUI prototype (December 2026)
Done (crates `nearmc-core`, `nearmc-vfs`, `nearmc-ui`, `nearmc-app`, `nearmc-tui`):
- two panels, brief/medium/full modes, sorting (natural, directories first), hidden files;
- lynx-like ←/→, returning to the parent lands on the original directory, `Ctrl+PgUp/PgDn`, `Ctrl+\`, `Tab`, `Ctrl+U`, `Ctrl+R`;
- **quick search `Alt+letter`** as in FAR (a non-matching character is not accepted, ↑/↓ next match);
- selection with `Ins`, `Shift+arrows`, `+ - *` with masks, totals in the bottom frame;
- F5/F6 copy and move in the background with a progress indicator and interruption (never overwrites, the source is deleted only after a clean copy), `Shift+F6`, F7 (`a/b/c` too), F8 to trash, `Shift+F8`/`Shift+Del` permanently;
- command line (`cd` handled internally, everything else through `$SHELL`, history `Ctrl+E/X`, `Alt+F8`, inserting names and paths), `Ctrl+O`;
- F3/F4 through `$PAGER`/`$EDITOR`, Enter opens a file through `wslview`/`xdg-open`;
- `Alt+F1/F2` (home, root, drives from `/proc/self/mountinfo`, in WSL `C:`, `D:`…), `Alt+F12` directory history;
- F9 settings (line style, palette, mode, sorting), F1 help, mouse, saving to `~/.config/nearmc/config.toml`;
- all five line styles and three palettes.

**Phase 2 (Full-featured panels) – done in the TUI:**
- **10 view modes `Ctrl+1…0`** with columns from the config in FAR syntax (`columns = "N,S,D,T"`, `widths = "0,8,8,5"`, several `N` = stripes). Columns: name, size, date, time, modified/created/accessed, permissions, owner, group, link count, extension. A narrow panel drops columns from the right; the name always gets at least 8 characters.
- **Change watching:** inotify via `notify`, 200 ms debounce (at most 1 s, so the panel stays alive during a long copy). On disks where inotify does not see foreign changes (9p/drvfs in WSL, NFS, CIFS, FUSE), the directory's modification time is additionally checked every 1.5 s. Verified: a file created from Windows shows up in WSL within ~1 s. When its directory is deleted, the panel quietly moves to the nearest existing parent.
- **Panel filter** (`Ctrl+I`, F9): FAR masks including exclusions after `|` (`*.rs,*.toml|build.rs`), directories stay visible, the filter is shown in the panel title and is saved.
- **Highlighting by masks** from the config (`[[highlight]]`, color = palette role or `#rrggbb`); default groups: temporary, archives, media, documents, sources.
- **File type icons** in F9 in two sets. *Simple* uses only common characters (`▸ » → × * ■ ☼ ♪ ► ≡ λ ·`) that Cascadia Mono, Consolas and DejaVu Sans Mono all have, so it works without installing a font. *Nerd Font* needs a Nerd Font **in the terminal**: in WSL that means a font installed in Windows and set in Windows Terminal. Without it Windows fills in characters from Segoe Fluent Icons, which has different symbols at the same code points.
- **Favorite directories** in `Alt+F1/F2`: `Ins` adds, `Del` removes, `1–9` jumps.
- Owner and group (names with a cache), creation and access time.
- **Performance** (100,500 entries, release): loading 270 ms in the background; listing 46 ms, refresh 37 ms, sorting by extension 44 ms, filter 24 ms, frame 1.5 ms. Lazy `stat` is not needed yet.
- Menus: hotkeys, the first letter searches from the top.

**Phase 3 (Command line and shell) – done in the TUI (v0.3.0):**
- New crate **`nearmc-shell`**: one interactive shell in a PTY (`portable-pty`) for the whole run. Startup files in a temporary directory first load the user's `~/.bashrc` (bash via `--rcfile`) or `~/.zshrc` (zsh via `ZDOTDIR`), then add a **prompt hook**: before every prompt it prints a private sequence `ESC ] 6973 ; status ; cwd BEL`. The custom OSC number does not clash with OSC 7/133 used by terminals and prompt themes. A scanner cuts the sequence out of the output even when it arrives split across several reads.
- **Terminal handoff:** the panels are on the alternate screen, the shell owns the main screen. Shell output goes to the real terminal byte for byte and keys (raw stdin via `poll`) go to the PTY, so the terminal itself does the emulation: colors, full-screen programs, scrollback. While the panels are visible, shell output waits in a buffer (max 4 MB).
- **Directory synchronization:** before a command from the panels, the shell switches to the panel's directory (` cd -- '…'`, a leading space = kept out of history thanks to `HISTCONTROL=ignorespace` / `HIST_IGNORE_SPACE`). This happens while the panels are still shown. If after `cd` the hook does not report the right directory, the command is not run and the panels show an error. On return, the active panel follows the shell's directory.
- A half-typed line in the shell is cleared before a command from the panels (`Ctrl+E Ctrl+U`, the default emacs keys of both bash and zsh).
- The shell starts right when nearmc starts. If it cannot enter the panel's directory, it starts in `$HOME`. After `exit`, a new one starts with the next command.
- **File associations** `[[associations]]` (masks → `open`/`view`/`edit`, macros `%f %p %d %n %s %%`). The first rule that has the given action wins, otherwise the default behavior.
- **Fuzzy history `Alt+F8`** via `nucleo-matcher`: the menu has a filtering mode, best matches on top, the window width does not change while typing.
- **Still missing:** fish and PowerShell (fish is not in the development environment, pwsh belongs to Windows), a persistent shell on Windows (ConPTY), saving command history between runs; nested shells (`bash` inside, `ssh`) have no hook, so `Ctrl+O` does not return from them. They must be exited first, just like in MC.

**Phase 4 (File operations) – done in the TUI (v0.4.0):**
- **Operation engine** in `nearmc-vfs/src/ops/`: a `Ui` interface (progress, conflict prompt, error prompt) and `Control` (cancel, pause). The engine knows nothing about drawing. The application runs it in a thread and passes the questions over channels. An answer that never comes (the application is quitting) means Cancel.
- **Copy:** a new file via `create_new`, an overwrite via a temporary name and `rename`, so an interruption never leaves a half-written target. Data:
  - Linux: `FICLONE` (reflink), then `SEEK_DATA`/`SEEK_HOLE` (sparse files) with `copy_file_range` in 4 MiB chunks, otherwise `read`/`write` in 1 MiB chunks;
  - macOS: `fclonefileat`;
  - Windows and elsewhere: streaming block copy with progress. `CopyFileEx` would need `unsafe` FFI, so not for now.
- **Metadata** (best effort, silently): `lchown` (otherwise at least the group), xattr including ACLs and SELinux, permissions, times with `utimensat` without following symlinks. Windows: times and “read-only”. Hard links within the tree via a (dev, ino) map, symlink cycles via a stack.
- **Move:** `renameat2(RENAME_NOREPLACE)`, where missing a check + `rename`. Across disks file by file: copy + `fsync` + delete. Directories are merged, `remove_dir` only on an empty one. A case-only change works on Windows and macOS too.
- **Conflicts:** Overwrite, Skip, Rename (`name (2).ext`), Append, Overwrite older, Cancel, always with “Apply to all”. **Errors:** Retry, Skip, Skip all, Cancel, plus fallbacks (trash → permanently, wipe of a hard link → just delete).
- **Deletion:** trash (crate `trash`), permanently (item by item, with progress), wipe (zeros, `fsync`, truncate, random name, delete; refuses files with other hard links). The dialog warns that on SSDs and copy-on-write disks overwriting may not reach all copies.
- **Dialogs:** a new `Form` widget in `nearmc-ui` (texts, inputs with history, tri-state checkboxes, radio buttons, widget rows, separators joined to the frame, buttons with `{ default }`, wrapping). `&` hotkeys work without Alt, outside input fields.
- **Jobs:** several operations at once, the progress window appears after 300 ms, `P` pause, `N` to the background (indicator in the command line, `F12`), `Esc` asks and pauses the operation in the meantime. `F10` with a running operation asks, cancels the operations and waits until they clean up after themselves.
- `Shift+F5`, `Shift+F6`, `Shift+F4`, `Alt+F6`, `Ctrl+A` (values that differ across several items shown as `[?]`, only changed bits are applied), `Alt+Del`, `F3` on a directory.
- CI: Linux (fmt, clippy, tests) and a Windows + macOS matrix (clippy, tests). There are 22 tests for the engine and 22 in the application, including conflicts, errors, pause and interruption.

**Phase 5 (Viewer, quick view, info, tree) – done in the TUI (v0.5.0):**
- **Crate `nearmc-viewer`** independent of the application: `Viewer` (state and movement), `render` (drawing into a `Buffer`), `search`, `encoding`.
- **Source:** 64 KiB blocks, LRU of 64 blocks (4 MiB), positional reads. `memmap2` is ruled out by `unsafe_code = forbid`, and for files that change it would risk SIGBUS anyway. Files with a reported size of zero (`/proc`, `/sys`) are read whole up to 16 MiB. A change of size or time discards the cache.
- **Lines** are not searched through the whole file: from a position, the start of the line is found backwards (at most 64 KiB); longer lines are broken. Movement, `End` and jumping to a percentage are therefore instant even for GB-sized files.
- **Encodings:** own 128-character tables for 10 single-byte encodings, generated from the Python codecs (CP852 and CP437 are not in `encoding_rs`). Detection: BOM → UTF-16 by the distribution of zeros → binary (NUL or more than 2 % control characters, opens in hex) → valid UTF-8 → a score by letters and control characters for the candidates.
- **Search:** the pattern is turned into byte variants for each character (upper and lower case in the given encoding), candidates via `memchr`, 1 MiB windows with an overlap for word boundaries. It runs in time slices (15 ms per frame) on the main thread, so it needs no locks. 2 GB take roughly a quarter of a second.
- **Tail:** every 500 ms the file's size and time are checked. When the end is visible, the view follows it.
- **Side panels** (`app/sides.rs`): the other panel can show quick view, info or a tree instead of files. Quick view of a directory computes its size in a thread, info refreshes every 2 s (`fs4::statvfs`, `/proc/self/mountinfo`, `/proc/meminfo`). The tree loads branches lazily, the file panel next to it follows the cursor, and the copy target is the directory selected in the tree.
- **Still missing:** selecting and copying text from the viewer, regular expressions in search, several viewer windows at once (FAR `Ctrl+F6`), memory info on Windows and macOS.

**Phase 6 (Search and advanced features) – done in the TUI (v0.6.0):**
- **Crate `nearmc-find`** independent of the application: `Criteria` (mask, content, size, date, walk options), `Matcher` (text via `Needle` from the viewer, or `regex::bytes`), `Search` (a thread with `ignore::WalkParallel`, results in a shared `Vec` behind a lock, atomic counters, `Drop` cancels the search).
- **Content:** the first 1 MiB decides the encoding (`encoding::detect`), then it reads in 1 MiB chunks with an overlap of the pattern length, counting lines as it goes. Text in “Automatic” mode is searched in the detected encoding (binary files as UTF-8), “All” tries every encoding with a different representation. Regex works on whole lines (a block is trimmed at the last line end, a line at most 8 MiB). Encodings other than UTF-8 are decoded for regex and positions are mapped back to bytes.
- `.gitignore` applies as in ripgrep, only inside a git repository. `/proc`, `/sys` and `/dev` are skipped unless the search starts inside them.
- **Results** (`app/find.rs`): a layer with its own `ListDialog` widget (list, status lines, buttons), filled on every `poll`, counters redrawn every 150 ms. `F3` opens the viewer at the match (`show_match`) and passes the query on for `Shift+F7`.
- **Temporary panel:** `Panel::temporary` (title) and entries named by relative path, so `panel.path.join(name)` holds everywhere and operations work unchanged. A refresh, instead of reading a directory, reloads the entries' metadata in a thread (`local::stat_all`); vanished ones drop out.
- **Compare** (`app/compare.rs`): by name, size and time in memory, content in 1 MiB chunks as a job (`ops::compare`) with a progress window.
- **User menu** (`app/usermenu.rs`): `menu.toml` via serde, submenus as menu layers stacked on top of each other (cascading), `%{…}` prompts as a series of input dialogs, the command via `Request::Shell` in the persistent shell.
- **Still missing:** saving search results to a file, searching in archives (comes with phase 7), recursive comparison of subdirectories, editing the user menu right in the menu (`Ins`/`Del` as in FAR), a menu for a specific directory.

**Phase 7 (VFS – archives and SFTP) – done: archives (v0.7.0), SFTP (v0.8.0):**
- **Archives, reading and extraction – done:** `nearmc-vfs/src/archive.rs`. A path `…/fotky.zip/2026/leden` is split (`archive::split`) into the archive file and a directory inside, so the panel, history, `..` and the title work unchanged. `LocalFs::read_dir` tries an archive when it fails. The member index (`HashMap` parent → children, implicit directories, the last tar entry wins) is cached by the file's size and time.
- Formats: zip (`zip`, deflate and bzip2), tar plain/gzip (`flate2`)/xz (`lzma-rust2`)/zstd (`ruzstd`)/bzip2 (`bzip2` over `libbz2-rs-sys`). All pure Rust, no C compiler.
- **Extraction** (`archive::extract`) goes through `ops::Ctx`, so progress, pause, cancel, conflicts and errors are the same as for copying. A tar is read once from the start and the selected members are written as it goes. Names with `..` are dropped and nothing is written through a symbolic link. In the application, `app/archive.rs`: `F5` from an archive = extract, `F3`/`Enter` = extract into `$TMP/nearmc-<pid>` and open the viewer with the path from the archive (`Viewer::set_path`), write operations report “read-only”, the shell runs in the archive's directory, the archive file is watched.
- **Creating and adding – done:** `archive/pack.rs`. A new archive is written to `.name.nearmc-part` next to the target and after `sync_all` replaces it by renaming. Adding = a fresh write: zip takes over the old members without extracting them (`raw_copy_file`), tar rewrites them. Name conflicts are resolved before writing (`Ui::conflict`), overwritten old members are left out. Compression: gzip and bzip2 at the default level, xz preset 6, zstd fastest (`ruzstd` has no other levels yet; it runs in a thread behind `io::pipe`, because it reads its input itself). In the application `Shift+F1` (a form with the name; the extension decides the format) and `F5` into a panel inside an archive (`archive::pack` with a directory inside).
- **SFTP – done:** crate `nearmc-net`. `ssh_config.rs` and `known_hosts.rs` copied from uwterm-net (parking_lot replaced with `std::sync::Mutex`), `session.rs` rewritten: `Settings::plan` builds a `ProxyJump` chain from the config (each further hop runs in a `direct-tcpip` channel of the previous one), `Handler::check_server_key` verifies the key and asks about an unknown one via the `Prompter` trait, login agent → keys (key passphrase via `Prompter`) → password → keyboard-interactive. `remote.rs` is a blocking facade: one tokio runtime for the whole process, a registry of open connections by name, `Read`/`Write` over SFTP files via `block_on`.
- In `nearmc-vfs`: `remote.rs` (paths `sftp://name/path`, listing, `mkdir_all`), `ops/remote.rs` with a `Place` type (local path or path on the server), so one implementation of copy, move and delete serves downloads, uploads and transfers between servers. Conflicts, errors, pause and progress go through the same `Ctx` as local operations. OpenSSH reads the `SYMLINK` arguments reversed compared to the draft standard; we follow OpenSSH.
- In the application, `app/remote.rs`: `load` of a server path without a connection connects first (a thread, prompts via `Bg::HostKey`/`Bg::Secret` and a reply channel; a closed dialog = no), location menu, connect dialog, `..` from the server root, routing of `F5`/`F6`/`F7`/`F8`/`F3`. Whatever needs a local file (editor, running, links, permissions, search, compare, packing) says it is not supported on a server yet. Change watching for a panel on a server is off (`Ctrl+R` refreshes).
- Tests against a real OpenSSH: `nearmc-net` with the `test-server` feature starts `sshd -D` with a temporary key and home on a free localhost port (without `sshd` the test is skipped): key login, key prompt, changed key, ProxyJump, file operations, transfers in the VFS and the whole application.
- **Remaining:** 7z, archive in an archive, directory sizes and search (`Alt+F7`) inside archives and on servers, password for encrypted zip; on a server `F4` (download, edit, upload back), permissions (`Ctrl+A`), links, disconnecting from the menu, Pageant on Windows, `ProxyCommand`, certificates, transfers between an archive and a server.

From phase 2 only what the terminal cannot do remains: the KeyBar following held modifiers and drag & drop will come with the GPU frontend.

Remaining from phases 1, 3 and 4: a persistent shell on Windows (ConPTY), fish and PowerShell, `CopyFileEx` with progress on Windows.

### Phase 0: Research and technical PoC (≈2 weeks), go/no-go decision
- Study FAR3 (help as the specification, `far/` sources) and write `docs/keymap.md` with platform notes.
- **Spike 1:** copy the renderer from uwterm, detach it from `ScreenSnapshot`, render a ratatui Buffer with frames in a winit window on Linux, Windows and macOS.
- **Spike 2:** keyboard test: Czech keyboard, Option on the Mac, collisions with the desktop environment.
- **Spike 3:** visual prototype: the same screen in five line styles (section 5) on the GPU and in the TUI, choice of the default style.
- **Outcome:** a confirmed architecture and a chosen default visual style.

### Phase 1: Skeleton (≈2–3 weeks)
- Workspace with the same lints and profiles as uwterm.
- CI matrix: build and tests on Linux, Windows and macOS.
- `core`, `ui`, `app`, `config`, `desktop`, async `Vfs` with `local` and `memory` providers.
- Two panels, arrow navigation, lynx-like ←/→, returning to the parent lands on the original directory, `Tab`, `Ctrl+R`, `F10`, resize, HiDPI.
- **Outcome:** a runnable directory browser on three OSes.

### Phase 2: Full-featured panels (≈3 weeks)
- Entry with all platform attributes; huge directories load in the background and `stat` is called lazily.
- View modes (`Ctrl+1…0`) with columns from the config.
- Sorting (`Ctrl+F3…`) including natural, directories first.
- Highlighting by masks and attributes, file type icons, default theme (modern style).
- Name shortening as in FAR (`}`), correct Unicode character width.
- Selection (`Ins`, `Shift+arrows`, `+`, `-`, `*`), count and total size in the status line.
- **Quick search `Alt+letter`.**
- `Alt+F1/F2` with platform sources, history, directory shortcuts, filter, hidden files.
- Change watching (`notify`) with debounce.
- Mini status below the panel.
- KeyBar reacting to held modifiers, mouse, drag & drop.
- **Outcome:** FAR-level navigation.

### Phase 3: Command line and built-in terminal (≈3 weeks)
- Command line with a prompt, editing, history (fuzzy via nucleo) and inserting names and paths.
- **`Ctrl+O` = a real terminal** (in the end without code from `uwterm`: the terminal itself does the emulation, nearmc only passes bytes through):
  - persistent shell in a PTY;
  - shell ↔ panel directory synchronization via a prompt hook (bash, zsh, fish, pwsh);
  - interactive programs run inside.
- `cd` from the command line changes the panel's directory.
- File associations (mask → command for Enter, F3, F4), otherwise the system opener.
- F3 and F4 call external programs for now.
- **Outcome: MVP.**

### Phase 4: File operations (≈4 weeks)
- FAR-style dialog widgets (input with history, checkbox, radio, buttons, `Tab` / `Shift+Tab`).
- **Job engine:** progress (current file and total, speed, ETA), pause, cancel, running in the background.
- **F5 copy:**
  - preserves permissions, owner (where possible), times and xattr;
  - handles sparse files;
  - uses the platform fast copy (reflink, clonefile, CopyFileEx);
  - copies symlinks as links, or their targets;
  - preserves hardlinks within the tree;
  - detects copying into itself.
- **F6 move:** `rename` on the same FS, otherwise copy + delete. Rename with `RENAME_NOREPLACE`. The source is never deleted before the copy has verifiably completed.
- **Conflicts:** Overwrite / Skip / Rename / Append / Overwrite older, always with an “apply to all” option.
- **Errors:** Retry / Skip / Skip all / Cancel.
- **Deletion:** F8 to trash, `Shift+Del` permanently, `Alt+Del` wipe.
- `F7`, `Shift+F5`, `Shift+F6`, `Shift+F4`, `Alt+F6`, `Ctrl+A`, directory size.
- Integration tests on every OS in CI.
- **Outcome:** a full-featured file manager.

### Phase 5: Viewer, quick view, info, tree (≈3 weeks)
- **Internal F3:**
  - text and hex mode, wrapping;
  - encodings (UTF-8, CP1250, ISO-8859-2…) with autodetection;
  - search including hex;
  - jump to a position;
  - GB-sized files;
  - following a growing file (tail).
- `Ctrl+Q` quick view, `Ctrl+L` info panel (FS, free space, mount), `Ctrl+T` tree.

### Phase 6: Search and advanced features (≈3 weeks)
- `Alt+F7`: mask, content (text, regex, encoding), size, date, `.gitignore`, in parallel. Results in a **temporary panel**.
- Directory comparison.
- User menu (`F2`) with macros `%f`, `%d`, `%s`…

### Phase 7: VFS – SFTP and archives (≈3–4 weeks)
- SFTP (code copied from `uwterm-net`: ssh_config, known_hosts, ProxyJump), saved bookmarks in `Alt+F1`.
- Archives as directories: zip, tar.(gz|xz|zst|bz2), 7z. First reading and extraction, then creating (`Shift+F1`) and adding.
- Copying between any VFSes through uniform streams.

### Phase 8: Configuration, themes, i18n (≈2 weeks)
- F9 Options with immediate saving, keymap profiles.
- Themes = line style + palette (section 5). Styles: modern (default), minimalist, bold, edge, FAR classic. Palettes: dark, light, FAR blue, MC, Dracula. Theme editing in F9.
- Persisting histories and panel state between runs.
- Czech and English.

Done (in progress for 0.9.0):
- MC and Dracula palettes; settings from F9 are saved immediately.
- `state.toml` next to `config.toml`: command, directory and dialog history, active panel, right panel's directory.
- i18n without catalogs: every text is in the code twice, `t!("česky", "in English")` and `tf!` for formatting (nearmc-core `i18n`). So a translation can neither be missing nor go stale. Language from the config (`auto` by `LANG`/`LC_*`, `cs`, `en`), switchable in F9 at runtime. The names of the default modes are translated only when displayed; in the config they stay as data. The test `tests/english.rs` walks through the screens in English and checks that there is no Czech on them.

- FAR and MC key profiles (`keymap.rs`): an action table with names for the config, keys as `Stroke` (Shift on characters is in the letter case), two-key commands (`Ctrl+X d`), changes in `[keys]` (an empty action frees the key). Dialogs, the viewer and basic movement are not in the map. Keys that type into the command line (characters, Del, Backspace) count as commands only when the line is empty. The F1 help ends with a generated list of the current keys.

- Editing palette colors in F9: a table of 44 roles (`Palette::ROLES`, `get`/`set` by name), changes in `[colors.<palette>]` are laid over the palette's own colors, so each palette has its own. The menu shows a color sample.

Phase 8 is done.

### Phase 9: GPU frontend `nearmc-desktop` (≈3 weeks)
- The terminal frontend is done first (see “Changed order”).
- Renderer copied from uwterm (wgpu, glyph atlas, instanced quads), winit window on Linux, Windows and macOS.
- Vector frames, smooth scrolling, HiDPI, complete key events (held modifiers for the KeyBar).

**Status:**
- [x] Crate `nearmc-desktop`: atlas and fonts from uwterm. The renderer is simpler and every frame is built from the application's cell grid (the same `Buffer` as in the terminal).
- [x] Frames and blocks (`─│┌╔╭█▀…`) are drawn exactly to the cell size and join without gaps in every font.
- [x] winit window: keys by physical key (Ctrl+digit on the Czech keyboard, Ctrl+letter on Cyrillic), mouse, wheel, HiDPI, waking up from background threads.
- [x] Windowless tests: rendering into a texture and checking pixels (Linux llvmpipe, Windows DX12).
- [x] Built-in terminal: the `alacritty_terminal` emulator over the long-lived shell from `nearmc-shell`. `Ctrl+O` shows the user screen, commands from the panels run in it and the panels come back when they finish. Output flows into the emulator even while the panels are shown.
- [x] `nearmc-shell` supports PowerShell (7, otherwise 5) and cmd on Windows: the prompt marker passes through ConPTY (it comes before the text around it), the end of a process is detected even without a closed output.
- [x] F4 without `$EDITOR`: Notepad on Windows, elsewhere mcedit or nano in the window's terminal.
- [x] Selecting text in the terminal with the mouse (drag, double click for a word, triple click for a line), copying with `Ctrl+Shift+C`, `Ctrl+Ins` and `Ctrl+C` when there is a selection, pasting with `Ctrl+Shift+V`, `Shift+Ins`, the right button (without a selection) and the middle button. Programs that want the mouse (mc, htop) get the clicks; selecting then needs `Shift`. In the panels, `Ctrl+V` and `Shift+Ins` paste into the command line.
- [x] Shell choice: `shell` in config.toml and F9 → Shell (detected shells, “Other…”). Applies to both the window and the terminal, and a change takes effect at once.
- [x] Smooth scrolling in the window: panel lists and the shell screen (wheel, history) glide into place. Touchpad input is accumulated by rows. Turned off with `smooth_scroll = false`.
- [x] KeyBar following held modifiers (window): the F1–F10 labels for Alt, Ctrl and Shift come from the keymap, so changes in `[keys]` apply too. A click on the KeyBar with a modifier held performs that combination. In the terminal the labels stay without modifiers: a press of a modifier alone is reported only by terminals with the kitty protocol.
- [x] Window font: `[font]` in config.toml (family, size, line_height). F9 → Font offers the installed monospace fonts, F9 → Font size. Ctrl+= / Ctrl+- and Ctrl+wheel change the size and save it. Only the window shows these items.
- [x] Window binaries in Releases: every archive contains both `nearmc` and `nearmc-desktop`. On Linux the window is built on Ubuntu 22.04 (glibc 2.35), because it loads X11, Wayland and Vulkan at runtime, which static musl cannot do. On macOS it is a universal binary via lipo.

### Phase 10: Editor and plugins
- Internal editor (`ropey`): undo/redo, blocks, search and replace, encodings, line endings, keys following the FAR editor. Optional syntax highlighting.
- **Plugins, step 1: in Rust, compiled in** (crate `nearmc-plugins`):
  - traits `Command`, `VfsProvider`, `Column`, `Hook` (directory change, before and after an operation);
  - plugins are crates in the workspace, enabled by cargo features and registered at startup;
  - full speed, no API boundary, no `unsafe`; our own features (archives, SFTP, git column) are written this way directly;
  - `F11` plugin menu.
- **Plugins, step 2 (optional, once there is demand for third-party plugins): WASM** via `wasmtime`:
  - the same traits exposed through WIT (component model), plugins in Rust, C/C++, Go, Zig…;
  - a sandbox with permissions confirmed by the user, a plugin crash does not bring down the application, one `.wasm` for all OSes;
  - cost: ~10–15 MB and the complexity of wasmtime, overhead at the boundary, maintaining the WIT API.
- **No native dynamic plugins (`.so`/`.dll`):** Rust has no stable ABI (a plugin would have to be built with the same compiler version), loading requires `unsafe` (forbidden) and a plugin crash takes down the whole program.
- Neither Lua nor any other scripting language will be used.

**Status:**
- [x] Crate `nearmc-editor`: text on a `ropey` rope in which only LF breaks lines; the file's line ending (the most common one; a mixed file is unified and the status line marks it with `*`), encoding and BOM come back on save. Encodings and their detection are shared with the viewer. Bytes the encoding does not decode (lossy) and characters it cannot express are asked about before saving.
- [x] Undo/redo by steps: typing joins until a word boundary, deleting the same way, any other edit (paste, block operations, replace all) is one step. "Modified" follows the undo position relative to the last save.
- [x] Stream blocks (Shift+movement) and column blocks (Alt+Shift+arrows, by screen columns, also past the end of short lines). Copy/cut/paste with the editor's own clipboard and the system one (`Request::Copy`/`Request::Paste`, OSC 52 in the terminal); a copied column block is pasted as a column. Alt+I/Alt+U indent.
- [x] Keys as in FAR's editor: F2, Shift+F2 (name, encoding, BOM, line endings), F6 to the viewer and back, F7/Ctrl+F7/Shift+F7/Alt+F7, F8 encoding (an unchanged file is decoded again), Alt+F8 go to line:column, Shift+F10 save and close, Esc/F10 with a question about unsaved changes. F4 opens the built-in editor, Alt+F4 the external one.
- [x] Saving through a temporary file beside the original with its permissions (in place for files with several hard links); a change on disk since loading is asked about.
- [ ] Syntax highlighting (optional).
- [x] Plugins, step 1: crate `nearmc-plugins` with the traits `Command` (run as a job with progress, pause and cancel; the result is a message, refresh, view, edit, go to or a shell command), `Column` (codes in view modes such as `N,GIT,S`, values computed in the background after each listing) and `Hook` (directory change, before an operation with a veto, after it with the result), `Plugin` and `Registry`. Plugins are crates in `plugins/`, switched by cargo features of `nearmc-app` (`plugin-checksum`, `plugin-git`, both on by default) and on and off at runtime (`F11` → Plugins…, `[plugins] disabled`). A plugin that panics fails its command or shows an empty column, nothing more.
- [x] Plugin `checksum`: SHA-256 of files and folders, writing `SHA256SUMS`, checking against such a list.
- [x] Plugin `git`: the `GIT` column (`git status`: `M`, `A`, `?`…, `*` for a folder with changes inside) and commands status, changes and history of the file.
- [ ] `VfsProvider` for plugins: archives and SFTP stay built in for now; the trait comes when a plugin needs its own file system.

### Phase 11: Distribution
- **Linux:** AppImage, deb, rpm, AUR.
- **Windows:** self-installing exe (inspired by uwterm), winget.
- **macOS:** `.app` in a dmg, Homebrew cask (unsigned, see the status).

**Status:**
- [x] Icon (`packaging/icons`, SVG with PNG sizes and `.ico` from `render.sh`): in the window (winit, Windows and X11), in the exe files (`winresource`, `build.rs`), the `.desktop` entry and the `.icns` of the app. App id `io.github.clusk.nearmc` (Wayland app id, X11 class, desktop file, AppStream, bundle id).
- [x] Linux: deb, rpm and Arch packages from one nfpm configuration, an AppImage (appimagetool), `share/` in the archive; `packaging/linux/package.sh`.
- [x] macOS: `nearmc.app` (both programs inside) in a dmg, `packaging/macos/package.sh`, signed ad hoc.
- [x] Windows: the window offers to install itself for the user (`%LOCALAPPDATA%\Programs\nearmc`, Start menu, Settings → Apps with Uninstall, user `Path` with its type kept), or to update an older installed copy; "do not ask again" is remembered.
- [x] Manifests for winget, AUR (`nearmc-bin`) and Homebrew (formula and cask) generated from `SHA256SUMS` for each release (`packaging/manifests.sh`).
- [x] CI builds the packages on every push and tries them (installs the deb, runs the AppImage and the app from the dmg).
- Decided (2026-12-20): no signing certificates and no publishing to winget, the AUR, Homebrew or stores; the programs stay unsigned (macOS ad hoc) and are only downloaded from GitHub Releases. The manifests are there for anyone who wants to submit them.
- Dropped: Flatpak. Without Flathub only a `.flatpak` file would be left, and in its sandbox the built-in terminal and commands would run in the Flatpak runtime instead of the system, with full disk access needed anyway; the AppImage covers any distribution.

### Milestones

| Milestone | Phase | Roughly |
|---|---|---|
| PoC on 3 OSes | 0 | ~2 weeks |
| MVP | 1–3 | ~10 weeks |
| Full-featured file manager (v0.1) | 4 | ~14 weeks |
| v0.5 (file viewer, search) | 5–6 | ~20 weeks |
| v1.0 | 7–11 | ~32 weeks |

---

## 9. Testing and quality

- **Lints as in uwterm:** `unsafe_code = forbid`, `clippy::all = deny`, `pedantic = warn`, `unwrap_used` / `expect_used = deny`.
- **Core:** unit tests and `proptest` for sorting, masks, quick search and selection.
- **UI:** snapshot tests (`insta` + ratatui `TestBackend`) of every screen and dialog.
- **Renderer:** headless pixel tests on the GPU (inspired by `uwterm-renderer/tests/headless.rs`), including frames and all styles.
- **Keys:** mapping tests for every profile, Czech keyboard, macOS Option.
- **Operations:** integration tests on a real FS in CI on all three OSes. Interruption midway, attribute preservation, names with invalid UTF-8, symlink loops, missing permissions.
- **SFTP:** integration tests against a loopback SFTP server (inspired by the tests in uwterm-net).
- **Performance:** `criterion` benchmarks (loading and sorting 100,000+ entries, rendering a frame).
- **Manually before a release:** a test matrix (Linux X11/Wayland, Windows 11, macOS, terminals for the TUI).

**Status (towards v1.0):** lints, property tests of the core, the editor (edits against a model, undo, saving in every encoding) and the viewer search, snapshot tests of the main screens and dialogs (`nearmc-app`, as text, Linux only because of paths), headless renderer tests, key mapping tests, file operation tests on all three OSes (including non-UTF-8 names, symlink loops, permissions, cancelling), SFTP against a loopback server, and `criterion` benchmarks (`nearmc-core`, `nearmc-vfs`, `nearmc-app`) are in place. The first benchmarks made sorting about 40 % faster. Left: the manual test matrix before 1.0 ([docs/manual-tests.md](docs/manual-tests.md)).

---

## 10. Risks

1. **Scope:** 3 platforms times a lot of features. Order: Linux first, Windows and macOS in CI from phase 1, polishing later. Editor, VFS and plugins only after a solid v0.1.
2. **Correctness of copy and move:** risk of data loss. Lots of tests, `RENAME_NOREPLACE`, the source is not deleted before verification.
3. **Keyboard:** Czech keyboard, macOS Option, collisions with the desktop environment, legacy terminals. Solution: profiles, fallback shortcuts, diagnostics.
4. **Machines without a GPU:** wgpu has a software adapter (llvmpipe/lavapipe on Linux, WARP on Windows); the last resort is the TUI frontend.
5. **Persistent shell:** directory synchronization via prompt hooks differs per shell (bash, zsh, fish, pwsh). An unsupported shell falls back to running commands one at a time.

---

## 11. Decisions and open questions

**Decided:**
- Rust.
- Inspired by FAR 3 (not far2l), no code taken over.
- Controls closer to FAR, lynx-like movement from MC.
- A standalone project with no link to uwterm. From uwterm only inspiration and a one-time copy of code (GPU renderer, terminal, SFTP), no shared crate.
- The FAR layout with modern rendering, FAR classic (double lines, blue) as an optional theme.
- Targets: Linux, Windows, macOS. There will be no web version (WASM).
- Plugins: first compiled in, in Rust via traits; WASM (wasmtime) only for third-party plugins; no native `.so` and no Lua.
- Development in WSL in a normal terminal: terminal frontend first, GPU frontend after.
- `Vfs` is a synchronous trait called from worker threads.

**Open questions (with a recommendation):**
1. **Default line style:** modern recommended (thin lines, rounded corners, icons). The final choice follows the prototype in phase 0.
2. **Default palette:** dark modern recommended, FAR blue as an alternative.
3. **Kitty keyboard protocol in Windows Terminal:** to verify (`nearmc --keys` prints “Kitty keyboard protocol: yes/no”); without it `Ctrl+1`, `Ctrl+3` and `Ctrl+Enter` do not work.
