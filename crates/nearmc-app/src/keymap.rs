//! Which key does what in the panels: a profile (FAR or MC) and the user's
//! changes from `[keys]` in the configuration.
//!
//! ```toml
//! keymap = "mc"
//! [keys]
//! "Ctrl+T" = "tree"        # a key for an action
//! "Ctrl+X d" = "compare"   # two keys in a row
//! "Shift+F8" = ""          # nothing
//! ```
//!
//! Dialogs, the viewer and the basic motion (arrows, Enter, typing into the
//! command line) are not part of the map.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::fmt;

use nearmc_core::{t, tf};
use serde::{Deserialize, Serialize};

use crate::keys::{Key, KeyCode};

/// A built-in set of keys.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Profile {
    /// FAR Manager: Alt+letter searches, F8 moves to the trash.
    #[default]
    Far,
    /// Midnight Commander: Ctrl+S searches, `Ctrl+X` starts two-key
    /// commands, F8 deletes.
    Mc,
}

impl Action {
    /// A few letters for the key bar.
    #[must_use]
    pub fn short(self) -> String {
        let (cs, en) = match self {
            Self::Help => ("Pomoc", "Help"),
            Self::UserMenu => ("Menu", "Menu"),
            Self::View => ("Zobraz", "View"),
            Self::ViewExternal => ("ExtZob", "ExtVw"),
            Self::Edit => ("Uprav", "Edit"),
            Self::EditExternal => ("ExtUpr", "ExtEd"),
            Self::NewFile => ("NovSb", "NewFil"),
            Self::Copy => ("Kopír.", "Copy"),
            Self::CopyAs => ("Kopie", "CopyAs"),
            Self::Move => ("Přesun", "RenMov"),
            Self::Rename => ("Přejm.", "Rename"),
            Self::Link => ("Odkaz", "Link"),
            Self::Mkdir => ("NovSl", "MkFold"),
            Self::Trash | Self::Delete => ("Smazat", "Delete"),
            Self::Wipe => ("Přepis", "Wipe"),
            Self::Options => ("Nastav", "Option"),
            Self::Quit => ("Konec", "Quit"),
            Self::Pack => ("Zabal", "Pack"),
            Self::Find => ("Hledat", "Find"),
            Self::CommandHistory => ("HistPř", "CmdHst"),
            Self::DirHistory => ("HistAd", "FldHst"),
            Self::LocationLeft => ("Levý", "Left"),
            Self::LocationRight => ("Pravý", "Right"),
            Self::Hotlist => ("Místa", "Places"),
            Self::SortName => ("Název", "Name"),
            Self::SortExtension => ("Přípon", "Extens"),
            Self::SortTime => ("Čas", "Time"),
            Self::SortSize => ("Velik.", "Size"),
            Self::Unsorted => ("Neřad.", "Unsort"),
            Self::Jobs => ("Úlohy", "Jobs"),
            Self::Plugins => ("Plugin", "Plugin"),
            Self::Attributes => ("Atrib.", "Attrs"),
            Self::Compare => ("Porov.", "Compar"),
            Self::QuickView => ("Náhled", "QView"),
            Self::Info => ("Info", "Info"),
            Self::Tree => ("Strom", "Tree"),
            Self::UserScreen => ("Shell", "Shell"),
            Self::Filter => ("Filtr", "Filter"),
            Self::Reload => ("Obnov", "Reread"),
            Self::ToggleHidden => ("Skryté", "Hidden"),
            Self::SwapPanels => ("Prohoď", "Swap"),
            Self::Mode(n) => return tf!("Režim{}", "Mode{}", n),
            other => {
                let mut text = other.describe();
                if let Some(first) = text.get(..1) {
                    text.replace_range(..1, &first.to_uppercase());
                }
                return text;
            }
        };
        t!(cs, en).to_string()
    }
}

impl Profile {
    pub const ALL: [Self; 2] = [Self::Far, Self::Mc];

