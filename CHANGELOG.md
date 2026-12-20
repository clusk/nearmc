# Změny

Formát vychází z [Keep a Changelog](https://keepachangelog.com/cs/1.1.0/),
verze se řídí [sémantickým verzováním](https://semver.org/lang/cs/).

## [Nevydáno]

## [0.10.0] – 2026-12-20

Fáze 9: okno `nearmc-desktop` kreslené přes GPU.

### Přidáno
- **Okno `nearmc-desktop`** pro Linux, Windows a macOS (wgpu a winit).
  Panely, dialogy i klávesy jsou stejné jako v terminálu. Rámečky se kreslí
  přesně na buňku v každém písmu. Klávesy se berou podle fyzických kláves,
  takže `Ctrl+číslice` funguje i na české klávesnici. Funguje HiDPI. Archivy
  ve vydání obsahují vedle `nearmc` i `nearmc-desktop`.
- **Zabudovaný terminál** (`Ctrl+O`) nad trvalým shellem. Příkazy z panelů
  běží v něm a po skončení se vrátí panely.
- **PowerShell a cmd** na Windows, i v terminálové verzi.
- **Výběr textu** myší (slovo dvojklikem, řádek trojklikem), kopírování
  a vkládání do terminálu i do příkazové řádky. Programům, které chtějí myš,
  jdou kliky jim.
- **Volba shellu** v `F9` → Shell a v configu `shell`.
- **Plynulé posouvání** seznamů a historie terminálu (`smooth_scroll`).
- **Popisky spodní lišty podle drženého modifikátoru** (Alt, Ctrl, Shift).
  Berou se z mapy kláves včetně změn v `[keys]`.
- **Písmo okna** v `F9` → Písmo a Velikost písma, `Ctrl+=` a `Ctrl+-`,
  v configu `[font]`.
- Na Windows nabídka umístění ukazuje disky, domovský adresář je
  `USERPROFILE` a okno začíná ve složce z minula.

### Opraveno
- Spodní lišta ukazuje popisky podle skutečné mapy kláves, takže klávesa
  uvolněná v `[keys]` už nemá popisek.

## [0.9.0] – 2026-12-20

Fáze 8: nastavení, palety a jejich barvy, paměť mezi spuštěními, angličtina, profily kláves.

### Přidáno
- **Angličtina.** `F9` → „Jazyk · Language“: podle systému (`LANG`;
  prázdné, `C` a `POSIX` znamenají češtinu), čeština, angličtina. Přeložené
  je celé rozhraní včetně nápovědy, prohlížeče, chybových hlášek
  a výchozího uživatelského menu. V configu `language = "auto" | "cs" | "en"`.
- **Palety MC a Dracula**, celkem pět.
- **Paměť mezi spuštěními** v `~/.config/nearmc/state.toml`: historie
  příkazů, adresářů obou panelů a polí v dialozích, aktivní panel a adresář
  pravého panelu (levý začíná tam, kde stojí shell).

- **Profily kláves FAR a MC** (`F9` → Klávesy, v configu `keymap`).
  MC: `Ctrl+S` hledá, `F8` maže, dvouklávesové `Ctrl+X d/c/s/l/i/q/j/p`,
  `Alt+?` hledání souborů, `Alt+O`/`Alt+I` druhý panel, `Alt+.` skryté.
- **Úprava barev palety** v `F9` → Upravit barvy…: 44 rolí se vzorkem
  a kódem `#rrggbb`, změna je vidět a uložená hned, zvlášť pro každou paletu
  (`[colors.dark]`, `[colors.far_blue]`…). „Vrátit výchozí barvy“ změny zruší.
- **Vlastní klávesy** v `[keys]`: `"Ctrl+T" = "find"`, `"Ctrl+X d" = "compare"`,
  `"F8" = ""`. Chyby v nich se ukážou po spuštění. Platné klávesy jsou
  na konci nápovědy `F1` a v nápovědách menu `F9`.

### Změněno
- Nastavení z `F9` se ukládá hned po výběru, ne až při ukončení.

## [0.8.0] – 2026-12-20

Fáze 7, druhý krok: SFTP.

### Přidáno
- **Panel na SFTP serveru.** `Alt+F1`/`Alt+F2` nabízí servery
  z `~/.ssh/config` (včetně `Include`) a „Nové připojení SFTP…“
  (`[uživatel@]server[:port][/adresář]`). Funguje i `cd sftp://server/cesta`
  a oblíbené adresáře na serveru. Cesty v panelu mají tvar
  `sftp://server/cesta`, `..` v kořeni serveru vede zpět na disk.
- Přihlášení jako u `ssh`: klíče z ssh-agenta, soubory klíčů (`IdentityFile`,
  jinak `id_ed25519`, `id_ecdsa`, `id_rsa`, u zašifrovaného se zeptá na heslo),
  heslo a keyboard-interactive. Heslo se píše do pole s tečkami.
  `HostName`, `User`, `Port` a `ProxyJump` (i řetěz skoků) z configu platí.
- **Klíč serveru** se ověří proti `~/.ssh/known_hosts` (i hashované
  záznamy a `@revoked`). Neznámý se ukáže s otiskem SHA256 a po potvrzení
  se zapíše; `Enter` sám nedůvěřuje. Změněný klíč spojení odmítne.
- Na serveru: **`F5`/`F6` oběma směry** i mezi dvěma servery, celé
  adresáře, symbolické odkazy, dotazy na existující soubory (i připojení
  na konec), časy a práva. Přepsaný soubor se nahradí až po úplném přenosu.
  Přesun v rámci serveru je přejmenování. **`Shift+F6`**, **`F7`** (i `a/b/c`),
  **`F8`** (trvale, server nemá koš) a **`F3`** (stáhne do dočasného adresáře
  a otevře v prohlížeči). Rychlý náhled ukáže poznámku místo obsahu.
- Spojení zůstávají otevřená až do konce programu; spadlé se při dalším
  vstupu naváže znovu. Příkazy z panelu na serveru běží v domovském adresáři.
- Nový crate `nearmc-net` (russh s ring, russh-sftp), čistý Rust: bez `ssh`,
  OpenSSL i CMake.

### Opraveno
- `F5`/`F6` na souboru archivu (např. `fotky.zip`) ho rozbalilo místo
  zkopírování a při přesunu nechalo originál na místě. Teď se archiv
  kopíruje a přesouvá jako každý jiný soubor (chyba z 0.7.0).

## [0.7.0] – 2026-12-20

Fáze 7, první krok: archivy jako adresáře, jejich vytváření a přidávání.

### Přidáno
- **Archivy jako adresáře:** `Enter` (nebo `Ctrl+PgDn`) na zip a tar,
  i komprimovaném gzipem, xz, zstd nebo bzip2 (`.tar.gz`, `.tgz`,
  `.tar.xz`, `.tar.zst`, `.tar.bz2`…, také `.jar` a `.apk`), otevře archiv
  jako adresář. `..` vede zpět a kurzor zůstane na archivu. Seznam se čte
  na pozadí jen jednou, nic se dopředu nerozbaluje a změněný archiv se
  načte znovu sám. Funguje i `cd` do archivu z příkazové řádky.
- Uvnitř archivu: velikosti, časy a práva členů, symbolické odkazy
  (i na adresáře v archivu, dají se otevřít), adresáře bez vlastního záznamu
  mají čas nejnovějšího obsahu.
- **`F5` rozbalí** vybrané soubory a adresáře do druhého panelu s oknem
  průběhu, pauzou a dotazy na existující soubory jako u kopírování.
  Přepsaný soubor se nahradí až po úplném rozbalení. Ze zipu i taru se
  obnoví časy a práva (bez setuid), symbolické a pevné odkazy.
- **`F3`/`Enter` na souboru v archivu** ho rozbalí do dočasného adresáře
  a otevře v prohlížeči pod jménem z archivu. Kopie se po skončení smažou.
- Příkazy z panelu v archivu běží v adresáři s archivem.
- **`Shift+F1` zabalí** vybrané soubory a adresáře do archivu vedle nich.
  Formát se pozná z přípony (`.zip`, `.tar.gz`, `.tar.xz`, `.tar.zst`,
  `.tar.bz2`, `.tar`), dialog nabídne název podle položky a naposledy
  použitou příponu. Do existujícího archivu se přidává; na soubory stejného
  jména se zeptá (přepsat, přeskočit, přepsat starší, přejmenovat na
  `název (1).txt`).
- **`F5` do panelu s archivem** přidá soubory přímo do adresáře v archivu.
  Přesun (`F6`) do archivu ani jiné změny uvnitř archivu nejdou, nearmc
  řekne proč.
- Zachovají se časy, práva a symbolické odkazy. Archiv se zapisuje do
  dočasného souboru vedle a původní nahradí až hotový, takže chyba ani
  zrušení existující archiv nepoškodí. Zip si při přidávání nechá původní
  komprimovaná data, tar se přepíše. Archivy otevře `tar`, `unzip`, `xz`
  i `zstd`.

### Opraveno
- Testy na Windows čekaly v relativních cestách `/` místo `\`.

### Bezpečnost
- Názvy členů, které by vedly mimo cíl (`..`, absolutní cesty), se
  vynechají. Rozbalování nepůjde přes symbolický odkaz, který se právě
  rozbalil. Zašifrované soubory ze zipu se nerozbalí (zatím bez hesla).
- Archivy čte jen kód v Rustu (žádné knihovny v C), takže se stejně
  sestaví na Linuxu, Windows i macOS.

## [0.6.0] – 2026-12-20

Fáze 6: hledání souborů, porovnání adresářů a uživatelské menu.

### Přidáno
- **`Alt+F7` hledání souborů** (nový crate `nearmc-find`): masky (i více
  a s vyloučením za `|`), text s rozlišením velikosti písmen, celými slovy,
  regulárním výrazem nebo jako bajty v hex, v kódování automaticky podle
  souboru, ve všech kódováních, nebo v UTF-8, Windows-1250 či UTF-16 LE.
  Velikost od–do (`10K`, `5M`, `1,5 GB`), datum změny od–do (`1.12.2026`,
  `2026-12-01 14:30`, `dnes`, `včera`, `7d`, `12h`), podadresáře, skryté
  soubory, následování odkazů, hledání i adresářů a **`.gitignore`**
  (v git repozitářích). Dialog si pamatuje volby a historii polí.
- Prochází se souběžně (crate `ignore`), obsah se čte po 1MiB blocích
  s překryvem, takže se najde i text na hranici bloků. `/proc`, `/sys`
  a `/dev` se přeskakují, pokud hledání nezačíná v nich.
- **Okno výsledků** se plní za chodu: cesta a nalezený řádek s číslem,
  průběžně prohledaný adresář, počet souborů, přečtené bajty a čas.
  `Enter` přejde na soubor, `F3` otevře prohlížeč na nálezu ve správném
  kódování (`Shift+F7` hledá dál), `F4` editor, `N` nové hledání, `S` stop.
- **Dočasný panel** (`P` ve výsledcích): nalezené soubory jako panel
  s relativními cestami. Funguje v něm kopírování, mazání, výběr, rychlý
  náhled i velikosti adresářů, `Ctrl+R` a změny na disku obnoví údaje,
  `..` vede zpět do adresáře.
- **Porovnání adresářů** (`F9`): vybere soubory, které druhý panel nemá,
  a podle volby novější, jinak velké nebo s jiným obsahem (ten se porovná
  na pozadí s oknem průběhu). Volitelně i chybějící adresáře.
- **Uživatelské menu `F2`** z `menu.toml` vedle configu: klávesy, podmenu,
  masky souborů, víceřádkové příkazy, makra `%f %p %d %n %s` a `%F %P %D
  %N %S` pro druhý panel, dotazy `%{Otázka:výchozí}`. `F4` v menu soubor
  otevře (a poprvé ho vytvoří s ukázkovými položkami).
- `F9` nabízí hledání, porovnání a uživatelské menu.

### Změněno
- Popisky ve formulářích mají horké klávesy, které přesunou kurzor do pole
  za nimi; vstupní pole umí stát v řádku vedle jiných prvků.
- Podmenu se kreslí kaskádovitě vpravo dole od nadřazeného menu.

## [0.5.0] – 2026-12-20

Fáze 5: prohlížeč, rychlý náhled, info panel a strom.

### Přidáno
- **Vestavěný prohlížeč `F3`** (nový crate `nearmc-viewer`): soubory
  libovolné velikosti se čtou po 64KiB blocích s mezipamětí, nikdy celé.
  Soubory s nulovou hlášenou velikostí (`/proc`) se načtou do paměti.
- Textový a **hex režim** (`F4`), zalamování po slovech (`F2`), vodorovný
  posun, tabulátory, široké znaky a kombinující diakritika. Binární soubory
  se otevřou rovnou v hex.
- **Kódování** (`F8`): UTF-8, UTF-16 LE/BE, Windows-1250, ISO-8859-2, CP852,
  Windows-1252, ISO-8859-1, ISO-8859-15, Windows-1251, KOI8-R, CP866
  a CP437. **Odhad kódování** podle BOM, rozložení nul (UTF-16), platnosti
  UTF-8 a četnosti písmen.
- **Hledání** (`F7`): text nebo bajty v hex zápisu, velikost písmen, celá
  slova, pozpátku. `Shift+F7` a `Alt+F7` další a předchozí výskyt. Hledá se
  po kouscích na pozadí s ukazatelem průběhu, `Esc` přeruší.
- **Přejít na pozici** (`F5`, `Alt+F8`): `50%`, `0x1F00`, `1F00h`, `$1F00`
  nebo desítkově.
- **Sledování rostoucího souboru:** když je vidět konec, prohlížeč jde
  za novými řádky jako `tail -f`.
- `F6` v prohlížeči přepne do editoru, `F1` nápověda prohlížeče.
- **`Ctrl+Q` rychlý náhled** v druhém panelu: soubor pod kurzorem
  (procházení šipkami, `F2`, `F4`), u adresáře počet souborů a velikost
  spočítané na pozadí.
- **`Ctrl+L` info panel:** připojení, zařízení, systém souborů, velikost
  a volné místo disku, paměť a swap, souhrn adresáře.
- **`Ctrl+T` strom adresářů:** souborový panel vedle jde za vybraným
  adresářem, `→`/`←` otevírají a zavírají větve, `Enter` přejde do panelu.
  `F5`/`F6` a odkazy míří do adresáře vybraného ve stromu.
- Myš v prohlížeči a v postranních panelech: kolečko posouvá, klik vybere
  řádek stromu, lišta funkčních kláves reaguje na kliknutí.

### Změněno
- `F3` otevírá soubory ve vestavěném prohlížeči. `$PAGER` je na `Alt+F3`
  (asociace souborů pro `F3` platí dál).

## [0.4.1] – 2026-12-20

Opravy pro macOS a Windows: testy v CI teď běží i tam.

### Opraveno
- macOS: panel po prvním příkazu nepřejde z `/var/…` na `/private/var/…`
  (shell dostane cestu tak, jak ji zná panel).
- macOS: kopie bez zachování atributů dostane vlastní čas. Klon
  (`clonefile`) do ní dřív přenesl čas zdroje.
- Windows: sloupec práv ukazuje `rw-r--r--`, u souborů jen pro čtení
  `r--r--r--`, místo `rwxrwxrwx` u všeho.
- CI: testy na Windows a macOS doběhnou všechny, i když některý selže.

## [0.4.0] – 2026-12-19

Fáze 4: souborové operace.

### Přidáno
- **Dialogy ve stylu FARu:** vstupní pole s historií (`Ctrl+↓`), zaškrtávací
  pole (i třístavová), přepínače, tlačítka, `Tab` mezi prvky,
  zvýrazněná písmena jako horké klávesy.
- **Okno průběhu:** aktuální soubor i celek, počty a velikosti, rychlost,
  zbývající čas. Operaci jde pozastavit (`P`), poslat na pozadí (`N`)
  a přerušit (`Esc`, mezitím čeká). Rychlé operace okno vůbec neukážou.
- Operace na pozadí jsou vidět vpravo v příkazové řádce, `F12` je vrátí.
  `F10` se při běžící operaci zeptá a operaci před koncem čistě přeruší.
- **Kopírování a přesun (`F5`, `F6`)** s volbou, co dělat s existujícím
  cílem: ptát se, přepsat, přeskočit, přepsat starší, přejmenovat, připojit.
  Volby si dialog pamatuje, cíle mají historii. Lomítko na konci cíle
  znamená „do adresáře“.
- **Dotaz na existující cíl** s velikostmi a daty obou souborů a volbou
  „Všem dalším“. Přejmenování nabídne volné jméno `název (2).přípona`.
- **Dialog chyby:** Opakovat, Přeskočit, Přeskočit vše, Zrušit a podle
  situace i náhradní řešení (koš nejde → smazat trvale).
- Kopie zachová práva, vlastníka (když to jde), časy a rozšířené atributy
  (ACL, SELinux). Řídké soubory zůstanou řídké, pevné odkazy ve stromu
  zůstanou pevnými odkazy, symbolické odkazy se kopírují jako odkazy
  (nebo jejich obsah, když se zaškrtne). Na btrfs a XFS se použije reflink,
  na macOS `clonefile`.
- `Shift+F5` kopie a `Shift+F6` přejmenování položky pod kurzorem,
  `Shift+F4` nový soubor v editoru.
- `Alt+F6` odkaz: symbolický, symbolický relativní, pevný.
- `Ctrl+A` atributy: práva `rwx`, setuid, setgid, sticky, i pro více
  položek naráz (rozdílné hodnoty jako `[?]`) a rekurzivně. Mění se jen to,
  na co uživatel sáhl. Na Windows jen „jen pro čtení“.
- `Alt+Del` přepíše soubory nulami a smaže je, včetně názvů.
- `F3` na adresáři spočítá jeho velikost (i velikost označených adresářů)
  a ukáže ji v panelu.
- CI testuje i na Windows a macOS.

### Změněno
- Přesun v rámci jednoho disku je jen přejmenování. Napříč disky se každý
  soubor nejdřív zkopíruje, zapíše na disk a teprve pak se zdroj smaže.
  Adresáře se slučují, zdrojový adresář zmizí, jen když je prázdný.
- Přepisovaný soubor se zapíše vedle pod dočasným jménem a teprve pak
  nahradí původní, takže přerušení nikdy nezanechá poloviční cíl.
- Chybové hlášky jsou česky (nedostatečná oprávnění, plný disk…).

## [0.3.0] – 2026-12-19

Fáze 3: příkazová řádka a shell.

### Přidáno
- **Trvalý shell** (bash, zsh) v pseudoterminálu: proměnné, aliasy a `cd`
  přežívají mezi příkazy, načte se vlastní `~/.bashrc` nebo `~/.zshrc`.
- `Ctrl+O` ukáže shell i s výstupem dřívějších příkazů. Dá se v něm
  pracovat, `Ctrl+O` na prázdném promptu vrátí panely.
- Adresář se synchronizuje oběma směry. Příkaz z panelů běží v adresáři
  panelu, po `cd` v shellu panel přejde za ním. Když shell do adresáře
  nemůže, příkaz se nespustí a ukáže se proč.
- Interaktivní programy (`vim`, `less`, `htop`, `ssh`…) běží přímo
  v terminálu. Po skončení příkazu se panely vrátí samy.
- **Asociace souborů** v configu (`[[associations]]`): vlastní příkaz pro
  `Enter`, `F3` a `F4` podle masky, s makry `%f %p %d %n %s %%`.
- **`Alt+F8` hledá v historii psaním** (fuzzy, nejlepší shody nahoře).

### Změněno
- Rozepsaný řádek v shellu se před příkazem z panelů smaže, takže se
  příkazy neslepí.
- Jiné shelly než bash a zsh a Windows dál spouštějí každý příkaz zvlášť
  přes `$SHELL -c`.
- Licence je nově [0BSD](LICENSE) místo „MIT nebo Apache-2.0“: kód jde
  použít k čemukoli bez povinnosti uvádět autora. Soubor `LICENSE` je
  i v archivech vydání.

## [0.2.0] – 2026-12-19

Fáze 2: plnohodnotné panely.

### Přidáno
- 10 režimů zobrazení `Ctrl+1…0` se sloupci nastavitelnými jako ve FARu:
  název, velikost, datum a čas, změněno/vytvořeno/přístup, práva, vlastník,
  skupina, počet odkazů, přípona; více sloupců s názvy vedle sebe.
- Filtr panelu (`F9`, `Ctrl+I`) s maskami a vylučováním za `|`.
- Automatické obnovení panelů při změně na disku. Na discích Windows ve WSL,
  síťových discích a FUSE se změny zjišťují pravidelnou kontrolou. Smazaný
  adresář panel opustí do nejbližšího existujícího nadřazeného.
- Oblíbené adresáře v `Alt+F1`/`Alt+F2` (`Ins` přidá, `Del` odebere, `1–9` skočí).
- Barvy souborů podle masek z configu.
- Ikony ve dvou sadách: jednoduché (běžné znaky) a Nerd Font.
- Vlastník a skupina, čas vytvoření a posledního přístupu.
- README se snímky obrazovky a automatická vydání binárek pro Linux,
  Windows a macOS.

### Změněno
- Řazení podle přípony je asi pětkrát rychlejší (100 000 souborů za 44 ms).
- Menu mají horké klávesy a hledání písmenem začíná shora.
- V configu je `icons` teď `off`, `simple` nebo `nerd`; staré `true`/`false`
  se načte jako dřív.

## [0.1.0] – 2026-12-19

První funkční prototyp v terminálu.

### Přidáno
- Dva panely, stručný/střední/plný režim, přirozené řazení, skryté soubory.
- Pohyb šipkami ve stylu lynx, rychlé hledání `Alt+písmeno`.
- Výběr (`Ins`, `Shift+šipky`, `+ - *` s maskami) se součty.
- Kopírování a přesun na pozadí s průběhem, nový adresář, přejmenování,
  mazání do koše i trvale.
- Příkazová řádka s historií, `Ctrl+O`, `F3`/`F4` přes `$PAGER`/`$EDITOR`.
- Menu umístění s disky (ve WSL `C:`, `D:`…), historie adresářů, myš.
- Pět stylů čar a tři palety, nápověda `F1`, uložení nastavení.

[Nevydáno]: https://github.com/clusk/nearmc/compare/v0.10.0...HEAD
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
