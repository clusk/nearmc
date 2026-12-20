# nearmc

Dvoupanelový správce souborů pro terminál, napsaný v Rustu. Vypadá jako
Midnight Commander nebo FAR Manager a ovládá se spíš jako FAR: rychlé hledání
**`Alt+písmeno`**, `Ctrl+1…0` pro režimy zobrazení, `Ins` pro výběr a funkční
klávesy jako ve FARu. Z Midnight Commanderu si bere rychlý pohyb šipkami ve
stylu lynx: `→` vstoupí do adresáře, `←` vrátí o úroveň výš.

![nearmc: dva panely, moderní styl, tmavá paleta, jednoduché ikony](docs/img/hero.png)

> **Stav: raná vývojová verze.** Hlavní cílovou platformou je teď terminál na
> Linuxu (vyvíjí se ve WSL s Windows Terminalem). Binárky pro Windows a macOS
> se sestavují, ale zatím nejsou vyzkoušené. Grafický frontend s vykreslováním
> přes GPU přijde později. Podrobný plán je v [PLAN.md](PLAN.md).

## Co už umí

**Panely a pohyb**
- Dva panely: `Tab` přepíná, `Ctrl+U` je prohodí, `Ctrl+R` obnoví.
- Pohyb šipkami jako v lynxu. Při návratu do nadřazeného adresáře zůstane
  kurzor na adresáři, ze kterého jste přišli.
- **Rychlé hledání `Alt+písmeno`**: znak, se kterým by nic nesedělo, se
  nepřijme; `↑`/`↓` skáčou mezi shodami.
- **10 režimů zobrazení `Ctrl+1…0`**: stručný, střední, plný, široký, podrobný,
  přípony, dlouhé názvy, vlastníci, odkazy a alternativní. Sloupce se nastavují
  stejnými kódy jako ve FARu (`N,S,DM,A,O,G`…). V úzkém panelu ubývají zprava.
- Řazení `Ctrl+F3…F7` podle názvu, přípony, času nebo velikosti. Čísla v názvech
  se řadí přirozeně (`foto2` před `foto10`) a adresáře jsou vždy nahoře.
- **Filtr panelu** s maskami, za `|` následují vyloučení: `*.rs,*.toml|build.rs`.
- Skryté soubory se přepínají `Ctrl+H`.
- **Panely se samy obnoví**, když se adresář na disku změní. Funguje to
  i na discích Windows ve WSL (`/mnt/c`), na síťových discích a ve FUSE,
  kde se změny zjišťují pravidelnou kontrolou. Když adresář zmizí, panel
  přejde do nejbližšího existujícího nadřazeného.
- `Alt+F1`/`Alt+F2`: domovský adresář, kořen, disky (ve WSL `C:`, `D:`…)
  a **oblíbené adresáře**. `Ins` přidá, `Del` odebere, `1–9` skočí.
- `Alt+F12` historie adresářů a ovládání myší.

**Výběr a operace se soubory**
- Výběr: `Ins`, `Shift+šipky`, `+` a `-` podle masky, `*` obrátí výběr.
  Ve spodním rámečku je součet vybraného.
- **`F5` kopírovat, `F6` přesunout** s oknem průběhu: aktuální soubor
  i celek, rychlost a zbývající čas. Operaci jde pozastavit, poslat na pozadí
  (`F12` ji vrátí) a přerušit.
- **Existující cíl:** zeptat se, přepsat, přeskočit, přepsat starší,
  přejmenovat na `název (2)`, připojit, vždy i „všem dalším“. Při chybě
  Opakovat, Přeskočit, Přeskočit vše nebo Zrušit.
- Kopie zachová práva, vlastníka, časy, rozšířené atributy, řídké soubory
  a pevné odkazy. Na btrfs a XFS kopíruje přes reflink, na macOS přes
  `clonefile`. Přerušená kopie nezanechá poloviční soubor a při přesunu
  se zdroj smaže až po zapsání kopie na disk.
