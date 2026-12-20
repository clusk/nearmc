# nearmc: vývojový plán

Dvoupanelový správce souborů ve stylu **FAR Manageru 3** (s prvky Midnight Commanderu), napsaný v **Rustu**. Poběží na **Linuxu, Windows a macOS** jako nativní aplikace a vykresluje se přes **GPU** (wgpu). Renderer je inspirovaný projektem uwterm.

> Stav: terminálová verze, fáze 1–5 hotové (podrobně v části „Stav“ níže).

---

## 1. Cíle a principy

- **Vzhled:** rozložení FARu (dva panely se sloupci, dole příkazová řádka a lišta F1–F10, nahoře menu na F9), ale **moderní vykreslení**: tenké linky, zaoblené rohy, ikony typů souborů, stíny dialogů (viz bod 5). Klasický FAR s dvojitými čarami `╔═╗║` a modrou zůstává jako volitelné téma.
- **Ovládání podle FARu 3.** Z MC se bere jen **lynx-like pohyb**: `→` vstoupí do adresáře, `←` jde o úroveň výš, když je příkazová řádka prázdná. Lze vypnout.
- **Rychlé hledání `Alt+písmeno`** jako ve FARu je hlavní funkce, ne doplněk.
- **Platformy:**
  - Linux, Windows a macOS jako nativní GPU okno;
  - později i terminálový frontend.
  
  Webová verze (WASM) se nedělá.
- **Rychlost:** okamžitá odezva i v adresáři se 100 000+ soubory. UI nikdy neblokuje a překresluje se jen při událostech.
- **Inspirace, ne kopírování:**
  - ze **FARu 3** (FarGroup/FarManager, BSD-3) se bere chování a UX, **kód se nepřebírá**;
  - far2l se nepoužívá;
  - z MC jen koncept lynx-like pohybu.
- **nearmc je samostatný projekt.** S uwterm nemá nic společného a nesdílí s ním žádný crate ani závislost. Z uwterm (MIT/Apache, náš projekt) se jen inspirujeme a kopírujeme z něj, co se hodí (renderer, terminál, SSH/SFTP). Zkopírovaný kód pak žije a vyvíjí se jen v nearmc.
- **Licence:** 0BSD (co nejvolnější: použití k čemukoli bez povinnosti uvádět autora).

---

## 2. Zdroje inspirace

### FAR Manager 3
- **Nápověda** (`FarEng.hlf`, česká verze) a jazykové soubory slouží jako nejlepší specifikace chování a kláves.
- **Zdrojáky v `far/`:**
  - seznam souborů a panely (filelist, panel);
  - rychlé hledání;
  - kopírování a mazání;
  - zvýrazňování souborů (highlight);
  - KeyBar, dialogy;
  - prohlížeč, editor;
  - hledání souborů, filtry;
  - příkazová řádka a historie.
- **Studuje se chování:**
  - jak se drží kurzor po obnovení a po návratu do rodiče;
  - jak se zkracují dlouhá jména (`}`);
  - režimy zobrazení `Ctrl+1…0` a definice sloupců;
  - jak se chovají dialogy kopírování a konfliktů.

### Midnight Commander
- Lynx-like pohyb šipkami.
- Koncept subshellu (synchronizace adresáře mezi shellem a panelem).

### uwterm (`C:\Users\clusk\Desktop\uwterm`)

Jen inspirace a zdroj kódu ke zkopírování, žádná vazba mezi projekty.

| Crate | Co dělá | Co z toho zkopírovat a upravit |
|---|---|---|
| `uwterm-renderer` | wgpu renderer mřížky: glyph atlas (cosmic-text/swash + etagere), instancované quady (pozadí, glyf, dekorace), upload jen změněných řádků, správné sRGB, headless pixelové testy, shadery přechodů | **Základ `nearmc-render`.** Po zkopírování odpojit od `ScreenSnapshot` (alacritty) a napojit na obecnou mřížku buněk (ratatui Buffer) |
| `font.rs` | sdílený FontSystem, metriky buňky, oprava bold fallbacku u variabilních fontů | Převzít a doplnit fallback fonty pro Linux a macOS a zabalený font |
| `uwterm-terminal` | alacritty_terminal + portable-pty (ConPTY i unix PTY), snapshoty s dirty řádky, kódování kláves | **Vestavěný terminál pro `Ctrl+O`** a persistentní shell |
| `uwterm-net` | russh (backend ring, na Windows bez CMake), `SftpClient`, `TransferQueue`, ssh_config, known_hosts, ProxyJump | **SFTP VFS** |
| `uwterm-autocomplete` | nucleo fuzzy | Historie příkazů a adresářů, filtrování v menu |
| `install.rs`, `instance.rs` | samoinstalace na Windows, jedna instance | Distribuce na Windows |
| Engineering | edice 2024, `unsafe_code = forbid`, `unwrap/expect = deny`, clippy pedantic, criterion, headless GPU testy, thin LTO | Stejné nastavení |

**iced se nepoužije.** UI nearmc je celé mřížka znaků, takže stačí `winit` + `wgpu` napřímo: menší závislosti, plná kontrola nad klávesnicí, bez vazby na wgpu verzi, kterou si vynutí iced.

**Žádný sdílený crate.** Renderer i další části se jednorázově zkopírují do nearmc a dál se vyvíjejí jen tady.

---

## 3. Technologie

| Oblast | Crate | Platformy |
|---|---|---|
| Okno a vstup | `winit` | Linux (X11/Wayland), Windows, macOS |
| GPU | `wgpu` (Vulkan / DX12 / Metal) | všude |
| Fonty | `cosmic-text`, `swash`, `etagere` (atlas) | všude |
| Ikony typů souborů | zabalený ikonový font (např. Nerd Fonts Symbols, MIT/OFL) | všude |
| Widgety a layout | `ratatui-core`, `ratatui-widgets` | všude |
| Terminálový frontend | `crossterm` (+ kitty keyboard protocol) | všude |
| Async | `tokio` | všude |
| Kanály, zámky | `flume`, `parking_lot` | |
| Sledování změn | `notify` | všude |
| Systémová volání | `rustix` (unix), `windows` (Win32) | podle OS |
| uid/gid na jména | `uzers` | unix |
| Masky | `globset` / `wildmatch` | všude |
| Řazení | `natord` | všude |
| Šířka znaků | `unicode-width`, `unicode-segmentation` | všude |
| Kódování (prohlížeč souborů) | vlastní tabulky jednobajtových kódování (`encoding_rs` nemá CP852 ani CP437) | všude |
| Velké soubory | čtení po blocích s LRU mezipamětí (`memmap2` by potřeboval `unsafe`) | všude |
| Hledání bajtů | `memchr` | všude |
| Hledání souborů | `ignore` (souběžný průchod, `.gitignore`), `regex` (bajtové regulární výrazy) | všude |
| Volné místo na disku | `fs4` (statvfs / GetDiskFreeSpaceEx) | všude |
| Koš | `trash` | všude |
| Terminál | `alacritty_terminal`, `portable-pty` (kód zkopírovaný z uwterm) | všude |
| SSH/SFTP | `russh`, `russh-sftp` (kód zkopírovaný z uwterm-net) | všude |
| Archivy | `zip`, `tar`, `flate2`, `liblzma`, `zstd`, `bzip2`, `sevenz-rust2` (přednost crates, které se na Windows a macOS přeloží bez CMake) | všude |
| Fuzzy | `nucleo` | všude |
| Editor | `ropey` | všude |
| Konfigurace | `serde` + `toml`, `directories` (XDG / AppData / Library) | všude |
| Pluginy | WASM moduly (`wasmtime`, component model / WIT) | všude |
| Logování | `tracing` + `tracing-appender` (do souboru) | |
| Schránka | `arboard` | všude |
| Testy | `insta`, `tempfile`, `proptest`, `criterion` | |

---

## 4. Architektura

Jádro i UI nezávisí na frontendu. Frontend (GPU okno nebo terminál) dodává jen **vstup a vykreslení**.