    #[must_use]
    pub fn label(self) -> &'static str {
        match self {
            Self::Far => "FAR",
            Self::Mc => "MC",
        }
    }

    #[must_use]
    pub fn hint(self) -> &'static str {
        match self {
            Self::Far => t!("Alt+písmeno hledá, F8 do koše", "Alt+letter searches, F8 to trash"),
            Self::Mc => t!("Ctrl+S hledá, Ctrl+X …, F8 maže", "Ctrl+S searches, Ctrl+X …, F8 deletes"),
        }
    }
}

macro_rules! actions {
    ($($variant:ident = $name:literal, $cs:literal, $en:literal;)*) => {
        /// Something a key can do in the panels.
        #[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
        pub enum Action {
            $($variant,)*
            /// View mode 1–10 (Ctrl+1 … Ctrl+0 in FAR).
            Mode(u8),
        }

        const NAMED: &[(Action, &str)] = &[$((Action::$variant, $name),)*];

        impl Action {
            /// What it does, for the help.
            #[must_use]
            pub fn describe(self) -> String {
                match self {
                    $(Self::$variant => t!($cs, $en).to_string(),)*
                    Self::Mode(n) => tf!("režim zobrazení {}", "view mode {}", n),
                }
            }
        }
    };
}

actions! {
    Quit = "quit", "konec", "quit";
    Help = "help", "nápověda", "help";
    Options = "options", "nastavení (menu F9)", "options (F9 menu)";
    Jobs = "jobs", "operace na pozadí", "background operations";
    Plugins = "plugins", "příkazy pluginů", "plugin commands";
    SwitchPanel = "switch_panel", "přepnout panel", "switch panel";
    SwapPanels = "swap_panels", "prohodit panely", "swap panels";
    Reload = "reload", "obnovit panel", "reread panel";
    ToggleHidden = "toggle_hidden", "skryté soubory", "hidden files";
    SortName = "sort_name", "řadit podle názvu", "sort by name";
    SortExtension = "sort_extension", "řadit podle přípony", "sort by extension";
    SortTime = "sort_time", "řadit podle času", "sort by time";
    SortSize = "sort_size", "řadit podle velikosti", "sort by size";
    Unsorted = "unsorted", "neřadit", "unsorted";
    Filter = "filter", "filtr panelu", "panel filter";
    Root = "root", "kořenový adresář", "root folder";
    Parent = "parent", "o úroveň výš", "up one level";
    EnterDir = "enter_dir", "vstoupit do adresáře nebo archivu", "enter folder or archive";
    LocationLeft = "location_left", "umístění levého panelu", "left panel location";
    LocationRight = "location_right", "umístění pravého panelu", "right panel location";
    Hotlist = "hotlist", "umístění aktivního panelu", "active panel location";
    DirHistory = "dir_history", "historie adresářů", "folder history";
    CommandHistory = "command_history", "historie příkazů", "command history";
    UserScreen = "user_screen", "shell (výstup příkazů)", "shell (command output)";
    SelectToggle = "select_toggle", "označit a dál", "select and move on";
    SelectGroup = "select_group", "vybrat podle masky", "select by mask";
    UnselectGroup = "unselect_group", "odznačit podle masky", "deselect by mask";
    InvertSelection = "invert_selection", "invertovat výběr", "invert selection";
    QuickSearch = "quick_search", "rychlé hledání", "quick search";
    View = "view", "zobrazit", "view";
    ViewExternal = "view_external", "externí prohlížeč", "external viewer";
    Edit = "edit", "upravit", "edit";
    EditExternal = "edit_external", "externí editor", "external editor";
    NewFile = "new_file", "nový soubor", "new file";
    Copy = "copy", "kopírovat", "copy";
    CopyAs = "copy_as", "kopie položky pod kurzorem", "copy the item under the cursor";
    Move = "move", "přesunout", "move";
    Rename = "rename", "přejmenovat", "rename";
    Link = "link", "odkaz", "link";
    Mkdir = "mkdir", "nový adresář", "make folder";
    Trash = "trash", "do koše", "move to trash";
    Delete = "delete", "smazat trvale", "delete permanently";
    Wipe = "wipe", "přepsat nulami a smazat", "wipe";
    Attributes = "attributes", "atributy", "attributes";
    Find = "find", "hledat soubory", "find files";
    Compare = "compare", "porovnat adresáře", "compare folders";
    UserMenu = "user_menu", "uživatelské menu", "user menu";
    Pack = "pack", "zabalit", "pack";
    QuickView = "quick_view", "rychlý náhled", "quick view";
    Info = "info", "info panel", "info panel";
    Tree = "tree", "strom adresářů", "folder tree";
    OtherToCurrent = "other_to_current", "druhý panel do adresáře pod kurzorem", "other panel to the folder under cursor";
    SyncOther = "sync_other", "druhý panel do stejného adresáře", "other panel to the same folder";
    InsertName = "insert_name", "název do příkazové řádky", "name to the command line";
    InsertPath = "insert_path", "celá cesta do příkazové řádky", "full path to the command line";
    InsertDir = "insert_dir", "adresář panelu do příkazové řádky", "panel folder to the command line";
    InsertLeftDir = "insert_left_dir", "adresář levého panelu do příkazové řádky", "left panel folder to the command line";
    InsertRightDir = "insert_right_dir", "adresář pravého panelu do příkazové řádky", "right panel folder to the command line";
    HistoryPrev = "history_prev", "předchozí příkaz", "previous command";
    HistoryNext = "history_next", "další příkaz", "next command";
    ClearCommand = "clear_command", "smazat příkazovou řádku", "clear the command line";
}

