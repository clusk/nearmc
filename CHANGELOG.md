# Změny

Formát vychází z [Keep a Changelog](https://keepachangelog.com/cs/1.1.0/),
verze se řídí [sémantickým verzováním](https://semver.org/lang/cs/).

## [Nevydáno]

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

[Nevydáno]: https://github.com/clusk/nearmc/compare/v0.5.0...HEAD
[0.5.0]: https://github.com/clusk/nearmc/compare/v0.4.1...v0.5.0
[0.4.1]: https://github.com/clusk/nearmc/compare/v0.4.0...v0.4.1
[0.4.0]: https://github.com/clusk/nearmc/compare/v0.3.0...v0.4.0
[0.3.0]: https://github.com/clusk/nearmc/compare/v0.2.0...v0.3.0
[0.2.0]: https://github.com/clusk/nearmc/compare/v0.1.0...v0.2.0
[0.1.0]: https://github.com/clusk/nearmc/releases/tag/v0.1.0