```
nearmc/
├── Cargo.toml              (workspace, společné lints a profily)
├── crates/
│   ├── nearmc-core         model (Entry, Panel), řazení, výběr, rychlé hledání,
│   │                       filtry, plánování operací
│   ├── nearmc-vfs          trait Vfs (synchronní, volá se z worker vláken) + provideři:
│   │                         local   (lokální disk, platformové části přes cfg)
│   │                         sftp    (kód zkopírovaný z uwterm-net)
│   │                         archive (zip, tar, 7z…)
│   │                         memory  (testy)
│   ├── nearmc-ui           widgety nad ratatui: Panel, Dialog, Menu, KeyBar, CmdLine,
│   │                       Editor → kreslí do ratatui Buffer
│   ├── nearmc-viewer       prohlížeč: zdroj po blocích, kódování a jejich odhad,
│   │                       hledání (i hex), rozvržení textu a hex, kreslení
│   ├── nearmc-find         hledání souborů: kritéria, souběžný průchod, obsah po blocích
│   ├── nearmc-app          App state, Action, keymap, update smyčka, job engine
│   ├── nearmc-config       config, keymap profily, témata, historie
│   ├── nearmc-render       wgpu renderer mřížky (kód zkopírovaný z uwterm), fonty,
│   │                       vektorové rámečky, ikony
│   ├── nearmc-term         vestavěný terminál (alacritty_terminal + portable-pty)
│   ├── nearmc-plugins      pluginové traity (příkazy, VFS, sloupce, hooky); WASM hostitel až později
│   ├── nearmc-desktop      bin: winit + wgpu; Linux / Windows / macOS
│   └── nearmc-tui          bin: terminálový frontend (crossterm)
├── assets/fonts/           zabalený monospace font (OFL) a ikonový font
└── docs/keymap.md
```

### Datový tok (Elm / TEA)

```
Vstup (winit / crossterm) ─┐
Změny FS (notify) ─────────┼─► Event ─► Keymap ─► Action ─► App::update(state)
Progress jobů ─────────────┤                                        │
Výstup PTY ────────────────┘                     render(state) ─► ratatui Buffer
                                                                    │
                                          GPU renderer (desktop) nebo crossterm (tui)
```

### Klíčová pravidla

- **`Action` enum** obsahuje akce jako `CursorDown`, `EnterDir`, `QuickSearchStart(char)`, `Copy`, `SortBy(Name)`… Klávesy se na akce mapují tabulkou (`keymap.toml`), takže jde přemapovat cokoliv a mít víc profilů.
- **Modální vrstvy (zásobník):** panely → příkazová řádka → rychlé hledání → dialog → menu. Událost dostane nejdřív vrchní vrstva.
- **Panel state:**
  - `vfs_path`, `entries`, `cursor`, `scroll_top`, `selection: BitVec`, `sort`, `view_mode`, `filter`, `history`;
  - po obnovení se **kurzor drží podle jména**;
  - při návratu do rodiče stojí kurzor na adresáři, odkud jsme přišli.
- **Názvy souborů jsou `OsString`.** Na Linuxu nemusí být v UTF-8. Zobrazují se ztrátově s escapováním, operace pracují s původními bajty.
- **Každý VFS provider hlásí schopnosti** (práva a vlastníci, symlinky, koš, spouštění a shell, sledování změn, rychlá kopie). UI podle nich zapíná a vypíná funkce, takže jeden kód slouží lokálnímu disku, SFTP i archivu.
- **I/O nikdy na vlákně UI.** Načítání adresářů, operace a hledání běží ve worker vláknech a výsledky posílají kanálem (s pořadovým číslem, starší výsledky se zahodí). `Vfs` je **synchronní** trait: jednodušší kód, žádný async v jádru. SFTP provider si uvnitř drží vlastní tokio runtime a volání blokuje ve svém workeru.
- **Překreslování řízené událostmi** (`ControlFlow::Wait`), v klidu 0 % CPU i GPU.
- **Terminálový frontend** obnoví terminál při panice i při Ctrl+C (panic hook, RAII guard).

---

## 5. Vizuální styl a GPU renderer

### Princip: rámečky podle významu, ne podle znaků
UI vrstva neskládá rámečky ze znaků `═║╔`. Popisuje je **významem** a vykreslení určuje téma. Významy jsou:
- rámeček panelu, oddělovač sloupců, oddělovač stavového řádku;
- rámeček dialogu, stín;
- kurzorový řádek, označená položka.

Rozložení zůstává v mřížce buněk, takže klávesnice, myš a sloupce fungují stejně. Mění se jen kresba:
- **GPU frontend** kreslí rámečky jako **vektorová primitiva v shaderu**:
  - linky přesně 1 fyzický pixel (nebo 1,5 / 2 px);
  - zaoblené rohy s antialiasingem (SDF);
  - poloprůhledné stíny pod dialogy;
  - zaoblený zvýrazněný kurzorový řádek.
  
  Linka může vést středem buňky nebo po její hraně, takže rámeček nemusí zabírat celou buňku.
- **TUI frontend** mapuje totéž na Unicode znaky podle tématu.

### Styly čar (součást tématu)

| Styl | Znaky (TUI) | GPU | Dojem |
|---|---|---|---|
| **Moderní (doporučený výchozí)** | tenké linky `─│`, zaoblené rohy `╭╮╰╯` | 1px linky, zaoblené rohy, stíny dialogů, bez svislých oddělovačů sloupců (jen mezery a jemné prokládání řádků) | jako dnešní TUI (lazygit, btop, helix) a moderní editory |
| Minimalistický | bez rámečků, jen oddělovač panelů a stavového řádku | panely jako jemně odlišené plochy místo čar | nejčistší |
| Tučný | `━┃┏┓┗┛` | 2px linky | výrazný, kontrastní |
| Okrajový | osminové bloky `▔▁▏▕` (tenký rámeček na hraně buněk) | 1px linka na hraně buňky | rámeček neubírá místo |
| FAR klasik | `═║╔╗╚╝╟─` + modrá paleta | dvojité 1px linky | věrný vzhled FARu |

### Další moderní prvky
- **Ikony typů souborů** ze zabaleného ikonového fontu (Nerd Fonts Symbols): složka, obrázek, archiv, kód podle přípony. Font si balíme sami, takže ikony fungují všude. V TUI jen když je terminál umí.
- **Označené soubory:** místo žlutého textu (FAR) akcentový pruh `▌` vlevo nebo `✓` + barva. Ve stylu FAR klasik žlutě.
- **KeyBar:** místo `1Help 2UserMn` klávesové „čepičky“ (zaoblené obdélníky) s popiskem. V TUI inverzní barvy.
- **Tenký scrollbar** na hraně panelu (v TUI `▐`).
- **Aktivní panel** odlišený akcentovou barvou rámečku a nadpisu.
- **Barevné palety** nezávislé na stylu čar: tmavá moderní (výchozí), světlá, FAR modrá, MC, Dracula.

### Renderer (kód zkopírovaný z uwterm a upravený)
- **Z `uwterm-renderer`:** glyph atlas, instancované quady, upload jen změněných řádků, sRGB.
- **Nová vrstva vektorových primitiv** (linky, zaoblené obdélníky, stíny) přes SDF ve fragment shaderu, kreslená mezi pozadím a glyfy.
- **Procedurální kreslení box-drawing znaků** (`U+2500–257F`, bloky `U+2580–259F`, stínování `░▒▓`) jako obdélníky, ne fontem. Platí pro styly FAR klasik a tučný i pro obsah souborů v prohlížeči. Bez toho by mezi buňkami byly mezery.
- **Zabalený font** s licencí OFL (např. JetBrains Mono) a ikonový font jako výchozí. Systémové fonty volitelně.
- **Okno a DPI:** počet sloupců a řádků podle velikosti okna, zoom `Ctrl+kolečko`, HiDPI a různé DPI monitorů.
- **Myš s pixelovou přesností:**
  - klik vybere položku, dvojklik do ní vstoupí;
  - pravé tlačítko označí položku (jako FAR);
  - kolečko scrolluje;
  - klik na KeyBar nebo menu provede akci;
  - drag & drop mezi panely a přetažení souborů z OS do okna.