- `Shift+F5`/`Shift+F6` kopie a přejmenování položky pod kurzorem,
  `Shift+F4` nový soubor, `F7` nový adresář (umí i `a/b/c`),
  `Alt+F6` symbolický nebo pevný odkaz, `Ctrl+A` práva.
- `F8` do koše, `Shift+Del` trvale, `Alt+Del` přepsat nulami a smazat.
- `F3` na adresáři spočítá jeho velikost.
- `F4` otevře soubor v `$EDITOR`, `Alt+F3` v `$PAGER`. `Enter` otevře soubor
  výchozí aplikací, ve WSL aplikací z Windows.
- **Asociace souborů:** pro masky jako `*.png` nebo `*.md` jde v configu
  nastavit vlastní příkaz pro `Enter`, `F3` a `F4`.

**Prohlížeč a panely s náhledem**
- **Vestavěný prohlížeč `F3`** otevře hned i soubory o velikosti několika GB.
  Čte jen bloky kolem obrazovky, nikdy ne celý soubor.
- Textový a **hex režim** (`F4`). Binární soubory se rovnou otevřou v hex.
  Zalamování po slovech (`F2`), vodorovný posun, tabulátory a široké znaky.
- **Kódování s odhadem** (`F8`): UTF-8, UTF-16 LE/BE (i bez BOM),
  Windows-1250, ISO-8859-2, CP852, Windows-1252, ISO-8859-1/15,
  Windows-1251, KOI8-R, CP866 a CP437. Češtinu v kódováních Windows, ISO
  a DOS rozezná podle četnosti písmen.
- **Hledání `F7`**: text i bajty v hex zápisu, s rozlišením velikosti písmen
  nebo bez, celá slova, pozpátku. `Shift+F7`/`Alt+F7` hledá další
  a předchozí výskyt. Hledá se po kouscích na pozadí, takže obrazovka
  nezamrzne a `Esc` hledání přeruší. 2 GB projde za zlomek sekundy.
- **Přejít na pozici** (`F5`, `Alt+F8`): `50%`, `0x1F00`, `1F00h` nebo bajty.
- **Rostoucí soubor se sleduje** jako `tail -f`, když je vidět jeho konec.
  `F6` přepne do editoru.
- **`Ctrl+Q` rychlý náhled**: druhý panel ukáže soubor pod kurzorem
  (u adresáře počet souborů a velikost, spočítané na pozadí).
- **`Ctrl+L` info panel**: připojení, zařízení, systém souborů, volné místo,
  paměť a souhrn adresáře.
- **`Ctrl+T` strom adresářů**: druhý panel jde za vybraným adresářem,
  `→`/`←` otevírají a zavírají větve. `F5` míří do adresáře vybraného
  ve stromu.

**Hledání, porovnání a uživatelské menu**
- **`Alt+F7` hledání souborů** (nový crate `nearmc-find`): masky, text
  s rozlišením velikosti písmen, celými slovy, **regulárními výrazy** nebo
  jako bajty v hex, ve zvoleném kódování (automaticky, všechna, UTF-8,
  Windows-1250, UTF-16). Dál velikost od–do a datum změny (`1.12.2026`,
  `dnes`, `7d`, `12h`), podadresáře, skryté soubory, odkazy a **`.gitignore`**.
- Prochází se souběžně na všech jádrech, výsledky přibývají za chodu
  i s nalezeným řádkem. Velké soubory se čtou po 1MiB blocích, takže stačí
  i na gigabajtové logy.
- Z výsledků: `Enter` přejde na soubor, `F3` ho otevře v prohlížeči přímo
  na nálezu (a `Shift+F7` hledá dál), `F4` v editoru. **`P` dá výsledky do
  dočasného panelu**, kde fungují všechny operace (`F5`, `F8`, výběr…)
  a `..` vede zpět do adresáře.
