//! Panel view modes (FAR: Ctrl+1…Ctrl+0), each a list of columns.
//!
//! Columns are written the FAR way, as type codes and widths:
//! `columns = "N,S,D,T"`, `widths = "0,8,8,5"`. Width 0 shares the free
//! space. Several `N` columns split the panel into stripes: `N,N,N` is
//! three stripes of names, `N,S,N,S` two stripes of name + size.

use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Column {
    /// N: name.
    Name,
    /// S: size.
    Size,
    /// D: modification date.
    Date,
    /// T: modification time.
    Time,
    /// DM: modification date and time.
    Modified,
    /// DC: creation date and time.
    Created,
    /// DA: last access date and time.
    Accessed,
    /// A: Unix permissions (`drwxr-xr-x`).
    Mode,
    /// O: owner.
    Owner,
    /// G: group.
    Group,
    /// LN: number of hard links.
    Links,
    /// X: extension.
    Extension,
    /// A column of a plugin, by its code (`GIT`).
    Plugin(PluginCode),
}

/// The code of a plugin's column: 1–8 ASCII letters and digits, starting
/// with a letter, upper case.
#[derive(Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct PluginCode {
    bytes: [u8; 8],
    len: u8,
}

impl PluginCode {
    /// The code of `text` (any case), if it is a valid one.
    #[must_use]
    pub fn new(text: &str) -> Option<Self> {
        let text = text.trim();
        let valid = (1..=8).contains(&text.len())
            && text.bytes().all(|b| b.is_ascii_alphanumeric())
            && text.bytes().next().is_some_and(|b| b.is_ascii_alphabetic());
        if !valid {
            return None;
        }
        let mut bytes = [0; 8];
        for (slot, b) in bytes.iter_mut().zip(text.bytes()) {
            *slot = b.to_ascii_uppercase();
        }
        Some(Self { bytes, len: u8::try_from(text.len()).ok()? })
    }

    #[must_use]
    pub fn as_str(&self) -> &str {
        std::str::from_utf8(&self.bytes[..usize::from(self.len)]).unwrap_or_default()
    }
}

impl std::fmt::Debug for PluginCode {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.as_str())
    }
}

/// The width of a plugin column without one in the configuration: the
/// application puts the plugin's own width there.
pub const PLUGIN_WIDTH: u16 = u16::MAX;

impl Column {
    pub const ALL: [Self; 12] = [
        Self::Name,
        Self::Size,
        Self::Date,
        Self::Time,
        Self::Modified,
        Self::Created,
        Self::Accessed,
        Self::Mode,
        Self::Owner,
        Self::Group,
        Self::Links,
        Self::Extension,
    ];

    #[must_use]
    pub fn code(&self) -> &str {
        match self {
            Self::Name => "N",
            Self::Size => "S",
            Self::Date => "D",
            Self::Time => "T",
            Self::Modified => "DM",
            Self::Created => "DC",
            Self::Accessed => "DA",
            Self::Mode => "A",
            Self::Owner => "O",
            Self::Group => "G",
            Self::Links => "LN",
            Self::Extension => "X",
            Self::Plugin(code) => code.as_str(),
        }
    }

    /// A built-in column's code, or else a plugin's.
    #[must_use]
    pub fn parse(code: &str) -> Option<Self> {
        let code = code.trim().to_ascii_uppercase();
        Self::ALL.into_iter().find(|c| c.code() == code).or_else(|| PluginCode::new(&code).map(Self::Plugin))
    }