- **Animace** (plynulý scroll, pohyb kurzoru, otevření dialogu, inspirace přechody z uwterm) decentní a vypínatelné.
- **Headless pixelové testy** včetně rámečků a všech stylů.

---

## 6. Rozdíly mezi platformami

| | Linux | Windows | macOS |
|---|---|---|---|
| `Alt+F1/F2` („disky“) | přípojné body (`/proc/self/mountinfo`), `/run/media`, domov, `/`, záložky, SFTP | **disky C:, D:…**, síťové sdílené složky, **WSL distribuce** (`\\wsl.localhost`), záložky, SFTP | `/Volumes`, domov, záložky, SFTP |
| Atributy (`Ctrl+A`) | rwx, vlastník/skupina, xattr, časy | R/H/S/A, časy | rwx, xattr, quarantine |
| Skryté soubory | tečka | atribut H | tečka + flag `hidden` |
| Rychlá kopie | reflink (`FICLONE`), `copy_file_range` | `CopyFileEx` | `clonefile` (APFS) |
| Koš | freedesktop Trash | Koš | Finder |
| Otevřít soubor | `xdg-open` | `ShellExecute` | `open` |
| Shell a PTY | bash/zsh/fish, unix PTY | pwsh/cmd/WSL, ConPTY | zsh, unix PTY |
| Cesty | jména nemusí být UTF-8 | prefix `\\?\`, UTF-16 | normalizace NFD |

---

## 7. Klávesnice

### Platformové poznámky

- **GPU okno (winit)** dostává úplné události:
  - `Alt+písmeno`, `Ctrl+1…0`, `Ctrl+Enter`, `Ctrl+[`;
  - numerické `+ - *` zvlášť (`KeyLocation::Numpad`);
  - **stisk samotného modifikátoru**, takže KeyBar přepíná popisky při držení Alt, Ctrl nebo Shift jako FAR.
- **Česká klávesnice:**
  - `Ctrl+1…0` a `Ctrl+Shift+0…9` se mapují podle **fyzické klávesy** (`KeyCode::Digit1`), protože horní řada píše `ěščřžýáíé`;
  - `Alt+písmeno` pro rychlé hledání bere **znak** (`key_without_modifiers`), aby fungovalo i `Alt+č`.
- **macOS:**
  - Option jako Alt vyrábí speciální znaky, proto `key_without_modifiers`;
  - F-klávesy vyžadují Fn (upozornit při prvním spuštění);
  - `Cmd+C/V` pro schránku;
  - `Ctrl+šipky` zabírá Mission Control.
- **Kolize s desktopovým prostředím:** některá DE zabírají `Ctrl+F1…F12` nebo `Alt+F1` (přepínání ploch, menu). Upozornit na ně a nabídnout alternativy.
- **Terminálový frontend** (legacy terminály nepřenášejí vše; ověřeno v prototypu):
  - `Alt+písmeno` přichází jako ESC + písmeno (crossterm to rozpozná);
  - `Ctrl+1`, `Ctrl+9`, `Ctrl+0` přijdou jako číslice, `Ctrl+3` jako ESC, `Ctrl+8` jako Backspace: **nejdou rozlišit**, režimy zobrazení jsou proto i v menu F9 (horké klávesy 1–0);
  - `Ctrl+2` přijde jako `Ctrl+Mezerník` (frontend ho mapuje zpět), `Ctrl+6` a `Ctrl+7` projdou;
  - `Ctrl+4` a `Ctrl+5` jsou na drátě totéž co `Ctrl+\` a `Ctrl+]` a berou se tak;
  - `Ctrl+I` je Tab: filtr panelu je proto i v menu F9;
  - `Ctrl+Enter` nejde rozlišit od Enter: záložní `Ctrl+J`;
  - numerické `+ - *` nejsou rozlišitelné: fungují jen při prázdné příkazové řádce;
  - řešení: kitty keyboard protocol, pokud je k dispozici (`supports_keyboard_enhancement()`), jinak záložní mapování; upozornit na menu akcelerátory v gnome-terminalu a `escape-time` v tmux.
- **Windows Terminal (vývoj ve WSL):**
  - `Alt+Enter` přepíná celou obrazovku (terminál ho aplikaci nepošle);
  - na české klávesnici je `Ctrl+Alt` totéž co AltGr, takže zkratky `Ctrl+Alt+…` nepoužívat;
  - `Ctrl+české znaky z horní řady` se mapují na číslice (`+ěščřžýáíé` → 1…0).
- **Profily:** `keymap.{linux,windows,macos,tui}.toml` + **diagnostika kláves**: `nearmc --keys` vypíše, co terminál poslal a jak to frontend přeložil (hotovo v prototypu).

### Výchozí klávesy (FAR profil)

**Navigace**

| Klávesa | Akce |
|---|---|
| `↑↓ PgUp PgDn Home End` | pohyb kurzoru |
| `Enter` | vstoupit do adresáře nebo spustit soubor (spustitelný se spustí, jinak se otevře podle asociace) |
| `→` / `←` | lynx-like: dovnitř / o úroveň výš (při prázdné cmdline) |
| `Ctrl+PgUp` / `Ctrl+PgDn` | o úroveň výš / dovnitř |
| `Ctrl+\` | kořen |
| `Tab` | přepnout panel |
| **`Alt+písmeno`** | **rychlé hledání:** okénko pod panelem, kurzor skáče na první shodu prefixu. Funguje `*` a `?`. `Ctrl+Enter` (záloha `↓`) jde na další shodu, `Ctrl+Shift+Enter` (záloha `↑`) na předchozí. Ukončí se klávesou `Esc`, šipkami nebo Enterem; Enter rovnou vstoupí do adresáře |
| `Alt+F1` / `Alt+F2` | menu umístění („disky“, viz bod 6) |
| `Alt+F12` | historie adresářů |
| `Ctrl+Shift+0…9` / `Ctrl+0…9` | uložit / použít zkratku adresáře |

**Panely**

| Klávesa | Akce |
|---|---|
| `Ctrl+O` | schovat panely a ukázat vestavěný terminál |
| `Ctrl+U` | prohodit panely |
| `Ctrl+P` | schovat neaktivní panel |
| `Ctrl+F1` / `Ctrl+F2` | schovat levý / pravý panel |
| `Ctrl+1…0` | režimy zobrazení (stručný, střední, plný, široký, detailní, vlastníci, linky…) |
| `Ctrl+F3…F11` | řadit podle jména, přípony, mtime, velikosti, bez řazení, ctime, atime… |
| `Ctrl+F12` | menu řazení |
| `Ctrl+H` | skryté soubory |
| `Ctrl+R` | obnovit |
| `Ctrl+L` | info panel |
| `Ctrl+Q` | rychlý náhled |
| `Ctrl+T` | strom |
| `Ctrl+I` | filtr panelu |
| `Ctrl+B` | zobrazit / skrýt KeyBar |

**Výběr**

| Klávesa | Akce |
|---|---|
| `Ins`, `Shift+šipky` | označit položku |
| šedé `+` / `-` | výběr / odznačení podle masky |
| šedé `*` | invertovat výběr |
| `Ctrl+M` | obnovit poslední výběr |

**Operace**

| Klávesa | Akce |
|---|---|
| `F3` | prohlížeč (na adresáři spočítá velikost) |
| `F4` | editor |
| `Alt+F3` / `Alt+F4` | externí prohlížeč / editor |
| `F5` / `Shift+F5` | kopírovat / kopie na místě |
| `F6` / `Shift+F6` | přesunout nebo přejmenovat / přejmenovat na místě |
| `F7` | nový adresář (umí i `a/b/c`) |
| `F8` | smazat do koše |
| `Shift+Del` | trvale smazat |
| `Alt+Del` | wipe |
| `Shift+F4` | nový soubor |
| `Alt+F6` | vytvořit symlink nebo hardlink |
| `Ctrl+A` | atributy (práva, vlastník, časy) |
| `Alt+F7` | hledání souborů |
| `F2` | uživatelské menu |
| `F9` | menu |
| `F10` | konec |
| `F1` | nápověda |
| `F11` | pluginy |
| `Alt+Shift+F9` | nastavení |

**Příkazová řádka**

| Klávesa | Akce |
|---|---|
| běžné znaky | píší se do cmdline |
| `Enter` | spustit příkaz |
| `Ctrl+Enter` | vložit jméno souboru pod kurzorem |
| `Ctrl+F` | vložit celou cestu |
| `Ctrl+[` / `Ctrl+]` | vložit cestu levého / pravého panelu |
| `Ctrl+E` / `Ctrl+X` | procházet historii |
| `Alt+F8` | historie příkazů (fuzzy) |
| `Ctrl+Y` | smazat řádek |

---

## 8. Fáze vývoje

Odhady počítají s jedním vývojářem na plný úvazek a jsou orientační.

### Změna pořadí: terminál napřed
Vývoj běží ve WSL v normálním terminálu (Windows Terminal), ne přes WSLg. Proto se **terminálový frontend `nearmc-tui` dělá jako první** a GPU frontend (`nearmc-render` + `nearmc-desktop`) až po něm. Architektura se tím nemění: UI kreslí do ratatui `Buffer`, takže GPU frontend později jen nahradí vstup a vykreslení.

### Stav: funkční TUI prototyp (prosinec 2026)
Hotovo (crates `nearmc-core`, `nearmc-vfs`, `nearmc-ui`, `nearmc-app`, `nearmc-tui`):
- dva panely, režimy stručný/střední/plný, řazení (přirozené, adresáře nahoře), skryté soubory;
- lynx-like ←/→, návrat do rodiče na původní adresář, `Ctrl+PgUp/PgDn`, `Ctrl+\`, `Tab`, `Ctrl+U`, `Ctrl+R`;
- **rychlé hledání `Alt+písmeno`** jako ve FARu (nepasující znak se nepřijme, ↑/↓ další shoda);
- výběr `Ins`, `Shift+šipky`, `+ - *` s maskami, součty ve spodním rámečku;
- F5/F6 kopie a přesun na pozadí s ukazatelem průběhu a přerušením (nikdy nepřepisuje, zdroj se maže až po čisté kopii), `Shift+F6`, F7 (i `a/b/c`), F8 do koše, `Shift+F8`/`Shift+Del` trvale;
- příkazová řádka (`cd` uvnitř, ostatní přes `$SHELL`, historie `Ctrl+E/X`, `Alt+F8`, vkládání jmen a cest), `Ctrl+O`;
- F3/F4 přes `$PAGER`/`$EDITOR`, Enter otevře soubor přes `wslview`/`xdg-open`;
- `Alt+F1/F2` (domov, kořen, disky z `/proc/self/mountinfo`, ve WSL `C:`, `D:`…), `Alt+F12` historie adresářů;
- F9 nastavení (styl čar, paleta, režim, řazení), F1 nápověda, myš, uložení do `~/.config/nearmc/config.toml`;
- všech pět stylů čar a tři palety.

**Fáze 2 (Plnohodnotné panely) – hotovo v TUI:**
- **10 režimů zobrazení `Ctrl+1…0`** se sloupci z configu v syntaxi FARu (`columns = "N,S,D,T"`, `widths = "0,8,8,5"`, více `N` = pruhy). Sloupce: název, velikost, datum, čas, změněno/vytvořeno/přístup, práva, vlastník, skupina, počet odkazů, přípona. Úzký panel vypouští sloupce zprava, jméno má vždy aspoň 8 znaků.
- **Sledování změn:** inotify přes `notify`, debounce 200 ms (nejdéle 1 s, takže při dlouhé kopii panel žije). Na discích, kde inotify nevidí cizí změny (9p/drvfs ve WSL, NFS, CIFS, FUSE), se navíc každých 1,5 s kontroluje čas změny adresáře. Ověřeno: soubor vytvořený z Windows se ve WSL objeví do ~1 s. Smazaný adresář panel tiše opustí k nejbližšímu existujícímu rodiči.
- **Filtr panelu** (`Ctrl+I`, F9): masky FARu včetně vylučování za `|` (`*.rs,*.toml|build.rs`), adresáře zůstávají vidět, filtr je v titulku panelu a ukládá se.
- **Zvýrazňování podle masek** z configu (`[[highlight]]`, barva = role palety nebo `#rrggbb`); výchozí skupiny: dočasné, archivy, média, dokumenty, zdrojáky.
- **Ikony** typů souborů v F9 ve dvou sadách. *Jednoduché* používají jen běžné znaky (`▸ » → × * ■ ☼ ♪ ► ≡ λ ·`), které mají Cascadia Mono, Consolas i DejaVu Sans Mono, takže fungují bez instalace písma. *Nerd Font* potřebuje Nerd Font **v terminálu**: ve WSL to znamená písmo nainstalované ve Windows a nastavené ve Windows Terminalu. Bez něj Windows doplní znaky ze Segoe Fluent Icons, které mají na stejných místech jiné symboly.
- **Oblíbené adresáře** v `Alt+F1/F2`: `Ins` přidá, `Del` odebere, `1–9` skočí.
- Vlastník a skupina (jména s cache), čas vytvoření a přístupu.
- **Výkon** (100 500 položek, release): načtení 270 ms na pozadí; výpis 46 ms, obnovení 37 ms, řazení podle přípony 44 ms, filtr 24 ms, snímek 1,5 ms. Lazy `stat` zatím není potřeba.
- Menu: horké klávesy, první písmeno hledá od začátku.