- **Porovnání adresářů** (`F9`): vybere, co druhý panel nemá, a podle volby
  novější soubory, soubory jiné velikosti, nebo soubory s jiným obsahem
  (ten se porovná na pozadí s oknem průběhu).
- **Archivy jako adresáře:** `Enter` na zipu nebo taru (i `.tar.gz`, `.tar.xz`,
  `.tar.zst`, `.tar.bz2`) ho otevře jako adresář, `F5` rozbalí vybrané
  do druhého panelu a `F3` zobrazí soubor z archivu. **`Shift+F1` zabalí**
  vybrané do nového archivu nebo je přidá do existujícího, `F5` do panelu
  s archivem přidává do něj.
- **SFTP:** `Alt+F1`/`Alt+F2` nabídne servery z `~/.ssh/config` a nové
  připojení (`[uživatel@]server[:port]`), funguje i `cd sftp://server/cesta`.
  Přihlásí se jako `ssh`: ssh-agent, klíče (i zašifrované, zeptá se na heslo),
  heslo; `ProxyJump` přes další servery. Neznámý klíč serveru se ukáže
  s otiskem a zapíše do `~/.ssh/known_hosts`, změněný klíč se odmítne. Na
  serveru funguje `F5`/`F6` oběma směry (i celé adresáře), `Shift+F6`, `F7`,
  `F8` a `F3`. Čistý Rust (russh), žádné `ssh` ani OpenSSL není potřeba.
- **Uživatelské menu `F2`** ze souboru `menu.toml` vedle configu (`F4` v menu
  ho otevře): klávesy, podmenu, masky, makra `%f %p %d %n %s` pro aktivní
  a `%F %P %D %N %S` pro druhý panel a dotazy `%{Otázka:výchozí}`.

**Příkazová řádka a shell**
- **Trvalý shell** (bash nebo zsh): za panely běží jeden shell po celou dobu,
  takže proměnné, aliasy, funkce i historie přežívají mezi příkazy.
  Načte se vaše `~/.bashrc` nebo `~/.zshrc`.
- **`Ctrl+O`** schová panely a ukáže shell, i s výstupem dřívějších příkazů.
  Dá se v něm normálně pracovat, `Ctrl+O` na prázdném promptu vrátí panely.
- **Adresář se synchronizuje oběma směry:** příkaz z panelů běží v adresáři
  panelu a po `cd` v shellu přejde panel za ním. Když shell do adresáře
  panelu nemůže, příkaz se nespustí a nearmc řekne proč.
- Interaktivní programy (`htop`, `vim`, `less`, `ssh`…) běží přímo v terminálu.
  Po skončení příkazu se panely vrátí samy.
- Historie: `Ctrl+E`/`Ctrl+X`. **`Alt+F8` hledá psaním (fuzzy)**: `crgts`
  najde `cargo test --workspace`.
- `Ctrl+Enter` (nebo `Ctrl+J`) vloží název pod kurzorem, `Ctrl+F` celou cestu.
- Jiné shelly (fish, sh…) a Windows zatím spouštějí každý příkaz zvlášť
  přes `$SHELL -c`.

**Vzhled**
- 5 stylů čar: moderní, minimalistický, tučný, okrajový a FAR klasik.
  Ke každému 5 palet: tmavá, FAR modrá, světlá, MC a Dracula. Vše se přepíná v `F9`
  a ukládá hned. Jednotlivé barvy palety jdou upravit v `F9` → Upravit barvy…
  (vzorek, `#rrggbb`, změna je vidět hned).
- Barvy souborů podle masek, nastavitelné v configu.
- Ikony ve dvou sadách. *Jednoduché* jsou běžné znaky, které umí každé písmo.
  *Nerd Font* potřebují písmo Nerd Font v terminálu.

## Snímky obrazovky