impl Action {
    #[must_use]
    pub fn name(self) -> String {
        match self {
            Self::Mode(n) => format!("mode_{n}"),
            _ => NAMED.iter().find(|(a, _)| *a == self).map_or_else(String::new, |(_, name)| (*name).to_string()),
        }
    }

    #[must_use]
    pub fn from_name(name: &str) -> Option<Self> {
        if let Some(n) = name.strip_prefix("mode_") {
            return n.parse().ok().filter(|n| (1..=10).contains(n)).map(Self::Mode);
        }
        NAMED.iter().find(|(_, n)| *n == name).map(|(a, _)| *a)
    }

    /// Works also in a panel that shows something else than files (tree,
    /// info, quick view).
    #[must_use]
    pub fn without_files(self) -> bool {
        matches!(
            self,
            Self::Quit
                | Self::Help
                | Self::Options
                | Self::Jobs
                | Self::SwitchPanel
                | Self::SwapPanels
                | Self::LocationLeft
                | Self::LocationRight
                | Self::Hotlist
                | Self::QuickView
                | Self::Info
                | Self::Tree
        )
    }
}

/// One key with its modifiers, as the map compares them: a character carries
/// Shift in its case (`Alt+H` and `Alt+Shift+H` differ by `h`/`H`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Stroke {
    code: KeyCode,
    ctrl: bool,
    alt: bool,
    shift: bool,
}

impl Stroke {
    #[must_use]
    pub fn of(key: Key) -> Self {
        let m = key.mods;
        match key.code {
            KeyCode::Char(c) => {
                // Control letters come without case; Shift is in the case otherwise.
                let c = if m.ctrl { c.to_ascii_lowercase() } else { c };
                Self { code: KeyCode::Char(c), ctrl: m.ctrl, alt: m.alt, shift: false }
            }
            KeyCode::BackTab => Self { code: KeyCode::BackTab, ctrl: m.ctrl, alt: m.alt, shift: false },
            code => Self { code, ctrl: m.ctrl, alt: m.alt, shift: m.shift },
        }
    }