**Fáze 3 (Příkazová řádka a shell) – hotovo v TUI (v0.3.0):**
- Nová crate **`nearmc-shell`**: jeden interaktivní shell v PTY (`portable-pty`) po celou dobu běhu. Start-up soubory v dočasném adresáři nejdřív načtou uživatelův `~/.bashrc` (bash přes `--rcfile`) nebo `~/.zshrc` (zsh přes `ZDOTDIR`), pak přidají **prompt hook**: před každým promptem vypíše soukromou sekvenci `ESC ] 6973 ; status ; cwd BEL`. Vlastní číslo OSC se nebije s OSC 7/133, které používají terminály a prompt témata. Skener sekvenci vyřízne z výstupu, i když přijde rozdělená do více čtení.
- **Předávání terminálu:** panely jsou na alternativní obrazovce, shell vlastní hlavní obrazovku. Výstup shellu jde do skutečného terminálu bajt po bajtu a klávesy (raw stdin přes `poll`) do PTY, takže emulaci dělá sám terminál: barvy, celoobrazovkové programy, scrollback. Zatímco jsou vidět panely, výstup shellu čeká v bufferu (max 4 MB).
- **Synchronizace adresáře:** před příkazem z panelů se shell přepne do adresáře panelu (` cd -- '…'`, mezera na začátku = mimo historii díky `HISTCONTROL=ignorespace` / `HIST_IGNORE_SPACE`). To proběhne ještě za zobrazených panelů. Když po `cd` hook nehlásí správný adresář, příkaz se nespustí a panely ukážou chybu. Po návratu jde aktivní panel za adresářem shellu.
- Rozepsaný řádek v shellu se před příkazem z panelů smaže (`Ctrl+E Ctrl+U`, výchozí emacs klávesy bashe i zsh).
- Shell se spustí hned se startem nearmc. Když nemůže do adresáře panelu, startuje v `$HOME`. Po `exit` se při dalším příkazu spustí nový.
- **Asociace souborů** `[[associations]]` (masky → `open`/`view`/`edit`, makra `%f %p %d %n %s %%`). Bere se první pravidlo, které má danou akci, jinak výchozí chování.
- **Fuzzy historie `Alt+F8`** přes `nucleo-matcher`: menu umí režim filtrování, nejlepší shody nahoře, šířka okna se při psaní nemění.
- **Zatím chybí:** fish a PowerShell (fish není ve vývojovém prostředí, pwsh patří k Windows), trvalý shell na Windows (ConPTY), uložení historie příkazů mezi spuštěními, vnořené shelly (`bash` uvnitř, `ssh`) hook nemají, takže z nich `Ctrl+O` nevrací. Musí se nejdřív ukončit, stejně jako v MC.