| | |
|---|---|
| ![Styl FAR klasik s modrou paletou](docs/img/far.png) | ![Světlá paleta, filtr a sloupce s příponou a vlastníkem](docs/img/light.png) |
| FAR klasik: dvojité čáry, modrá paleta, střední režim se dvěma sloupci | Světlá paleta, tučné čáry, filtr `[*.md,*.toml…]`, režimy přípony a vlastníci |
| ![Rychlé hledání Alt+písmeno](docs/img/quick-search.png) | ![Dialog kopírování](docs/img/copy.png) |
| Rychlé hledání `Alt+písmeno`, minimalistický styl bez rámečků | `F5`: kopírování tří vybraných fotek, volba pro existující cíle a zachování atributů |
| ![Menu umístění s oblíbenými adresáři](docs/img/locations.png) | ![Fuzzy hledání v historii příkazů](docs/img/history.png) |
| `Alt+F1`: disky a oblíbené adresáře s klávesami 1–9 | `Alt+F8`: historie příkazů, `crg` najde oba příkazy s cargem |
| ![Trvalý shell za Ctrl+O](docs/img/shell.png) | ![Okno průběhu kopírování](docs/img/progress.png) |
| `Ctrl+O`: trvalý shell; alias a proměnná z dřívějších příkazů pořád platí, po `cd src` přejde panel za shellem | Průběh velké kopie: soubor i celek, rychlost a zbývající čas, pauza a běh na pozadí; FAR klasik |
| ![Dotaz na existující cíl](docs/img/conflict.png) | ![Vestavěný prohlížeč s nalezeným slovem](docs/img/viewer.png) |
| Cíl už existuje: velikosti a data obou verzí, volba pro všechny další soubory; světlá paleta | `F3`: vestavěný prohlížeč, nalezený výskyt slova „rozpočet“, FAR klasik |
| ![Hex režim prohlížeče](docs/img/hex.png) | ![Rychlý náhled Ctrl+Q](docs/img/quickview.png) |
| Binární soubor se otevře v hex režimu | `Ctrl+Q`: rychlý náhled souboru pod kurzorem v druhém panelu |
| ![Strom adresářů Ctrl+T](docs/img/tree.png) | ![Info panel Ctrl+L](docs/img/info.png) |
| `Ctrl+T`: strom adresářů, souborový panel jde za vybraným adresářem | `Ctrl+L`: disk, volné místo, paměť a souhrn adresáře |
| ![Výsledky hledání Alt+F7 s nalezenými řádky](docs/img/find.png) | ![Výsledky hledání v dočasném panelu](docs/img/find-panel.png) |
| `Alt+F7`: hledání textu „TODO“, nalezené řádky s čísly a průběh | Výsledky hledání jako dočasný panel s relativními cestami |
| ![Porovnání adresářů s vybranými rozdíly](docs/img/compare.png) | ![Uživatelské menu F2 s podmenu](docs/img/usermenu.png) |
| Porovnání adresářů: vybrané jsou soubory, které druhý panel nemá nebo má starší | `F2`: uživatelské menu s podmenu a klávesami |
| ![Panel uvnitř archivu tar.gz](docs/img/archive.png) | ![Dialog Zabalit](docs/img/pack.png) |
| Archiv `.tar.gz` otevřený jako adresář, vybrané soubory pro rozbalení `F5` | `Shift+F1`: zabalení pěti fotek, formát podle přípony; FAR modrá paleta |
| ![Dotaz na neznámý klíč serveru](docs/img/sftp-hostkey.png) | ![Nahrání souboru na server přes SFTP](docs/img/sftp.png) |
| První připojení k serveru z `~/.ssh/config`: otisk klíče, `Enter` sám nedůvěřuje | Levý panel na serveru, `F5` z lokálního panelu soubor nahraje |

## Instalace

### Hotová binárka