    /// `Ctrl+T`, `Alt+Shift+F7`, `Shift+Del`, `+`, `Ctrl+\`.
    #[must_use]
    pub fn parse(text: &str) -> Option<Self> {
        let (mut ctrl, mut alt, mut shift) = (false, false, false);
        let mut rest = text.trim();
        loop {
            let lower = rest.to_ascii_lowercase();
            let cut = ["ctrl+", "alt+", "shift+"].into_iter().find(|p| lower.starts_with(p) && rest.len() > p.len());
            match cut {
                Some("ctrl+") => ctrl = true,
                Some("alt+") => alt = true,
                Some(_) => shift = true,
                None => break,
            }
            rest = &rest[cut.map_or(0, str::len)..];
        }
        let code = match rest.to_ascii_lowercase().as_str() {
            "enter" | "return" => KeyCode::Enter,
            "esc" | "escape" => KeyCode::Esc,
            "tab" if shift => {
                shift = false;
                KeyCode::BackTab
            }
            "tab" => KeyCode::Tab,
            "backspace" | "bs" => KeyCode::Backspace,
            "del" | "delete" => KeyCode::Delete,
            "ins" | "insert" => KeyCode::Insert,
            "home" => KeyCode::Home,
            "end" => KeyCode::End,
            "pgup" | "pageup" => KeyCode::PageUp,
            "pgdn" | "pagedown" => KeyCode::PageDown,
            "up" => KeyCode::Up,
            "down" => KeyCode::Down,
            "left" => KeyCode::Left,
            "right" => KeyCode::Right,
            "space" => KeyCode::Char(' '),
            f if f.len() > 1 && f.starts_with('f') => KeyCode::F(f[1..].parse().ok().filter(|n| (1..=24).contains(n))?),
            _ => {
                let mut chars = rest.chars();
                let c = chars.next()?;
                if chars.next().is_some() {
                    return None;
                }
                // Ctrl+letter has no case; otherwise Shift is in the character.
                let c = if shift && !ctrl { c.to_ascii_uppercase() } else { c.to_ascii_lowercase() };
                shift = false;
                KeyCode::Char(c)
            }
        };
        Some(Self { code, ctrl, alt, shift })
    }
}

impl fmt::Display for Stroke {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let upper = matches!(self.code, KeyCode::Char(c) if c.is_ascii_uppercase());
        let modifier = self.ctrl || self.alt || self.shift || upper;
        if self.ctrl {
            f.write_str("Ctrl+")?;
        }
        if self.alt {
            f.write_str("Alt+")?;
        }
        if self.shift || upper || self.code == KeyCode::BackTab {
            f.write_str("Shift+")?;
        }
        match self.code {
            KeyCode::Char(' ') => f.write_str("Space"),
            KeyCode::Char(c) if modifier => write!(f, "{}", c.to_ascii_uppercase()),
            KeyCode::Char(c) => write!(f, "{c}"),
            KeyCode::F(n) => write!(f, "F{n}"),
            KeyCode::Enter => f.write_str("Enter"),
            KeyCode::Esc => f.write_str("Esc"),
            KeyCode::Tab | KeyCode::BackTab => f.write_str("Tab"),
            KeyCode::Backspace => f.write_str("Backspace"),
            KeyCode::Delete => f.write_str("Del"),
            KeyCode::Insert => f.write_str("Ins"),
            KeyCode::Home => f.write_str("Home"),
            KeyCode::End => f.write_str("End"),
            KeyCode::PageUp => f.write_str("PgUp"),
            KeyCode::PageDown => f.write_str("PgDn"),
            KeyCode::Up => f.write_str("Up"),
            KeyCode::Down => f.write_str("Down"),
            KeyCode::Left => f.write_str("Left"),
            KeyCode::Right => f.write_str("Right"),
        }
    }
}

/// One key or two in a row.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Binding(pub Stroke, pub Option<Stroke>);

impl Binding {
    #[must_use]
    pub fn parse(text: &str) -> Option<Self> {
        let mut parts = text.split_whitespace();
        let first = Stroke::parse(parts.next()?)?;
        let second = parts.next().map(Stroke::parse);
        if parts.next().is_some() {
            return None;
        }
        Some(Self(first, second.map_or(Some(None), |s| s.map(Some))?))
    }
}

impl fmt::Display for Binding {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self.1 {
            Some(second) => write!(f, "{} {second}", self.0),
            None => write!(f, "{}", self.0),
        }
    }
}

/// Keys and actions in effect.
#[derive(Clone, Debug)]
pub struct Keymap {
    pub profile: Profile,
    map: HashMap<Binding, Action>,
    prefixes: HashSet<Stroke>,
}