**Fáze 4 (Souborové operace) – hotovo v TUI (v0.4.0):**
- **Operační engine** v `nearmc-vfs/src/ops/`: rozhraní `Ui` (průběh, dotaz na konflikt, dotaz po chybě) a `Control` (zrušení, pauza). Engine neví nic o vykreslování. Aplikace ho pouští ve vlákně a otázky předává přes kanály. Odpověď, která nepřijde (aplikace končí), znamená Zrušit.
- **Kopie:** nový soubor přes `create_new`, přepis přes dočasné jméno a `rename`, takže přerušení nezanechá poloviční cíl. Data:
  - Linux: `FICLONE` (reflink), pak `SEEK_DATA`/`SEEK_HOLE` (řídké soubory) s `copy_file_range` po 4 MiB, jinak `read`/`write` po 1 MiB;
  - macOS: `fclonefileat`;
  - Windows a jinde: proudová kopie po blocích s průběhem. `CopyFileEx` by potřeboval `unsafe` FFI, takže zatím ne.
- **Metadata** (best effort, tiše): `lchown` (jinak aspoň skupina), xattr včetně ACL a SELinuxu, práva, časy s `utimensat` bez sledování symlinků. Windows: časy a „jen pro čtení“. Pevné odkazy ve stromu přes mapu (dev, ino), cykly symlinků přes zásobník.
- **Přesun:** `renameat2(RENAME_NOREPLACE)`, kde chybí, tak kontrola + `rename`. Napříč disky po souborech kopie + `fsync` + smazání. Adresáře se slučují, `remove_dir` jen prázdného. Změna jen velikosti písmen funguje i na Windows a macOS.
- **Konflikty:** Přepsat, Přeskočit, Přejmenovat (`název (2).přípona`), Připojit, Přepsat starší, Zrušit, vždy s „Všem dalším“. **Chyby:** Opakovat, Přeskočit, Přeskočit vše, Zrušit a náhradní řešení (koš → trvale, wipe pevného odkazu → jen smazat).
- **Mazání:** koš (crate `trash`), trvale (po položkách, s průběhem), wipe (nuly, `fsync`, zkrácení, náhodné jméno, smazání; soubory s dalšími pevnými odkazy odmítne). Dialog upozorní, že na SSD a copy-on-write discích přepsání nemusí zasáhnout všechny kopie.
- **Dialogy:** nový widget `Form` v `nearmc-ui` (texty, vstupy s historií, třístavové checkboxy, přepínače, řádky widgetů, oddělovače napojené na rámeček, tlačítka s `{ výchozím }`, zalamování). Horké klávesy `&` platí bez Alt, mimo vstupní pole.
- **Úlohy:** víc operací naráz, okno průběhu se ukáže po 300 ms, `P` pauza, `N` na pozadí (ukazatel v příkazové řádce, `F12`), `Esc` se zeptá a mezitím operaci pozastaví. `F10` s běžící operací se zeptá, operace zruší a počká, až po sobě uklidí.
- `Shift+F5`, `Shift+F6`, `Shift+F4`, `Alt+F6`, `Ctrl+A` (rozdílné hodnoty u více položek jako `[?]`, mění se jen změněné bity), `Alt+Del`, `F3` na adresáři.
- CI: Linux (fmt, clippy, testy) a matice Windows + macOS (clippy, testy). Testů je 22 pro engine a 22 v aplikaci, včetně konfliktů, chyb, pauzy a přerušení.

**Fáze 5 (Prohlížeč, náhledy, info, strom) – hotovo v TUI (v0.5.0):**
- **Crate `nearmc-viewer`** nezávislý na aplikaci: `Viewer` (stav a pohyb), `render` (kreslení do `Buffer`), `search`, `encoding`.
- **Zdroj:** bloky po 64 KiB, LRU 64 bloků (4 MiB), poziční čtení. `memmap2` nejde kvůli `unsafe_code = forbid` a u souborů, které se mění, by stejně hrozil SIGBUS. Soubory s nulovou hlášenou velikostí (`/proc`, `/sys`) se čtou celé do 16 MiB. Změna velikosti nebo času zahodí mezipaměť.
- **Řádky** se nehledají v celém souboru: od pozice se dohledá začátek řádku zpět (nejvýš 64 KiB), řádky delší se lámou. Pohyb, `End` a skok na procenta jsou proto okamžité i u souborů o velikosti GB.
- **Kódování:** vlastní tabulky 128 znaků pro 10 jednobajtových kódování, vygenerované z kodeků Pythonu (CP852 a CP437 v `encoding_rs` nejsou). Odhad: BOM → UTF-16 podle rozložení nul → binární (NUL nebo víc než 2 % řídicích znaků, otevře se v hex) → platné UTF-8 → skóre podle písmen a řídicích znaků pro kandidáty.
- **Hledání:** vzor se převede na varianty bajtů pro každý znak (velká a malá písmena v daném kódování), kandidáti přes `memchr`, okna po 1 MiB s přesahem pro hranice slov. Běží po časových dílech (15 ms na snímek) v hlavním vlákně, takže nepotřebuje zámky. 2 GB projde zhruba za čtvrt sekundy.
- **Tail:** jednou za 500 ms se zkontroluje velikost a čas souboru. Když je vidět konec, pohled jde za ním.
- **Postranní panely** (`app/sides.rs`): druhý panel může být místo souborů rychlý náhled, info nebo strom. Náhled adresáře spočítá velikost ve vlákně, info se obnovuje po 2 s (`fs4::statvfs`, `/proc/self/mountinfo`, `/proc/meminfo`). Strom načítá větve líně, souborový panel vedle jde za kurzorem a cíl kopie je adresář vybraný ve stromu.
- **Zatím chybí:** výběr a kopírování textu z prohlížeče, regulární výrazy v hledání, víc oken prohlížeče najednou (FAR `Ctrl+F6`), info o paměti na Windows a macOS.

**Fáze 6 (Hledání a pokročilé funkce) – hotovo v TUI (v0.6.0):**
- **Crate `nearmc-find`** nezávislý na aplikaci: `Criteria` (maska, obsah, velikost, datum, volby průchodu), `Matcher` (text přes `Needle` z prohlížeče, nebo `regex::bytes`), `Search` (vlákno s `ignore::WalkParallel`, výsledky ve sdíleném `Vec` pod zámkem, čítače atomicky, `Drop` hledání zruší).
- **Obsah:** první 1 MiB rozhodne o kódování (`encoding::detect`), pak se čte po 1 MiB s překryvem délky vzoru, řádky se počítají průběžně. Text v režimu „automaticky“ se hledá v odhadnutém kódování (binární soubory jako UTF-8), „všechna“ zkusí každé kódování s jiným zápisem. Regex pracuje po celých řádcích (blok se ořízne na posledním konci řádku, řádek nejvýš 8 MiB). Jiná kódování než UTF-8 se pro regex dekódují a pozice se přepočítají zpět na bajty.
- `.gitignore` platí jako v ripgrepu jen v git repozitáři. `/proc`, `/sys` a `/dev` se přeskakují, pokud hledání nezačíná uvnitř.
- **Výsledky** (`app/find.rs`): vrstva s vlastním widgetem `ListDialog` (seznam, stavové řádky, tlačítka), plní se při každém `poll`, čítače se překreslují po 150 ms. `F3` otevře prohlížeč s nálezem (`show_match`) a předá dotaz pro `Shift+F7`.
- **Dočasný panel:** `Panel::temporary` (titulek) a položky pojmenované relativní cestou, takže `panel.path.join(name)` platí všude a operace fungují beze změny. Obnova místo čtení adresáře znovu načte metadata položek ve vlákně (`local::stat_all`), zmizelé vypadnou.
- **Porovnání** (`app/compare.rs`): podle jména, velikosti a času v paměti, obsah po 1 MiB jako úloha (`ops::compare`) s oknem průběhu.
- **Uživatelské menu** (`app/usermenu.rs`): `menu.toml` přes serde, podmenu jako vrstvy menu nad sebou (kaskádovitě), dotazy `%{…}` jako řada vstupních dialogů, příkaz přes `Request::Shell` v trvalém shellu.
- **Zatím chybí:** uložení výsledků hledání do souboru, hledání v archivech (přijde s fází 7), porovnání podadresářů rekurzivně, úprava uživatelského menu přímo v menu (`Ins`/`Del` jako ve FARu), menu pro konkrétní adresář.