    /// Column header.
    #[must_use]
    pub fn label(self) -> &'static str {
        match self {
            Self::Name => crate::t!("Název", "Name"),
            Self::Size => crate::t!("Velikost", "Size"),
            Self::Date => crate::t!("Datum", "Date"),
            Self::Time => crate::t!("Čas", "Time"),
            Self::Modified => crate::t!("Změněno", "Modified"),
            Self::Created => crate::t!("Vytvořeno", "Created"),
            Self::Accessed => crate::t!("Přístup", "Accessed"),
            Self::Mode => crate::t!("Práva", "Attributes"),
            Self::Owner => crate::t!("Vlastník", "Owner"),
            Self::Group => crate::t!("Skupina", "Group"),
            Self::Links => crate::t!("Odk", "Lnk"),
            Self::Extension => crate::t!("Přípona", "Ext"),
            // The panel knows the plugin's header.
            Self::Plugin(_) => "",
        }
    }

    /// Width used when the configuration does not give one.
    #[must_use]
    pub const fn default_width(self) -> u16 {
        match self {
            Self::Name => 0,
            Self::Size | Self::Date | Self::Owner | Self::Group => 8,
            Self::Time => 5,
            Self::Modified | Self::Created | Self::Accessed => 14,
            Self::Mode => 10,
            Self::Links => 3,
            Self::Extension => 7,
            Self::Plugin(_) => PLUGIN_WIDTH,
        }
    }

    /// Right-aligned content (numbers).
    #[must_use]
    pub const fn right_aligned(self) -> bool {
        matches!(self, Self::Size | Self::Links)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ColumnSpec {
    pub column: Column,
    /// Cells; 0 = a share of the free space.
    pub width: u16,
}

/// One view mode: the columns of one stripe and how many stripes.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(from = "ViewConfig", into = "ViewConfig")]
pub struct ViewSpec {
    pub name: String,
    pub columns: Vec<ColumnSpec>,
    pub stripes: usize,
}

/// How a view is written in the configuration file.
#[derive(Clone, Debug, Serialize, Deserialize)]
struct ViewConfig {
    name: String,
    columns: String,
    #[serde(default)]
    widths: String,
}

impl From<ViewConfig> for ViewSpec {
    fn from(config: ViewConfig) -> Self {
        Self::parse(&config.name, &config.columns, &config.widths)
    }
}

impl From<ViewSpec> for ViewConfig {
    fn from(spec: ViewSpec) -> Self {
        let columns = spec.all_columns().map(|c| c.column.code()).collect::<Vec<_>>().join(",");
        // A plugin column without a width of its own keeps the plugin's.
        let widths: Vec<String> = spec
            .all_columns()
            .map(|c| if c.width == PLUGIN_WIDTH { String::new() } else { c.width.to_string() })
            .collect();
        Self { name: spec.name, columns, widths: widths.join(",") }
    }
}

impl ViewSpec {
    /// Parses FAR-style column codes and widths. Unknown codes are skipped;
    /// a list without a name column gets one in front.
    #[must_use]
    pub fn parse(name: &str, columns: &str, widths: &str) -> Self {
        let mut widths = widths.split(',').map(|w| w.trim().parse::<u16>().ok());
        let mut all: Vec<ColumnSpec> = Vec::new();
        for code in columns.split(',').filter(|c| !c.trim().is_empty()) {
            let width = widths.next().flatten();
            if let Some(column) = Column::parse(code) {
                all.push(ColumnSpec { column, width: width.unwrap_or_else(|| column.default_width()) });
            }
        }
        if all.first().is_none_or(|c| c.column != Column::Name) {
            all.insert(0, ColumnSpec { column: Column::Name, width: 0 });
        }
        let stripes = all.iter().filter(|c| c.column == Column::Name).count().max(1);
        // The first stripe defines the layout of all of them.
        let end = all.iter().skip(1).position(|c| c.column == Column::Name).map_or(all.len(), |p| p + 1);
        all.truncate(end);
        Self { name: name.to_string(), columns: all, stripes }
    }

    /// The columns of all stripes, as written in the configuration.
    fn all_columns(&self) -> impl Iterator<Item = &ColumnSpec> {
        self.columns.iter().cycle().take(self.columns.len() * self.stripes)
    }

    /// Only names (brief and medium modes).
    #[must_use]
    pub fn names_only(&self) -> bool {
        self.columns.len() == 1
    }

    /// FAR's ten default modes, adapted to Unix. The names are data (they
    /// are written to the configuration), so they stay Czech here;
    /// [`Self::display_name`] shows them in the UI language.
    #[must_use]
    pub fn defaults() -> Vec<Self> {
        DEFAULT_VIEWS.into_iter().map(|(name, _, columns, widths)| Self::parse(name, columns, widths)).collect()
    }

    /// The name to show: a default view's untouched Czech name in the UI
    /// language, any other name as the user wrote it.
    #[must_use]
    pub fn display_name(&self) -> &str {
        if crate::i18n::is_english()
            && let Some((_, english, _, _)) = DEFAULT_VIEWS.iter().find(|(czech, ..)| *czech == self.name)
        {
            return english;
        }
        &self.name
    }

    /// `N,S,D,T` for menus.
    #[must_use]
    pub fn codes(&self) -> String {
        ViewConfig::from(self.clone()).columns
    }
}

/// The default views: Czech name (stored), English name (shown), columns,
/// widths.
const DEFAULT_VIEWS: [(&str, &str, &str, &str); 10] = [
    ("Stručný", "Brief", "N,N,N", "0,0,0"),
    ("Střední", "Medium", "N,N", "0,0"),
    ("Plný", "Full", "N,S,D,T", "0,8,8,5"),
    ("Široký", "Wide", "N,S", "0,8"),
    ("Podrobný", "Detailed", "N,S,DM,A,O,G", "0,8,14,10,8,8"),
    ("Přípony", "Extensions", "N,X,S,DM", "0,7,8,14"),
    ("Dlouhé názvy", "Long names", "N", "0"),
    ("Vlastníci", "Owners", "N,S,O,G", "0,8,10,10"),
    ("Odkazy", "Links", "N,S,LN", "0,8,3"),
    ("Alternativní plný", "Alternative full", "N,S,DM", "0,8,14"),
];

/// Index of the default view (full).
pub const DEFAULT_VIEW: usize = 2;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn plugin_columns() {
        let spec = ViewSpec::parse("Git", "N,git,S,hg2,9x,TOOLONGCODE", "0,,8,4");
        let codes: Vec<&str> = spec.columns.iter().map(|c| c.column.code()).collect();
        assert_eq!(codes, ["N", "GIT", "S", "HG2"], "invalid codes are left out");
        assert_eq!(spec.columns[1].width, PLUGIN_WIDTH);
        assert_eq!(spec.columns[3].width, 4);
        let config = ViewConfig::from(spec);
        assert_eq!((config.columns.as_str(), config.widths.as_str()), ("N,GIT,S,HG2", "0,,8,4"));
    }

    #[test]
    fn parsing() {
        let brief = ViewSpec::parse("b", "N,N,N", "0,0,0");
        assert_eq!(brief.stripes, 3);
        assert!(brief.names_only());
        let full = ViewSpec::parse("f", "N,S,D,T", "0,8,8,5");
        assert_eq!(full.stripes, 1);
        assert_eq!(
            full.columns.iter().map(|c| c.column).collect::<Vec<_>>(),
            [Column::Name, Column::Size, Column::Date, Column::Time]
        );
        let two = ViewSpec::parse("2", "N,S,N,S", "");
        assert_eq!((two.stripes, two.columns.len()), (2, 2));
        assert_eq!(two.columns[1].width, 8);
        // Unknown codes are skipped, a missing name is added.
        let odd = ViewSpec::parse("o", "S,??,O", "5");
        assert_eq!(
            odd.columns.iter().map(|c| c.column).collect::<Vec<_>>(),
            [Column::Name, Column::Size, Column::Owner]
        );
        assert_eq!(odd.columns[1].width, 5);
    }

    #[test]
    fn round_trip_through_config_form() {
        for view in ViewSpec::defaults() {
            let config = ViewConfig::from(view.clone());
            assert_eq!(ViewSpec::from(config), view);
        }
        assert_eq!(ViewSpec::defaults()[0].codes(), "N,N,N");
    }
}