impl Keymap {
    /// The profile with the user's changes; also the changes it did not
    /// understand.
    #[must_use]
    pub fn new(profile: Profile, changes: &BTreeMap<String, String>) -> (Self, Vec<String>) {
        let mut map = HashMap::new();
        for (keys, action) in defaults(profile) {
            if let Some(binding) = Binding::parse(keys) {
                map.insert(binding, *action);
            }
        }
        let mut errors = Vec::new();
        for (keys, action) in changes {
            let Some(binding) = Binding::parse(keys) else {
                errors.push(tf!("neznámá klávesa „{}“", "unknown key “{}”", keys));
                continue;
            };
            if action.trim().is_empty() {
                map.remove(&binding);
            } else if let Some(action) = Action::from_name(action.trim()) {
                map.insert(binding, action);
            } else {
                errors.push(tf!("neznámá akce „{}“", "unknown action “{}”", action));
            }
        }
        let prefixes = map.keys().filter(|b| b.1.is_some()).map(|b| b.0).collect();
        (Self { profile, map, prefixes }, errors)
    }

    /// Alt+letter starts quick search (FAR).
    #[must_use]
    pub fn alt_searches(&self) -> bool {
        self.profile == Profile::Far
    }

    /// The labels of F1…F10 with `mods` held, for the key bar: what each
    /// does in this map, empty where nothing.
    #[must_use]
    pub fn bar_labels(&self, mods: crate::keys::Mods) -> [String; 10] {
        std::array::from_fn(|i| {
            let n = u8::try_from(i + 1).unwrap_or(1);
            let key = Key::new(KeyCode::F(n), mods);
            self.get(Stroke::of(key)).map_or_default(Action::short)
        })
    }

    #[must_use]
    pub fn get(&self, stroke: Stroke) -> Option<Action> {
        self.map.get(&Binding(stroke, None)).copied()
    }

    #[must_use]
    pub fn chord(&self, first: Stroke, second: Stroke) -> Option<Action> {
        self.map.get(&Binding(first, Some(second))).copied()
    }

    /// The first key of a two-key command.
    #[must_use]
    pub fn is_prefix(&self, stroke: Stroke) -> bool {
        self.prefixes.contains(&stroke)
    }

    /// The keys for an action, the shortest first (`Alt+F7`, `Alt+?`).
    #[must_use]
    pub fn keys_for(&self, action: Action) -> Vec<String> {
        let mut keys: Vec<String> =
            self.map.iter().filter(|(_, a)| **a == action).map(|(b, _)| b.to_string()).collect();
        keys.sort_by_key(|k| (k.len(), k.clone()));
        keys
    }

    /// The first key for an action, for menu hints.
    #[must_use]
    pub fn hint(&self, action: Action) -> String {
        self.keys_for(action).into_iter().next().unwrap_or_default()
    }

    /// Help lines: every action with its keys, in the order of the table.
    #[must_use]
    pub fn help_lines(&self) -> Vec<String> {
        let mut actions: Vec<Action> = NAMED.iter().map(|(a, _)| *a).collect();
        actions.extend((1..=10).map(Action::Mode));
        actions
            .into_iter()
            .filter_map(|action| {
                let keys = self.keys_for(action);
                (!keys.is_empty()).then(|| format!("{:<24} {}", keys.join(", "), action.describe()))
            })
            .collect()
    }
}

/// The built-in keys of a profile.
fn defaults(profile: Profile) -> &'static [(&'static str, Action)] {
    match profile {
        Profile::Far => FAR,
        Profile::Mc => MC,
    }
}

use Action as A;