**Fáze 7 (VFS – archivy a SFTP) – hotovo: archivy (v0.7.0), SFTP (v0.8.0):**
- **Archivy, čtení a rozbalení – hotovo:** `nearmc-vfs/src/archive.rs`. Cesta `…/fotky.zip/2026/leden` se rozloží (`archive::split`) na soubor archivu a adresář uvnitř, takže panel, historie, `..` i titulek fungují beze změny. `LocalFs::read_dir` při neúspěchu zkusí archiv. Index členů (`HashMap` rodič → děti, implicitní adresáře, poslední záznam taru vyhrává) se drží v cache podle velikosti a času souboru.
- Formáty: zip (`zip`, deflate a bzip2), tar plain/gzip (`flate2`)/xz (`lzma-rust2`)/zstd (`ruzstd`)/bzip2 (`bzip2` nad `libbz2-rs-sys`). Vše čistý Rust, žádný C kompilátor.
- **Rozbalení** (`archive::extract`) jde přes `ops::Ctx`, takže průběh, pauza, zrušení, konflikty a chyby jsou stejné jako u kopie. Tar se čte jednou od začátku a vybraní členové se zapíšou cestou. Názvy s `..` se zahodí a nic se nezapíše přes symbolický odkaz. V aplikaci `app/archive.rs`: `F5` z archivu = rozbalení, `F3`/`Enter` = rozbalení do `$TMP/nearmc-<pid>` a prohlížeč s cestou z archivu (`Viewer::set_path`), zápisové operace hlásí „jen pro čtení“, shell běží v adresáři archivu, sleduje se soubor archivu.
- **Vytváření a přidávání – hotovo:** `archive/pack.rs`. Nový archiv se píše do `.název.nearmc-part` vedle cíle a po `sync_all` ho nahradí přejmenováním. Přidání = nový zápis: zip převezme staré členy bez rozbalení (`raw_copy_file`), tar je znovu zapíše. Konflikty jmen se vyřeší před zápisem (`Ui::conflict`), přepsané staré členy se vynechají. Komprese: gzip a bzip2 výchozí úroveň, xz preset 6, zstd nejrychlejší (`ruzstd` jiné úrovně zatím nemá; běží ve vlákně za `io::pipe`, protože svůj vstup čte sám). V aplikaci `Shift+F1` (formulář s názvem, přípona určuje formát) a `F5` do panelu v archivu (`archive::pack` s adresářem uvnitř).
- **SFTP – hotovo:** crate `nearmc-net`. Z uwterm-net zkopírované `ssh_config.rs` a `known_hosts.rs` (parking_lot nahrazen `std::sync::Mutex`), `session.rs` přepsaný: `Settings::plan` složí z configu řetěz `ProxyJump` (každý další skok jede v `direct-tcpip` kanálu předchozího), `Handler::check_server_key` ověří klíč a na neznámý se zeptá přes trait `Prompter`, přihlášení agent → klíče (heslo ke klíči přes `Prompter`) → heslo → keyboard-interactive. `remote.rs` je blokující fasáda: jeden tokio runtime pro celý proces, registr otevřených spojení podle jména, `Read`/`Write` nad soubory SFTP přes `block_on`.
- V `nearmc-vfs`: `remote.rs` (cesty `sftp://jméno/cesta`, výpis, `mkdir_all`), `ops/remote.rs` s typem `Place` (lokální cesta nebo cesta na serveru), takže jedna implementace kopie, přesunu a mazání slouží stahování, nahrávání i přenosu mezi servery. Konflikty, chyby, pauza a průběh jdou přes stejný `Ctx` jako lokální operace. OpenSSH čte argumenty `SYMLINK` obráceně proti návrhu standardu, řídíme se OpenSSH.
- V aplikaci `app/remote.rs`: `load` cesty na serveru bez spojení nejdřív připojí (vlákno, dotazy přes `Bg::HostKey`/`Bg::Secret` a odpovědní kanál; zavřený dialog = ne), menu umístění, dialog připojení, `..` z kořene serveru, směrování `F5`/`F6`/`F7`/`F8`/`F3`. Co potřebuje místní soubor (editor, spouštění, odkazy, práva, hledání, porovnání, balení), řekne, že na serveru zatím nejde. Sledování změn pro panel na serveru vypnuté (`Ctrl+R` obnoví).
- Testy proti skutečnému OpenSSH: `nearmc-net` s feature `test-server` spustí `sshd -D` s dočasným klíčem a domovem na volném portu localhostu (bez `sshd` se test přeskočí): přihlášení klíčem, dotaz na klíč, změněný klíč, ProxyJump, operace se soubory, přenosy ve VFS i celá aplikace.
- **Zbývá:** 7z, archiv v archivu, velikosti adresářů a hledání (`Alt+F7`) uvnitř archivu a na serveru, heslo k zašifrovanému zipu; na serveru `F4` (stáhnout, upravit, nahrát zpět), práva (`Ctrl+A`), odkazy, odpojení z menu, Pageant na Windows, `ProxyCommand`, certifikáty, přenos mezi archivem a serverem.

Z fáze 2 zbývá jen to, co terminál neumí: KeyBar podle držených modifikátorů a drag & drop přijdou s GPU frontendem.

Zbývá z fází 1, 3 a 4: trvalý shell na Windows (ConPTY), fish a PowerShell, `CopyFileEx` s průběhem na Windows.

### Fáze 0: Research a technický PoC (≈2 týdny), rozhodne se go/no-go
- Prostudovat FAR3 (nápovědu jako specifikaci, `far/` zdrojáky) a sepsat `docs/keymap.md` s platformovými poznámkami.
- **Spike 1:** zkopírovat renderer z uwterm, odpojit ho od `ScreenSnapshot`, vykreslit ratatui Buffer s rámečky ve winit okně na Linuxu, Windows a macOS.
- **Spike 2:** test klávesnice: česká klávesnice, Option na macu, kolize s desktopovým prostředím.
- **Spike 3:** vizuální prototyp: stejná obrazovka v pěti stylech čar (bod 5) na GPU i v TUI, výběr výchozího stylu.
- **Výstup:** potvrzená architektura a vybraný výchozí vizuální styl.

### Fáze 1: Kostra (≈2–3 týdny)
- Workspace se stejnými lints a profily jako uwterm.
- CI matice: build a testy na Linuxu, Windows a macOS.
- `core`, `ui`, `app`, `config`, `desktop`, async `Vfs` s providery `local` a `memory`.
- Dva panely, navigace šipkami, lynx-like ←/→, návrat do rodiče na původní adresář, `Tab`, `Ctrl+R`, `F10`, resize, HiDPI.
- **Výstup:** spustitelný prohlížeč adresářů na třech OS.

