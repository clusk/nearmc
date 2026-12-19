# Změny

Formát vychází z [Keep a Changelog](https://keepachangelog.com/cs/1.1.0/),
verze se řídí [sémantickým verzováním](https://semver.org/lang/cs/).

## [Nevydáno]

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

[Nevydáno]: https://github.com/clusk/nearmc/compare/v0.3.0...HEAD
[0.3.0]: https://github.com/clusk/nearmc/compare/v0.2.0...v0.3.0
[0.2.0]: https://github.com/clusk/nearmc/compare/v0.1.0...v0.2.0
[0.1.0]: https://github.com/clusk/nearmc/releases/tag/v0.1.0