const FAR: &[(&str, Action)] = &[
    ("F1", A::Help),
    ("Shift+F1", A::Pack),
    ("F2", A::UserMenu),
    ("F3", A::View),
    ("Alt+F3", A::ViewExternal),
    ("F4", A::Edit),
    ("Alt+F4", A::EditExternal),
    ("Shift+F4", A::NewFile),
    ("F5", A::Copy),
    ("Shift+F5", A::CopyAs),
    ("F6", A::Move),
    ("Shift+F6", A::Rename),
    ("Alt+F6", A::Link),
    ("F7", A::Mkdir),
    ("Alt+F7", A::Find),
    ("F8", A::Trash),
    ("Shift+F8", A::Delete),
    ("Del", A::Trash),
    ("Shift+Del", A::Delete),
    ("Alt+Del", A::Wipe),
    ("Alt+F8", A::CommandHistory),
    ("F9", A::Options),
    ("F10", A::Quit),
    ("F11", A::Plugins),
    ("F12", A::Jobs),
    ("Alt+F12", A::DirHistory),
    ("Alt+F1", A::LocationLeft),
    ("Alt+F2", A::LocationRight),
    ("Tab", A::SwitchPanel),
    ("Shift+Tab", A::SwitchPanel),
    ("Ctrl+U", A::SwapPanels),
    ("Ctrl+R", A::Reload),
    ("Ctrl+H", A::ToggleHidden),
    ("Ctrl+F3", A::SortName),
    ("Ctrl+F4", A::SortExtension),
    ("Ctrl+F5", A::SortTime),
    ("Ctrl+F6", A::SortSize),
    ("Ctrl+F7", A::Unsorted),
    ("Ctrl+1", A::Mode(1)),
    ("Ctrl+2", A::Mode(2)),
    ("Ctrl+3", A::Mode(3)),
    ("Ctrl+4", A::Mode(4)),
    ("Ctrl+5", A::Mode(5)),
    ("Ctrl+6", A::Mode(6)),
    ("Ctrl+7", A::Mode(7)),
    ("Ctrl+8", A::Mode(8)),
    ("Ctrl+9", A::Mode(9)),
    ("Ctrl+0", A::Mode(10)),
    ("Ctrl+I", A::Filter),
    ("Ctrl+\\", A::Root),
    ("Ctrl+PgUp", A::Parent),
    ("Ctrl+PgDn", A::EnterDir),
    ("Ctrl+O", A::UserScreen),
    ("Ins", A::SelectToggle),
    ("+", A::SelectGroup),
    ("-", A::UnselectGroup),
    ("*", A::InvertSelection),
    ("Ctrl+A", A::Attributes),
    ("Ctrl+Q", A::QuickView),
    ("Ctrl+L", A::Info),
    ("Ctrl+T", A::Tree),
    ("Ctrl+Enter", A::InsertName),
    ("Ctrl+J", A::InsertName),
    ("Ctrl+F", A::InsertPath),
    ("Ctrl+[", A::InsertLeftDir),
    ("Ctrl+]", A::InsertRightDir),
    ("Ctrl+E", A::HistoryPrev),
    ("Ctrl+X", A::HistoryNext),
    ("Ctrl+Y", A::ClearCommand),
];