### Fáze 2: Plnohodnotné panely (≈3 týdny)
- Entry se všemi atributy platformy; obří adresáře se načítají na pozadí a `stat` se volá lazy.
- Režimy zobrazení (`Ctrl+1…0`) se sloupci z configu.
- Řazení (`Ctrl+F3…`) včetně přirozeného, adresáře nahoře.
- Zvýrazňování podle masek a atributů, ikony typů souborů, výchozí téma (moderní styl).
- Zkracování jmen jako FAR (`}`), správná šířka Unicode znaků.
- Výběr (`Ins`, `Shift+šipky`, `+`, `-`, `*`), počet a součet velikostí ve stavovém řádku.
- **Rychlé hledání `Alt+písmeno`.**
- `Alt+F1/F2` s platformovými zdroji, historie, zkratky adresářů, filtr, skryté soubory.
- Sledování změn (`notify`) s debounce.
- Mini-status pod panelem.
- KeyBar reagující na držené modifikátory, myš, drag & drop.
- **Výstup:** navigace na úrovni FARu.

### Fáze 3: Příkazová řádka a vestavěný terminál (≈3 týdny)
- Příkazová řádka s promptem, editací, historií (fuzzy přes nucleo) a vkládáním jmen a cest.
- **`Ctrl+O` = skutečný terminál** (nakonec bez kódu z `uwterm`: emulaci dělá sám terminál, nearmc jen předává bajty):
  - persistentní shell v PTY;
  - synchronizace adresáře shell ↔ panel přes prompt hook (bash, zsh, fish, pwsh);
  - interaktivní programy běží uvnitř.
- `cd` z příkazové řádky mění adresář panelu.
- Asociace souborů (maska → příkaz pro Enter, F3, F4), jinak systémový opener.
- F3 a F4 zatím volají externí programy.
- **Výstup: MVP.**

### Fáze 4: Souborové operace (≈4 týdny)
- Widgety dialogů ve stylu FARu (input s historií, checkbox, radio, tlačítka, `Tab` / `Shift+Tab`).
- **Job engine:** progress (aktuální soubor i celek, rychlost, ETA), pauza, zrušení, běh na pozadí.
- **F5 kopie:**
  - zachová práva, vlastníka (pokud jde), časy a xattr;
  - umí sparse soubory;
  - použije platformovou rychlou kopii (reflink, clonefile, CopyFileEx);
  - symlinky kopíruje jako linky, nebo jejich cíle;
  - zachová hardlinky ve stromu;
  - detekuje kopírování do sebe sama.
- **F6 přesun:** `rename` na stejném FS, jinak kopie + mazání. Přejmenování s `RENAME_NOREPLACE`. Zdroj se nikdy nemaže před ověřeným dokončením kopie.
- **Konflikty:** Přepsat / Přeskočit / Přejmenovat / Připojit / Přepsat starší, vždy s volbou „pro všechny“.
- **Chyby:** Opakovat / Přeskočit / Přeskočit vše / Zrušit.
- **Mazání:** F8 do koše, `Shift+Del` trvale, `Alt+Del` wipe.
- `F7`, `Shift+F5`, `Shift+F6`, `Shift+F4`, `Alt+F6`, `Ctrl+A`, velikost adresáře.
- Integrační testy na každém OS v CI.
- **Výstup:** plnohodnotný správce souborů.

### Fáze 5: Prohlížeč, náhledy, info, strom (≈3 týdny)
- **Interní F3:**
  - text a hex režim, zalamování;
  - kódování (UTF-8, CP1250, ISO-8859-2…) s autodetekcí;
  - hledání včetně hex;
  - skok na pozici;
  - soubory o velikosti GB;
  - sledování rostoucího souboru (tail).
- `Ctrl+Q` rychlý náhled, `Ctrl+L` info panel (FS, volné místo, mount), `Ctrl+T` strom.

### Fáze 6: Hledání a pokročilé funkce (≈3 týdny)
- `Alt+F7`: maska, obsah (text, regex, kódování), velikost, datum, `.gitignore`, paralelně. Výsledky v **dočasném panelu**.
- Porovnání adresářů.
- Uživatelské menu (`F2`) s makry `%f`, `%d`, `%s`…

### Fáze 7: VFS – SFTP a archivy (≈3–4 týdny)
- SFTP (kód zkopírovaný z `uwterm-net`: ssh_config, known_hosts, ProxyJump), uložené záložky v `Alt+F1`.
- Archivy jako adresáře: zip, tar.(gz|xz|zst|bz2), 7z. Nejdřív čtení a rozbalení, pak vytváření (`Shift+F1`) a přidávání.
- Kopírování mezi libovolnými VFS přes jednotné streamy.

### Fáze 8: Konfigurace, témata, i18n (≈2 týdny)
- F9 Options s okamžitým uložením, keymap profily.
- Témata = styl čar + paleta (bod 5). Styly: moderní (výchozí), minimalistický, tučný, okrajový, FAR klasik. Palety: tmavá, světlá, FAR modrá, MC, Dracula. Úprava témat v F9.
- Perzistence historií a stavu panelů mezi spuštěními.
- Čeština a angličtina.

Hotovo (rozpracované pro 0.9.0):
- Palety MC a Dracula; nastavení z F9 se ukládá hned.
- `state.toml` vedle `config.toml`: historie příkazů, adresářů a dialogů, aktivní panel, adresář pravého panelu.
- i18n bez katalogů: každý text je v kódu dvakrát, `t!("česky", "in English")` a `tf!` pro formátování (nearmc-core `i18n`). Překlad tak nemůže chybět ani zastarat. Jazyk z configu (`auto` podle `LANG`/`LC_*`, `cs`, `en`), přepínání v F9 za běhu. Názvy výchozích režimů se překládají jen při zobrazení, v configu zůstávají jako data. Test `tests/english.rs` projde obrazovky v angličtině a hlídá, že na nich není čeština.

- Profily kláves FAR a MC (`keymap.rs`): tabulka akcí s názvy pro config, klávesy jako `Stroke` (Shift u znaků je ve velikosti písmene), dvouklávesové příkazy (`Ctrl+X d`), změny v `[keys]` (prázdná akce klávesu uvolní). Dialogy, prohlížeč a základní pohyb v mapě nejsou. Klávesy, které píšou do příkazové řádky (znaky, Del, Backspace), platí jako příkazy jen při prázdné řádce. Nápověda F1 končí vygenerovaným seznamem platných kláves.

- Úprava barev palety v F9: tabulka 44 rolí (`Palette::ROLES`, `get`/`set` podle jména), změny v `[colors.<paleta>]` se kladou na vlastní barvy palety, takže každá paleta má svoje. Menu ukazuje vzorek barvy.

Fáze 8 je hotová.

### Fáze 9: GPU frontend `nearmc-desktop` (≈3 týdny)
- Terminálový frontend je hotový jako první (viz „Změna pořadí“).
- Renderer zkopírovaný z uwterm (wgpu, glyph atlas, instancované quady), winit okno na Linuxu, Windows a macOS.
- Vektorové rámečky, plynulé scrollování, HiDPI, úplné klávesové události (držené modifikátory pro KeyBar).