Na stránce [Releases](https://github.com/clusk/nearmc/releases) jsou archivy
pro každou verzi. Od verze 0.10.0 je v každém archivu `nearmc` pro terminál
a `nearmc-desktop`, tedy samostatné okno:

| Soubor | Pro |
|---|---|
| `nearmc-vX.Y.Z-x86_64-unknown-linux-musl.tar.gz` | Linux x86_64. `nearmc` je slinkovaný staticky, běží na každé distribuci i ve WSL. `nearmc-desktop` potřebuje glibc 2.35 nebo novější (Ubuntu 22.04, Debian 12) a grafiku přes Vulkan nebo OpenGL |
| `nearmc-vX.Y.Z-x86_64-pc-windows-msvc.zip` | Windows x86_64. `nearmc-desktop.exe` se spouští dvojklikem, bez konzole |
| `nearmc-vX.Y.Z-universal-apple-darwin.tar.gz` | macOS, Apple Silicon i Intel (zatím nevyzkoušené) |
| `SHA256SUMS` | kontrolní součty |

```sh
tar xzf nearmc-v*-x86_64-unknown-linux-musl.tar.gz
install -m 755 nearmc-v*-x86_64-unknown-linux-musl/nearmc* ~/.local/bin/
```

### Ze zdrojových kódů

Potřebujete Rust 1.100 nebo novější (`rustup update`).

```sh
cargo build --release              # binárka v target/release/nearmc
cargo install --path crates/nearmc-tui   # nebo rovnou do ~/.cargo/bin
```

## Spuštění

```sh
nearmc [levý adresář] [pravý adresář]
nearmc --keys    # ukáže, jaké klávesy terminál posílá
nearmc --version
```

Úplný přehled kláves je v nápovědě pod `F1`.

### Okno (nearmc-desktop)

```sh
nearmc-desktop [levý adresář] [pravý adresář]
```

Jsou to stejné panely a klávesy v samostatném okně, kreslené přes GPU
(Vulkan, Metal, DirectX 12, případně OpenGL). Bez argumentů začíná tam, kde
jste naposled skončili, jinak v domovském adresáři.

- `Ctrl+O` ukáže zabudovaný terminál. Příkazy z příkazové řádky běží v něm,
  v jednom trvalém shellu: bash a zsh, na Windows PowerShell nebo cmd
  (`F9` → Shell).
- Text v terminálu se vybírá myší a kopíruje přes `Ctrl+Shift+C` nebo
  `Ctrl+C`, když je něco vybrané. Vkládá se přes `Ctrl+Shift+V`, `Shift+Ins`
  nebo pravým tlačítkem.
- Držený `Alt`, `Ctrl` nebo `Shift` přepne popisky na spodní liště (jako ve FAR).
- `Ctrl+=` a `Ctrl+-` (nebo `Ctrl` s kolečkem) mění velikost písma. Písmo
  se vybírá v `F9` → Písmo.

### Poznámky k Windows Terminalu

- Bez rozšířeného protokolu klávesnice nejdou některé zkratky odlišit od
  obyčejných kláves: `Ctrl+1`, `Ctrl+3`, `Ctrl+8`, `Ctrl+9` a `Ctrl+0` posílají
  číslice nebo Esc a `Ctrl+I` je totéž co `Tab`. Režimy zobrazení i filtr jsou
  proto dostupné také v menu `F9` (v menu režimů stačí stisknout číslici).
- `Alt+Enter` si bere Windows Terminal pro celou obrazovku.
- Ikony Nerd Font potřebují písmo Nerd Font **nainstalované ve Windows**
  a nastavené v profilu Windows Terminalu (třeba *CaskaydiaMono Nerd Font Mono*).
  Instalace písma do WSL nepomůže. Jednoduché ikony fungují bez instalace.

## Nastavení

Nastavení se ukládá do `~/.config/nearmc/config.toml`. Je v něm vše, co jde
změnit v `F9`, a navíc:

```toml
language = "auto"                     # auto (podle LANG) | cs | en
keymap = "far"                        # far | mc (klávesy Midnight Commanderu)
smooth_scroll = true                  # okno posouvá seznamy plynule
shell = ""                            # prázdné = $SHELL, na Windows PowerShell; jinak bash | zsh | pwsh | cmd | cesta
icons = "simple"                      # off | simple | nerd
favorites = ["/home/uzivatel/projekty", "/mnt/c/Users"]

[font]                                # jen okno (nearmc-desktop); F9 → Písmo, Ctrl+= / Ctrl+-
family = "JetBrains Mono"             # bez family první z Cascadia Mono, Consolas, Menlo…
size = 14                             # body, krát měřítko displeje
line_height = 1.25

[[views]]                             # 10 režimů, pořadí = Ctrl+1 … Ctrl+0
name = "Plný"
columns = "N,S,D,T"                   # N název, S velikost, D datum, T čas,
widths = "0,8,8,5"                    # DM/DC/DA změněno/vytvořeno/přístup,
                                      # A práva, O vlastník, G skupina,
                                      # LN počet odkazů, X přípona; 0 = pružný

[[highlight]]                         # první vyhovující pravidlo vyhrává
masks = "*.rs,*.toml"
color = "#f0a050"                     # nebo role palety: archive, media, doc, code…

[[associations]]                      # Enter, F3 a F4 podle masky
masks = "*.png,*.jpg,*.webp"
open = "feh %f"                       # %f název, %p celá cesta, %d adresář,
view = "chafa %p"                     # %n název bez přípony, %s vybrané
                                      # soubory, %% znak %
[[associations]]
masks = "*.md"
view = "glow -p %f"                   # co pravidlo nemá, dodá další pravidlo
edit = "code %f"                      # nebo výchozí chování

[colors.dark]                         # vlastní barvy palety (F9 → Upravit barvy…)
dir = "#ffcc00"                       # role: dir, exec, archive, cursor_bg,
panel_bg = "#101418"                  # dialog_bg… (seznam v F9)

[keys]                                # změny kláves k profilu
"Ctrl+T" = "find"                     # klávesa → akce
"Ctrl+X d" = "compare"                # dvě klávesy po sobě
"Shift+F8" = ""                       # klávesa nedělá nic
```

Klávesy panelů jsou ve dvou profilech, přepínají se v `F9` → Klávesy.
*FAR*: `Alt+písmeno` hledá, `F8` přesouvá do koše. *MC*: hledá `Ctrl+S`,
`F8` maže trvale, `Ctrl+X` zahajuje dvouklávesové příkazy (`Ctrl+X d`
porovnání, `Ctrl+X c` atributy, `Ctrl+X s` odkaz), `Alt+O`/`Alt+I` posílá
druhý panel do adresáře pod kurzorem nebo do stejného adresáře. Klávesy
platné právě teď, i se změnami z `[keys]`, jsou na konci nápovědy `F1`
spolu s názvy akcí pro config.

Uživatelské menu `F2` je v `~/.config/nearmc/menu.toml`. Když soubor chybí,
`F4` v menu ho vytvoří s ukázkovými položkami:

```toml
[[item]]
key = "a"
label = "Zabalit vybrané do archivu"
command = "tar czvf %{Jméno archivu:archiv.tar.gz} %s"

[[item]]
key = "x"
label = "Rozbalit archiv ZIP"
masks = "*.zip"                       # jen když soubor pod kurzorem sedí
command = "unzip %f"

[[item]]
key = "g"
label = "Git"                         # podmenu
[[item.items]]
key = "s"
label = "Stav"
command = ["git status", "git stash list"]   # řádky se spustí po sobě
```

## Plán vývoje

- [x] **Fáze 1:** kostra, dva panely, rychlé hledání, základní operace (v0.1.0)
- [x] **Fáze 2:** plnohodnotné panely: režimy zobrazení, filtr, sledování změn,
      oblíbené, zvýrazňování, ikony (v0.2.0)
- [x] **Fáze 3:** příkazová řádka a shell: trvalý shell za `Ctrl+O`,
      synchronizace adresáře mezi shellem a panelem, interaktivní programy,
      fuzzy historie, asociace souborů (v0.3.0)
- [x] **Fáze 4:** souborové operace naplno: dialogy konfliktů a chyb
      („všem dalším“), zachování vlastníka, časů a xattr, řídké soubory,
      rychlá kopie (reflink), pauza, běh na pozadí, odkazy, atributy (v0.4.0)
- [x] **Fáze 5:** interní prohlížeč (text, hex, kódování, hledání, velké
      a rostoucí soubory), rychlý náhled, info panel, strom (v0.5.0)
- [x] **Fáze 6:** hledání souborů `Alt+F7` s dočasným panelem, porovnání
      adresářů, uživatelské menu `F2` (v0.6.0)
- [x] **Fáze 7:** archivy jako adresáře: procházení, rozbalení, vytváření
      a přidávání (v0.7.0); SFTP s ~/.ssh/config, agentem, klíči
      a ProxyJump (v0.8.0)
- [x] **Fáze 8:** nastavení v `F9`, další palety, čeština i angličtina, profily kláves (v0.9.0)
- [x] **Fáze 9:** okno `nearmc-desktop` s GPU pro Linux, Windows a macOS se zabudovaným terminálem,
      výběrem textu, volbou shellu, plynulým posouváním a nastavením písma
- [ ] **Fáze 10:** interní editor, pluginy v Rustu (později i ve WASM)
- [ ] **Fáze 11:** balíčky: deb, rpm, AUR, Flatpak, winget, Homebrew

## Verze a vydávání

Verze se řídí [sémantickým verzováním](https://semver.org/lang/cs/) a tagy
`vX.Y.Z`. Do verze 1.0 platí: každá dokončená fáze zvedne minor verzi
(`0.3.0`), opravy chyb patch verzi (`0.3.1`). Změny jsou v [CHANGELOG.md](CHANGELOG.md).

Vydání nové verze:

1. Zvednout `version` v `Cargo.toml` a doplnit sekci do `CHANGELOG.md`.
2. Commitnout, pak `git tag -a vX.Y.Z -m "nearmc vX.Y.Z"` a `git push --follow-tags`.
3. GitHub Actions ([release.yml](.github/workflows/release.yml)) sestaví
   binárky pro Linux, Windows a macOS a zveřejní release s poznámkami
   z CHANGELOGu. Když tag neodpovídá verzi v `Cargo.toml`, vydání se nezaloží.

## Vývoj

```sh
cargo test --workspace
cargo clippy --workspace --all-targets
cargo fmt --all
```

| Crate | Obsah |
|---|---|
| `nearmc-core` | model panelu, řazení, masky, režimy zobrazení; bez I/O |
| `nearmc-vfs` | souborové systémy, archivy, SFTP, operace se soubory, sledování změn |
| `nearmc-net` | SSH a SFTP: ssh_config, known_hosts, agent, klíče, ProxyJump; blokující rozhraní |
| `nearmc-ui` | vykreslování do bufferu, témata, dialogy |
| `nearmc-viewer` | prohlížeč: čtení po blocích, kódování, hledání, hex |
| `nearmc-find` | hledání souborů: souběžný průchod, `.gitignore`, obsah, regex |
| `nearmc-app` | logika aplikace, nezávislá na frontendu |
| `nearmc-shell` | trvalý shell v pseudoterminálu, prompt hook pro bash a zsh |
| `nearmc-tui` | terminálový frontend (crossterm) |

Kód nepoužívá `unsafe` a clippy běží v přísném režimu (`unwrap` i `expect`
jsou mimo testy zakázané). Inspirace pochází z FAR Manageru 3 a Midnight
Commanderu, z jejich kódu se nic nepřebírá.

## Licence

[0BSD](LICENSE) (Zero-Clause BSD): kód můžete používat, upravovat a šířit
k jakémukoli účelu, i komerčně, bez povinnosti uvádět autora nebo licenci.