const MC: &[(&str, Action)] = &[
    ("F1", A::Help),
    ("Shift+F1", A::Pack),
    ("F2", A::UserMenu),
    ("F3", A::View),
    ("Alt+F3", A::ViewExternal),
    ("F4", A::Edit),
    ("Alt+F4", A::EditExternal),
    ("Shift+F4", A::NewFile),
    ("F5", A::Copy),
    ("Shift+F5", A::CopyAs),
    ("F6", A::Move),
    ("Shift+F6", A::Rename),
    ("F7", A::Mkdir),
    ("F8", A::Delete),
    ("F9", A::Options),
    ("F10", A::Quit),
    ("F11", A::Plugins),
    ("F12", A::Jobs),
    ("Tab", A::SwitchPanel),
    ("Shift+Tab", A::SwitchPanel),
    ("Ctrl+U", A::SwapPanels),
    ("Ctrl+R", A::Reload),
    ("Alt+.", A::ToggleHidden),
    ("Ctrl+F3", A::SortName),
    ("Ctrl+F4", A::SortExtension),
    ("Ctrl+F5", A::SortTime),
    ("Ctrl+F6", A::SortSize),
    ("Ctrl+F7", A::Unsorted),
    ("Ctrl+1", A::Mode(1)),
    ("Ctrl+2", A::Mode(2)),
    ("Ctrl+3", A::Mode(3)),
    ("Ctrl+4", A::Mode(4)),
    ("Ctrl+5", A::Mode(5)),
    ("Ctrl+6", A::Mode(6)),
    ("Ctrl+7", A::Mode(7)),
    ("Ctrl+8", A::Mode(8)),
    ("Ctrl+9", A::Mode(9)),
    ("Ctrl+0", A::Mode(10)),
    ("Ctrl+\\", A::Hotlist),
    ("Alt+F1", A::LocationLeft),
    ("Alt+F2", A::LocationRight),
    ("Alt+Shift+H", A::DirHistory),
    ("Alt+H", A::CommandHistory),
    ("Ctrl+PgUp", A::Parent),
    ("Ctrl+PgDn", A::EnterDir),
    ("Ctrl+O", A::UserScreen),
    ("Ins", A::SelectToggle),
    ("Ctrl+T", A::SelectToggle),
    ("+", A::SelectGroup),
    ("-", A::UnselectGroup),
    ("*", A::InvertSelection),
    ("Ctrl+S", A::QuickSearch),
    ("Alt+S", A::QuickSearch),
    ("Alt+?", A::Find),
    ("Alt+F7", A::Find),
    ("Alt+O", A::OtherToCurrent),
    ("Alt+I", A::SyncOther),
    ("Alt+Enter", A::InsertName),
    ("Ctrl+Enter", A::InsertName),
    ("Alt+A", A::InsertDir),
    ("Alt+P", A::HistoryPrev),
    ("Alt+N", A::HistoryNext),
    ("Ctrl+Q", A::QuickView),
    ("Ctrl+L", A::Info),
    ("Alt+Shift+T", A::Tree),
    ("Ctrl+X D", A::Compare),
    ("Ctrl+X C", A::Attributes),
    ("Ctrl+X S", A::Link),
    ("Ctrl+X L", A::Link),
    ("Ctrl+X I", A::Info),
    ("Ctrl+X Q", A::QuickView),
    ("Ctrl+X J", A::Jobs),
    ("Ctrl+X P", A::InsertDir),
];

#[cfg(test)]
mod tests {
    use super::*;
    use crate::keys::Mods;

    fn key(code: KeyCode, mods: Mods) -> Stroke {
        Stroke::of(Key::new(code, mods))
    }

    #[test]
    fn parsing_and_display() {
        let alt_shift = Mods { alt: true, shift: true, ctrl: false };
        assert_eq!(Stroke::parse("Ctrl+T"), Some(key(KeyCode::Char('t'), Mods::CTRL)));
        assert_eq!(Stroke::parse("ctrl+t"), Some(key(KeyCode::Char('T'), Mods::CTRL)));
        assert_eq!(Stroke::parse("Alt+Shift+H"), Some(key(KeyCode::Char('H'), alt_shift)));
        assert_eq!(Stroke::parse("Alt+H"), Some(key(KeyCode::Char('h'), Mods::ALT)));
        assert_eq!(Stroke::parse("Alt+?"), Some(key(KeyCode::Char('?'), alt_shift)));
        assert_eq!(Stroke::parse("Shift+F8"), Some(key(KeyCode::F(8), Mods::SHIFT)));
        assert_eq!(Stroke::parse("Shift+Tab"), Some(key(KeyCode::BackTab, Mods::SHIFT)));
        assert_eq!(Stroke::parse("+"), Some(key(KeyCode::Char('+'), Mods::NONE)));
        assert_eq!(Stroke::parse("Ctrl++"), Some(key(KeyCode::Char('+'), Mods::CTRL)));
        assert_eq!(Stroke::parse("Ctrl+\\"), Some(key(KeyCode::Char('\\'), Mods::CTRL)));
        assert_eq!(Stroke::parse("F25"), None);
        assert_eq!(Stroke::parse("Ctrl+ab"), None);
        for text in ["Ctrl+T", "Alt+Shift+H", "Alt+H", "Shift+F8", "Shift+Tab", "+", "Ctrl+PgDn", "Alt+Del", "F10"] {
            assert_eq!(Stroke::parse(text).unwrap().to_string(), text);
        }
        assert_eq!(Binding::parse("Ctrl+X d").unwrap().to_string(), "Ctrl+X d");
        assert_eq!(Binding::parse("Ctrl+X d e"), None);
    }