**Stav:**
- [x] Crate `nearmc-desktop`: atlas a fonty z uwterm. Renderer je jednodušší a každý snímek se staví z mřížky buněk aplikace (stejný `Buffer` jako v terminálu).
- [x] Rámečky a bloky (`─│┌╔╭█▀…`) se kreslí přesně na velikost buňky a navazují bez mezer v každém písmu.
- [x] winit okno: klávesy podle fyzických kláves (Ctrl+číslice na české klávesnici, Ctrl+písmeno na azbuce), myš, kolečko, HiDPI, probouzení z vláken na pozadí.
- [x] Testy bez okna: vykreslení do textury a kontrola pixelů (Linux llvmpipe, Windows DX12).
- [x] Zabudovaný terminál: emulátor `alacritty_terminal` nad dlouho žijícím shellem z `nearmc-shell`. `Ctrl+O` ukáže uživatelskou obrazovku, příkazy z panelů běží v ní a po skončení se vrátí panely. Výstup teče do emulátoru i při zobrazených panelech.
- [x] `nearmc-shell` umí na Windows PowerShell (7, jinak 5) a cmd: značka výzvy prochází přes ConPTY (jde dřív než text kolem ní), konec procesu se pozná i bez zavřeného výstupu.
- [x] F4 bez `$EDITOR`: na Windows Poznámkový blok, jinde mcedit nebo nano v terminálu okna.
- [x] Výběr textu v terminálu myší (tažení, dvojklik slovo, trojklik řádek), kopírování `Ctrl+Shift+C`, `Ctrl+Ins` a `Ctrl+C` při výběru, vkládání `Ctrl+Shift+V`, `Shift+Ins`, pravým tlačítkem (bez výběru) a prostředním. Programům, které chtějí myš (mc, htop), jdou kliky jim; výběr pak se `Shift`. V panelech `Ctrl+V` a `Shift+Ins` vkládají do příkazové řádky.
- [x] Volba shellu: `shell` v config.toml a F9 → Shell (nalezené shelly, „Jiný…“). Platí pro okno i terminál a změna platí hned.
- [x] Plynulé scrollování v okně: seznamy panelů a obrazovka shellu (kolečko, historie) dojedou na místo. Touchpad se sčítá po řádcích. Vypíná se `smooth_scroll = false`.
- [x] KeyBar podle držených modifikátorů (okno): popisky F1–F10 pro Alt, Ctrl a Shift se berou z mapy kláves, takže platí i změny v `[keys]`. Klik na KeyBar s drženým modifikátorem provede tu kombinaci. V terminálu zůstávají popisky bez modifikátorů: samotný stisk modifikátoru hlásí jen terminály s protokolem kitty.
- [x] Písmo okna: `[font]` v config.toml (family, size, line_height). F9 → Písmo nabízí nainstalovaná monospace písma, F9 → Velikost písma. Ctrl+= / Ctrl+- a Ctrl+kolečko mění velikost a ukládají ji. Položky ukazuje jen okno.
- [x] Binárky okna v Releases: každý archiv obsahuje `nearmc` i `nearmc-desktop`. Na Linuxu je okno sestavené na Ubuntu 22.04 (glibc 2.35), protože X11, Wayland a Vulkan načítá za běhu a statický musl to neumí. Na macOS je univerzální binárka přes lipo.

### Fáze 10: Editor a pluginy
- Interní editor (`ropey`): undo/redo, bloky, hledání a nahrazení, kódování, konce řádků, klávesy podle FAR editoru. Volitelně zvýraznění syntaxe.
- **Pluginy, krok 1: v Rustu, zakompilované** (crate `nearmc-plugins`):
  - traity `Command`, `VfsProvider`, `Column`, `Hook` (změna adresáře, před a po operaci);
  - pluginy jsou crates ve workspace, zapínají se cargo features a registrují při startu;
  - plná rychlost, žádná hranice API, žádný `unsafe`; vlastní funkce (archivy, SFTP, git sloupec) se píšou rovnou takhle;
  - `F11` menu pluginů.
- **Pluginy, krok 2 (volitelně, až bude poptávka po cizích pluginech): WASM** přes `wasmtime`:
  - stejné traity zpřístupněné přes WIT (component model), plugin v Rustu, C/C++, Go, Zigu…;
  - sandbox s oprávněními potvrzovanými uživatelem, pád pluginu neshodí aplikaci, jeden `.wasm` pro všechny OS;
  - cena: ~10–15 MB a složitost wasmtime, režie na hranici, údržba WIT API.
- **Nativní dynamické pluginy (`.so`/`.dll`) ne:** Rust nemá stabilní ABI (plugin by musel být přeložený stejnou verzí kompilátoru), načítání vyžaduje `unsafe` (zakázaný) a pád pluginu shodí celý program.
- Lua ani jiný skriptovací jazyk se nepoužije.

### Fáze 11: Distribuce
- **Linux:** AppImage, deb, rpm, AUR, Flatpak.
- **Windows:** exe se samoinstalací (inspirace uwterm), winget.
- **macOS:** `.app` v dmg, podepsané a notarizované, Homebrew cask.

### Milníky

| Milník | Fáze | Orientačně |
|---|---|---|
| PoC na 3 OS | 0 | ~2 týdny |
| MVP | 1–3 | ~10 týdnů |
| Plnohodnotný správce souborů (v0.1) | 4 | ~14 týdnů |
| v0.5 (prohlížeč souborů, hledání) | 5–6 | ~20 týdnů |
| v1.0 | 7–11 | ~32 týdnů |

---

## 9. Testování a kvalita

- **Lints jako v uwterm:** `unsafe_code = forbid`, `clippy::all = deny`, `pedantic = warn`, `unwrap_used` / `expect_used = deny`.
- **Core:** unit testy a `proptest` pro řazení, masky, rychlé hledání a výběr.
- **UI:** snapshot testy (`insta` + ratatui `TestBackend`) každé obrazovky a dialogu.
- **Renderer:** headless pixelové testy na GPU (inspirace `uwterm-renderer/tests/headless.rs`), včetně rámečků a všech stylů.
- **Klávesy:** testy mapování pro každý profil, česká klávesnice, macOS Option.
- **Operace:** integrační testy na skutečném FS v CI na všech třech OS. Přerušení uprostřed, zachování atributů, jména s neplatným UTF-8, symlink smyčky, chybějící práva.
- **SFTP:** integrační testy proti loopback SFTP serveru (inspirace testy v uwterm-net).
- **Výkon:** `criterion` benchmarky (načtení a seřazení 100 000+ položek, vykreslení snímku).
- **Ručně před vydáním:** testovací matice (Linux X11/Wayland, Windows 11, macOS, terminály pro TUI).

---

## 10. Rizika

1. **Rozsah:** 3 platformy krát hodně funkcí. Pořadí: Linux první, Windows a macOS v CI od fáze 1, ladění později. Editor, VFS a pluginy až po kvalitním v0.1.
2. **Správnost kopírování a přesunu:** riziko ztráty dat. Hodně testů, `RENAME_NOREPLACE`, zdroj se nemaže před ověřením.
3. **Klávesnice:** česká klávesnice, macOS Option, kolize s desktopovým prostředím, legacy terminály. Řešení: profily, záložní zkratky, diagnostika.
4. **Stroje bez GPU:** wgpu umí softwarový adaptér (llvmpipe/lavapipe na Linuxu, WARP na Windows), poslední záchrana je TUI frontend.
5. **Persistentní shell:** synchronizace adresáře přes prompt hooky se liší podle shellu (bash, zsh, fish, pwsh). Nepodporovaný shell spadne zpět na jednorázové spouštění příkazů.

---

## 11. Rozhodnutí a otevřené otázky

**Rozhodnuto:**
- Rust.
- Inspirace FARem 3 (ne far2l), kód se nepřebírá.
- Ovládání blíž FARu, lynx-like pohyb z MC.
- Samostatný projekt bez vazby na uwterm. Z uwterm jen inspirace a jednorázové kopírování kódu (GPU renderer, terminál, SFTP), žádný sdílený crate.
- Rozložení FARu s moderním vykreslením, FAR klasik (dvojité čáry, modrá) jako volitelné téma.
- Cíle: Linux, Windows, macOS. Webová verze (WASM) se nedělá.
- Pluginy: nejdřív zakompilované v Rustu přes traity, WASM (wasmtime) až pro cizí pluginy; nativní `.so` a Lua ne.
- Vývoj ve WSL v normálním terminálu: terminálový frontend první, GPU frontend potom.
- `Vfs` je synchronní trait volaný z worker vláken.

**Otevřené otázky (s doporučením):**
1. **Výchozí styl čar:** doporučen moderní (tenké linky, zaoblené rohy, ikony). Finálně se vybere podle prototypu ve fázi 0.
2. **Výchozí paleta:** doporučena tmavá moderní, FAR modrá jako alternativa.
3. **Kitty keyboard protocol ve Windows Terminalu:** ověřit (`nearmc --keys` vypíše „Kitty keyboard protocol: ano/ne“); bez něj nefungují `Ctrl+1`, `Ctrl+3` a `Ctrl+Enter`.
