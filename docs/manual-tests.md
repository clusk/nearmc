# Manual tests before a release

The automated tests cover the logic: the panel model, file operations,
the editor, the viewer, search, the screens as text, the renderer
without a window. What they cannot see is how nearmc behaves on real
systems: terminals and their keyboard protocols, windows and fonts, the
clipboard, the desktop, installing. This list is for that, before 1.0
and before later major releases.

Work in a throwaway folder, for example a copy of a source tree, not in
your own data. Note the version (`nearmc --version`) and each result in
the release issue: ✅ works, ❌ broken (with what happened), ➖ does not
apply.

## The matrix

| | TUI (`nearmc`) | Window (`nearmc-desktop`) |
|---|---|---|
| **Linux, X11** | xterm, GNOME Terminal or Konsole, kitty or WezTerm | ✓ |
| **Linux, Wayland** | foot or GNOME Terminal | ✓ (native Wayland and XWayland) |
| **Linux, console or SSH** | Linux console (`Ctrl+Alt+F3`), over `ssh`, inside tmux | – |
| **WSL** | Windows Terminal | ✓ (WSLg) |
| **Windows 11** | Windows Terminal, the old console (conhost) | ✓ |
| **macOS** | Terminal.app, iTerm2 | ✓ (Apple Silicon; Intel if at hand) |

Every row: the **Basics**. TUI rows also **Terminal**, window rows also
**Window**. Once per system: **Install** and **Shell**.

## Basics (every row)

1. Start in the test folder. Both panels list it, the key bar is at the
   bottom and the command line shows the folder.
2. Arrows, `PgUp`/`PgDn`, `Home`/`End`, `Enter` into a folder, `←` back
   (the cursor stays on the folder you came from), `Tab`, `Ctrl+U`.
3. `Alt+letter` quick search; `Ctrl+1`…`Ctrl+0` all ten view modes;
   `Ctrl+F3`…`F7` sorting, the same key twice reverses.
4. `Ins`, `Shift+↓`, `+` with `*.txt`, `*` inverts; the bottom shows the
   total.
5. `F5` a folder of a few hundred MB to the other panel: the progress
   window, `Pause`, to the background and back with `F12`, cancel.
   Then a full copy, and `F5` again: answer *Overwrite older* for all.
6. `F6` a file to another name, `F7` `a/b/c`, `Shift+F4` a new file,
   `F8` to the trash (check it is in the system trash), `Shift+Del`.
7. `F3` a text file, a binary file (hex), a file of several GB (opens at
   once, `End` jumps to the end), `F7` search, `F8` encodings.
8. `F4` a file with Czech text: type, `Ctrl+Z`, `Shift`+arrows and
   `Ctrl+C`/`Ctrl+V`, a column block with `Alt+Shift`+arrows, `F2` save,
   `Shift+F2` save as UTF-16 with CRLF and open it again.
9. `Alt+F7` find text in the folder, `P` to a temporary panel, `F3` a
   result opens at the match.
10. `Enter` on a `.zip` and a `.tar.gz`, `F3` a file inside, `F5` out of
    it; `Shift+F1` pack the selection.
11. `Alt+F2` → a server from `~/.ssh/config` (or `user@host`): list,
    `F5` both ways, `F3` a remote file.
12. `F9`: switch the line style and palette, `Ctrl+H` hidden files,
    a panel filter; quit and start again — all of it is remembered.
13. `Ctrl+Q`, `Ctrl+L`, `Ctrl+T` in the other panel; `F11` checksum
    (write `SHA256SUMS`, then verify) and the `GIT` column in a git
    checkout.
14. Make a change in the folder from outside (another terminal or the
    file manager): the panel refreshes within a second. Remove the folder
    the panel shows: it moves to the parent.
15. `F10` quits; with an operation running in the background it asks
    first.

## Terminal (TUI rows)

1. `nearmc --keys`: press `Ctrl+1`, `Ctrl+Enter`, `Shift+F5`, `Alt+F7`,
   `Ctrl+PgUp`, `Alt+Shift+↓`. Note which arrive; with the kitty keyboard
   protocol all of them should.
2. Czech keyboard: `ěščřžýáíé` in the command line and the editor;
   `Alt+š` quick search; the `+`/`-`/`*` of the numeric keypad.
3. Mouse: click, double click, wheel, a click on the key bar and in the
   menu.
4. Resize the terminal to 80×24 and larger; to something too small (a
   message, no crash); back.
5. Names with spaces, Czech letters, emoji and wide CJK characters line
   up in the columns.
6. Nerd Font icons (`F9`) with a Nerd Font, simple icons without.
7. Inside tmux and over `ssh`: colors, keys, mouse.

## Window (desktop rows)

1. The window icon in the title bar, the task bar or dock, `Alt+Tab`.
2. `Ctrl+=`, `Ctrl+-`, `Ctrl`+wheel; `F9` → *Font* another font; the
   window remembers its size.
3. A HiDPI or scaled screen (150 %, 200 %), and moving the window between
   screens with different scaling: sharp text, nothing cut off.
4. `Ctrl+O`: the built-in terminal; `htop` or `vim` in it; back with
   `Ctrl+O`.
5. The clipboard both ways: copy in the editor, paste in another program,
   and back.
6. Drop a file from the desktop file manager onto the window, if
   supported; at least nothing breaks.
7. Without a GPU (a VM, `WGPU_BACKEND=gl`, or software rendering): it
   starts, maybe slower.

## Shell (once per system)

1. bash and zsh: an alias and a variable set in one command still exist
   in the next; `cd src` in the command line moves the panel; a command
   in a panel's folder runs there.
2. Windows (window): PowerShell and cmd persistently; the terminal
   version runs each command separately.
3. fish or another shell: commands still run, one at a time.

## Install (once per system)

1. **Linux:** `apt install ./nearmc_*.deb` (or `dnf`, `pacman -U`): the
   menu entry with the icon starts the window; `nearmc` in a terminal;
   uninstall removes both. The AppImage starts after `chmod +x`.
2. **Windows:** unzip, start `nearmc-desktop.exe`: SmartScreen → *More
   info* → *Run anyway*; accept the install offer; the Start menu entry,
   *Settings → Apps* with Uninstall, `nearmc` in a new terminal (Path).
   Start an older copy: it offers the update. Uninstall: everything gone.
3. **macOS:** open the dmg, drag to Applications, start: refused, then
   *Privacy & Security* → *Open Anyway*; it starts from Launchpad.
   `nearmc` from the tarball in Terminal (`xattr -dr com.apple.quarantine`
   first).