    #[test]
    fn key_bar_labels_follow_the_map() {
        let (far, _) = Keymap::new(Profile::Far, &BTreeMap::new());
        let plain = far.bar_labels(Mods::NONE);
        assert_eq!(plain[4], t!("Kopír.", "Copy"));
        let alt = far.bar_labels(Mods::ALT);
        assert_eq!(alt[6], t!("Hledat", "Find"));
        assert_eq!(alt[3], t!("ExtUpr", "ExtEd"));
        assert_eq!(alt[4], "", "Alt+F5 does nothing here");
        let ctrl = far.bar_labels(Mods::CTRL);
        assert_eq!(ctrl[2], t!("Název", "Name"));
        // A change of the map shows on the bar.
        let changes = BTreeMap::from([("Shift+F3".to_string(), "tree".to_string()), ("F8".to_string(), String::new())]);
        let (remapped, _) = Keymap::new(Profile::Far, &changes);
        assert_eq!(remapped.bar_labels(Mods::SHIFT)[2], t!("Strom", "Tree"));
        assert_eq!(remapped.bar_labels(Mods::NONE)[7], "");
        // Every action has a label.
        for (action, _) in NAMED {
            assert!(!action.short().is_empty(), "{action:?}");
        }
        assert_eq!(Action::Mode(3).short(), t!("Režim3", "Mode3"));
    }

    #[test]
    fn profiles_and_changes() {
        let (far, errors) = Keymap::new(Profile::Far, &BTreeMap::new());
        assert_eq!(errors, Vec::<String>::new());
        assert_eq!(far.get(key(KeyCode::F(8), Mods::NONE)), Some(Action::Trash));
        assert_eq!(far.get(key(KeyCode::Char('0'), Mods::CTRL)), Some(Action::Mode(10)));
        assert!(!far.is_prefix(key(KeyCode::Char('x'), Mods::CTRL)));
        assert_eq!(far.hint(Action::Find), "Alt+F7");

        let changes: BTreeMap<String, String> = [
            ("Ctrl+T", "find"),
            ("F8", ""),
            ("Ctrl+K d", "compare"),
            ("Ctrl+Hyper", "quit"),
            ("F11", "fly"),
            ("F11", "mode_10"),
        ]
        .into_iter()
        .map(|(k, a)| (k.to_string(), a.to_string()))
        .collect();
        let (mc, errors) = Keymap::new(Profile::Mc, &changes);
        assert_eq!(errors, ["neznámá klávesa „Ctrl+Hyper“"]);
        assert_eq!(mc.get(key(KeyCode::Char('t'), Mods::CTRL)), Some(Action::Find));
        assert_eq!(mc.get(key(KeyCode::F(8), Mods::NONE)), None);
        assert_eq!(mc.get(key(KeyCode::F(11), Mods::NONE)), Some(Action::Mode(10)));
        let ctrl_x = key(KeyCode::Char('x'), Mods::CTRL);
        assert!(mc.is_prefix(ctrl_x));
        assert_eq!(mc.chord(ctrl_x, key(KeyCode::Char('d'), Mods::NONE)), Some(Action::Compare));
        assert_eq!(
            mc.chord(key(KeyCode::Char('k'), Mods::CTRL), key(KeyCode::Char('d'), Mods::NONE)),
            Some(Action::Compare)
        );
        assert_eq!(mc.get(key(KeyCode::Char('?'), Mods { alt: true, shift: true, ctrl: false })), Some(Action::Find));
        assert!(mc.help_lines().iter().any(|l| l.starts_with("Ctrl+K d, Ctrl+X d") && l.contains("porovnat")));
        assert!(mc.keys_for(Action::Find).contains(&"Alt+?".to_string()));
    }

    #[test]
    fn built_in_keys_parse() {
        for profile in Profile::ALL {
            for (keys, _) in defaults(profile) {
                assert!(Binding::parse(keys).is_some(), "{keys}");
            }
        }
    }

    #[test]
    fn every_action_has_a_name() {
        for (action, name) in NAMED {
            assert_eq!(Action::from_name(name), Some(*action));
            assert_ne!(action.describe(), "");
        }
        assert_eq!(Action::from_name("mode_3"), Some(Action::Mode(3)));
        assert_eq!(Action::from_name("mode_11"), None);
    }
}
