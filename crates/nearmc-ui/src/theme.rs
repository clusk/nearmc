//! Themes = line style (which characters draw frames) + palette (colors)
//! + highlighting rules (colors of files by mask) + icons.

use std::sync::Arc;

use nearmc_core::{MaskSet, t};
use ratatui_core::style::{Color, Modifier, Style};
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LineStyle {
    /// Thin lines, rounded corners, no column separators.
    #[default]
    Modern,
    /// No frames at all, only the divider above the status line.
    Minimal,
    /// Heavy lines.
    Bold,
    /// Eighth blocks hugging the content: a thin frame on the cell edges.
    Edge,
    /// FAR's double lines.
    FarClassic,
}

impl LineStyle {
    pub const ALL: [Self; 5] = [Self::Modern, Self::Minimal, Self::Bold, Self::Edge, Self::FarClassic];

    #[must_use]
    pub fn label(self) -> &'static str {
        match self {
            Self::Modern => t!("Moderní (tenké linky, zaoblené rohy)", "Modern (thin lines, rounded corners)"),
            Self::Minimal => t!("Minimalistický (bez rámečků)", "Minimal (no frames)"),
            Self::Bold => t!("Tučný", "Bold"),
            Self::Edge => t!("Okrajový (tenký rámeček na hraně)", "Edge (thin frame on the cell edges)"),
            Self::FarClassic => t!("FAR klasik (dvojité čáry)", "FAR classic (double lines)"),
        }
    }
}

/// Icons in front of file names.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum IconSet {
    #[default]
    Off,
    /// Plain Unicode symbols that ordinary monospace fonts have
    /// (Cascadia Mono, Consolas, DejaVu Sans Mono, Menlo).
    Simple,
    /// Nerd Font glyphs: private-use code points, other fonts show
    /// something else in their place.
    Nerd,
}

impl IconSet {
    pub const ALL: [Self; 3] = [Self::Off, Self::Simple, Self::Nerd];

    #[must_use]
    pub fn label(self) -> &'static str {
        match self {
            Self::Off => t!("Bez ikon", "No icons"),
            Self::Simple => t!("Jednoduché", "Simple"),
            Self::Nerd => "Nerd Font",
        }
    }

    #[must_use]
    pub fn hint(self) -> &'static str {
        match self {
            Self::Off => "",
            Self::Simple => t!("běžné znaky, fungují s každým písmem", "plain symbols, work with any font"),
            Self::Nerd => t!("potřebuje písmo Nerd Font v terminálu", "needs a Nerd Font in the terminal"),
        }
    }
}

impl<'de> Deserialize<'de> for IconSet {
    /// Also `true`/`false`: the first version had Nerd Font icons on or off.
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        #[derive(Deserialize)]
        #[serde(untagged)]
        enum Raw {
            Flag(bool),
            Name(String),
        }
        match Raw::deserialize(deserializer)? {
            Raw::Flag(on) => Ok(if on { Self::Nerd } else { Self::Off }),
            Raw::Name(name) => match name.as_str() {
                "off" => Ok(Self::Off),
                "simple" => Ok(Self::Simple),
                "nerd" => Ok(Self::Nerd),
                other => Err(serde::de::Error::unknown_variant(other, &["off", "simple", "nerd"])),
            },
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PaletteKind {
    #[default]
    Dark,
    FarBlue,
    Light,
    /// Midnight Commander's default look.
    Mc,
    Dracula,
}

impl PaletteKind {
    /// The name in the configuration (`[colors.far_blue]`).
    #[must_use]
    pub const fn key(self) -> &'static str {
        match self {
            Self::Dark => "dark",
            Self::FarBlue => "far_blue",
            Self::Light => "light",
            Self::Mc => "mc",
            Self::Dracula => "dracula",
        }
    }

    pub const ALL: [Self; 5] = [Self::Dark, Self::FarBlue, Self::Light, Self::Mc, Self::Dracula];

    #[must_use]
    pub fn label(self) -> &'static str {
        match self {
            Self::Dark => t!("Tmavé", "Dark"),
            Self::FarBlue => t!("FAR modré", "FAR blue"),
            Self::Light => t!("Světlé", "Light"),
            Self::Mc => "MC",
            Self::Dracula => "Dracula",
        }
    }
}

/// Box characters of a frame.
#[derive(Clone, Copy, Debug)]
pub struct Frame {
    pub top_left: char,
    pub top_right: char,
    pub bottom_left: char,
    pub bottom_right: char,
    pub top: char,
    pub bottom: char,
    pub left: char,
    pub right: char,
}

impl Frame {
    const fn uniform(corners: [char; 4], horizontal: char, vertical: char) -> Self {
        Self {
            top_left: corners[0],
            top_right: corners[1],
            bottom_left: corners[2],
            bottom_right: corners[3],
            top: horizontal,
            bottom: horizontal,
            left: vertical,
            right: vertical,
        }
    }
}

/// Characters for everything line-drawn.
#[derive(Clone, Copy, Debug)]
pub struct Lines {
    pub panel: Frame,
    /// Separator between list columns (`None`: just a space).
    pub column: Option<char>,
    /// Where a column separator meets the panel's top border.
    pub column_top: char,
    pub divider_left: char,
    pub divider: char,
    pub divider_right: char,
    /// Where a column separator meets the divider.
    pub divider_join: char,
    pub dialog: Frame,
    /// Ends of a separator line inside a dialog (where it meets the frame).
    pub dialog_split: (char, char),
    /// Gutter mark of a selected entry.
    pub selected_mark: char,
    /// Marks a cut-off name (FAR uses `}`).
    pub truncation: char,
}

impl Lines {
    #[must_use]
    pub const fn of(style: LineStyle) -> Self {
        const ROUNDED: Frame = Frame::uniform(['╭', '╮', '╰', '╯'], '─', '│');
        match style {
            LineStyle::Modern => Self {
                panel: ROUNDED,
                column: None,
                column_top: '─',
                divider_left: '├',
                divider: '─',
                divider_right: '┤',
                divider_join: '─',
                dialog: ROUNDED,
                dialog_split: ('├', '┤'),
                selected_mark: '▌',
                truncation: '…',
            },
            LineStyle::Minimal => Self {
                panel: Frame::uniform([' '; 4], ' ', ' '),
                column: None,
                column_top: ' ',
                divider_left: ' ',
                divider: '─',
                divider_right: ' ',
                divider_join: '─',
                dialog: ROUNDED,
                dialog_split: ('├', '┤'),
                selected_mark: '▌',
                truncation: '…',
            },
            LineStyle::Bold => Self {
                panel: Frame::uniform(['┏', '┓', '┗', '┛'], '━', '┃'),
                column: Some('│'),
                column_top: '┯',
                divider_left: '┠',
                divider: '─',
                divider_right: '┨',
                divider_join: '┴',
                dialog: Frame::uniform(['┏', '┓', '┗', '┛'], '━', '┃'),
                dialog_split: ('┠', '┨'),
                selected_mark: '▌',
                truncation: '…',
            },
            LineStyle::Edge => Self {
                panel: Frame {
                    top_left: ' ',
                    top_right: ' ',
                    bottom_left: ' ',
                    bottom_right: ' ',
                    top: '▁',
                    bottom: '▔',
                    left: '▕',
                    right: '▏',
                },
                column: None,
                column_top: '▁',
                divider_left: '▕',
                divider: '─',
                divider_right: '▏',
                divider_join: '─',
                dialog: ROUNDED,
                dialog_split: ('├', '┤'),
                selected_mark: '▌',
                truncation: '…',
            },
            LineStyle::FarClassic => Self {
                panel: Frame::uniform(['╔', '╗', '╚', '╝'], '═', '║'),
                column: Some('│'),
                column_top: '╤',
                divider_left: '╟',
                divider: '─',
                divider_right: '╢',
                divider_join: '┴',
                dialog: Frame::uniform(['╔', '╗', '╚', '╝'], '═', '║'),
                dialog_split: ('╟', '╢'),
                selected_mark: ' ',
                truncation: '}',
            },
        }
    }
}

/// All colors of the UI.
#[derive(Clone, Copy, Debug)]
#[allow(clippy::struct_field_names, reason = "palette slots read best with their role names")]
pub struct Palette {
    pub screen_bg: Color,
    pub panel_bg: Color,
    pub panel_fg: Color,
    pub border: Color,
    pub border_active: Color,
    pub title: Color,
    pub title_active_fg: Color,
    pub title_active_bg: Color,
    pub header: Color,
    pub dir: Color,
    pub exec: Color,
    pub link: Color,
    pub broken: Color,
    pub hidden: Color,
    pub archive: Color,
    pub media: Color,
    pub doc: Color,
    pub code: Color,
    pub temp: Color,
    pub cursor_fg: Color,
    pub cursor_bg: Color,
    /// Entries under the cursor keep their type color (modern) instead of
    /// switching to `cursor_fg` (FAR).
    pub cursor_keeps_color: bool,
    pub selected: Color,
    pub status: Color,
    pub info: Color,
    pub cmd_fg: Color,
    pub cmd_bg: Color,
    pub prompt: Color,
    pub key_num_fg: Color,
    pub key_num_bg: Color,
    pub key_label_fg: Color,
    pub key_label_bg: Color,
    pub dialog_fg: Color,
    pub dialog_bg: Color,
    pub dialog_border: Color,
    pub dialog_title: Color,
    pub input_fg: Color,
    pub input_bg: Color,
    pub focus_fg: Color,
    pub focus_bg: Color,
    pub button_fg: Color,
    pub button_bg: Color,
    pub danger_fg: Color,
    pub danger_bg: Color,
    pub danger_border: Color,
}

const fn rgb(hex: u32) -> Color {
    #[allow(clippy::cast_possible_truncation, reason = "masked to one byte each")]
    Color::Rgb((hex >> 16) as u8, (hex >> 8) as u8, hex as u8)
}

impl Palette {
    #[must_use]
    #[allow(clippy::too_many_lines, reason = "the palettes spelled out")]
    pub const fn of(kind: PaletteKind) -> Self {
        match kind {
            PaletteKind::Dark => Self {
                screen_bg: rgb(0x0011_131a),
                panel_bg: rgb(0x0016_1922),
                panel_fg: rgb(0x00c5_cad6),
                border: rgb(0x0034_3a4a),
                border_active: rgb(0x007a_a2f7),
                title: rgb(0x008a_93a8),
                title_active_fg: rgb(0x0011_131a),
                title_active_bg: rgb(0x007a_a2f7),
                header: rgb(0x0063_6c86),
                dir: rgb(0x00e6_eaf2),
                exec: rgb(0x009e_ce6a),
                link: rgb(0x007d_cfff),
                broken: rgb(0x00f7_768e),
                hidden: rgb(0x005d_6478),
                archive: rgb(0x00e0_af68),
                media: rgb(0x00bb_9af7),
                doc: rgb(0x0073_daca),
                code: rgb(0x00a9_b8ff),
                temp: rgb(0x006b_7089),
                cursor_fg: rgb(0x00ff_ffff),
                cursor_bg: rgb(0x002b_3350),
                cursor_keeps_color: true,
                selected: rgb(0x00ff_9e64),
                status: rgb(0x00a9_b1c6),
                info: rgb(0x007a_a2f7),
                cmd_fg: rgb(0x00c5_cad6),
                cmd_bg: rgb(0x0011_131a),
                prompt: rgb(0x009e_ce6a),
                key_num_fg: rgb(0x007a_a2f7),
                key_num_bg: rgb(0x0011_131a),
                key_label_fg: rgb(0x00b4_bbcc),
                key_label_bg: rgb(0x0021_2636),
                dialog_fg: rgb(0x00c5_cad6),
                dialog_bg: rgb(0x001e_2230),
                dialog_border: rgb(0x007a_a2f7),
                dialog_title: rgb(0x007a_a2f7),
                input_fg: rgb(0x00e6_eaf2),
                input_bg: rgb(0x002a_3042),
                focus_fg: rgb(0x0011_131a),
                focus_bg: rgb(0x007a_a2f7),
                button_fg: rgb(0x00c5_cad6),
                button_bg: rgb(0x002a_3042),
                danger_fg: rgb(0x00f2_d5da),
                danger_bg: rgb(0x0038_1c26),
                danger_border: rgb(0x00f7_768e),
            },
            PaletteKind::FarBlue => Self {
                screen_bg: rgb(0x0000_0000),
                panel_bg: rgb(0x0000_0080),
                panel_fg: rgb(0x0000_ffff),
                border: rgb(0x0000_ffff),
                border_active: rgb(0x0000_ffff),
                title: rgb(0x0000_ffff),
                title_active_fg: rgb(0x0000_0000),
                title_active_bg: rgb(0x0000_aaaa),
                header: rgb(0x00ff_ff00),
                dir: rgb(0x00ff_ffff),
                exec: rgb(0x0055_ff55),
                link: rgb(0x0055_ffff),
                broken: rgb(0x00ff_5555),
                hidden: rgb(0x0000_aaaa),
                archive: rgb(0x00ff_55ff),
                media: rgb(0x00ff_ff55),
                doc: rgb(0x00ff_ffaa),
                code: rgb(0x00aa_aaff),
                temp: rgb(0x0000_8888),
                cursor_fg: rgb(0x0000_0000),
                cursor_bg: rgb(0x0000_aaaa),
                cursor_keeps_color: false,
                selected: rgb(0x00ff_ff00),
                status: rgb(0x0000_ffff),
                info: rgb(0x0000_ffff),
                cmd_fg: rgb(0x00c0_c0c0),
                cmd_bg: rgb(0x0000_0000),
                prompt: rgb(0x00c0_c0c0),
                key_num_fg: rgb(0x00c0_c0c0),
                key_num_bg: rgb(0x0000_0000),
                key_label_fg: rgb(0x0000_0000),
                key_label_bg: rgb(0x0000_aaaa),
                dialog_fg: rgb(0x0000_0000),
                dialog_bg: rgb(0x00c0_c0c0),
                dialog_border: rgb(0x0000_0000),
                dialog_title: rgb(0x0000_0000),
                input_fg: rgb(0x0000_0000),
                input_bg: rgb(0x0000_aaaa),
                focus_fg: rgb(0x0000_0000),
                focus_bg: rgb(0x0000_aaaa),
                button_fg: rgb(0x0000_0000),
                button_bg: rgb(0x00c0_c0c0),
                danger_fg: rgb(0x00ff_ffff),
                danger_bg: rgb(0x00aa_0000),
                danger_border: rgb(0x00ff_ffff),
            },
            PaletteKind::Light => Self {
                screen_bg: rgb(0x00e6_e7ec),
                panel_bg: rgb(0x00fb_fbfd),
                panel_fg: rgb(0x002b_2f3a),
                border: rgb(0x00c3_c7d1),
                border_active: rgb(0x003b_6fd4),
                title: rgb(0x006b_7080),
                title_active_fg: rgb(0x00ff_ffff),
                title_active_bg: rgb(0x003b_6fd4),
                header: rgb(0x0090_95a2),
                dir: rgb(0x0015_1820),
                exec: rgb(0x002e_7d32),
                link: rgb(0x000b_7fa6),
                broken: rgb(0x00c6_2828),
                hidden: rgb(0x009a_a0ab),
                archive: rgb(0x00b5_651d),
                media: rgb(0x008e_44ad),
                doc: rgb(0x0000_7a6c),
                code: rgb(0x0039_49ab),
                temp: rgb(0x00b0_b4be),
                cursor_fg: rgb(0x0015_1820),
                cursor_bg: rgb(0x00d6_e3fb),
                cursor_keeps_color: true,
                selected: rgb(0x00d3_5400),
                status: rgb(0x004a_4f5c),
                info: rgb(0x003b_6fd4),
                cmd_fg: rgb(0x002b_2f3a),
                cmd_bg: rgb(0x00e6_e7ec),
                prompt: rgb(0x002e_7d32),
                key_num_fg: rgb(0x003b_6fd4),
                key_num_bg: rgb(0x00e6_e7ec),
                key_label_fg: rgb(0x002b_2f3a),
                key_label_bg: rgb(0x00d3_d6df),
                dialog_fg: rgb(0x002b_2f3a),
                dialog_bg: rgb(0x00ff_ffff),
                dialog_border: rgb(0x003b_6fd4),
                dialog_title: rgb(0x003b_6fd4),
                input_fg: rgb(0x0015_1820),
                input_bg: rgb(0x00e9_edf5),
                focus_fg: rgb(0x00ff_ffff),
                focus_bg: rgb(0x003b_6fd4),
                button_fg: rgb(0x002b_2f3a),
                button_bg: rgb(0x00e3_e6ee),
                danger_fg: rgb(0x005c_1a1a),
                danger_bg: rgb(0x00fd_ecea),
                danger_border: rgb(0x00c6_2828),
            },
            PaletteKind::Mc => Self {
                screen_bg: rgb(0x0000_0000),
                panel_bg: rgb(0x0000_00aa),
                panel_fg: rgb(0x00aa_aaaa),
                border: rgb(0x00aa_aaaa),
                border_active: rgb(0x00ff_ffff),
                title: rgb(0x00aa_aaaa),
                title_active_fg: rgb(0x0000_0000),
                title_active_bg: rgb(0x0000_aaaa),
                header: rgb(0x00ff_ff55),
                dir: rgb(0x00ff_ffff),
                exec: rgb(0x0055_ff55),
                link: rgb(0x00aa_aaaa),
                broken: rgb(0x00ff_5555),
                hidden: rgb(0x0055_55ff),
                archive: rgb(0x00ff_55ff),
                media: rgb(0x0055_ffff),
                doc: rgb(0x00aa_aaaa),
                code: rgb(0x00aa_aaaa),
                temp: rgb(0x0055_5555),
                cursor_fg: rgb(0x0000_0000),
                cursor_bg: rgb(0x0000_aaaa),
                cursor_keeps_color: false,
                selected: rgb(0x00ff_ff55),
                status: rgb(0x00aa_aaaa),
                info: rgb(0x00ff_ff55),
                cmd_fg: rgb(0x00aa_aaaa),
                cmd_bg: rgb(0x0000_0000),
                prompt: rgb(0x00aa_aaaa),
                key_num_fg: rgb(0x00aa_aaaa),
                key_num_bg: rgb(0x0000_0000),
                key_label_fg: rgb(0x0000_0000),
                key_label_bg: rgb(0x0000_aaaa),
                dialog_fg: rgb(0x0000_0000),
                dialog_bg: rgb(0x00aa_aaaa),
                dialog_border: rgb(0x00ff_ffff),
                dialog_title: rgb(0x0000_00aa),
                input_fg: rgb(0x0000_0000),
                input_bg: rgb(0x0000_aaaa),
                focus_fg: rgb(0x0000_0000),
                focus_bg: rgb(0x0000_aaaa),
                button_fg: rgb(0x0000_0000),
                button_bg: rgb(0x00aa_aaaa),
                danger_fg: rgb(0x00ff_ffff),
                danger_bg: rgb(0x00aa_0000),
                danger_border: rgb(0x00ff_ffff),
            },
            PaletteKind::Dracula => Self {
                screen_bg: rgb(0x0021_222c),
                panel_bg: rgb(0x0028_2a36),
                panel_fg: rgb(0x00f8_f8f2),
                border: rgb(0x0044_475a),
                border_active: rgb(0x00bd_93f9),
                title: rgb(0x0062_72a4),
                title_active_fg: rgb(0x0028_2a36),
                title_active_bg: rgb(0x00bd_93f9),
                header: rgb(0x0062_72a4),
                dir: rgb(0x00f8_f8f2),
                exec: rgb(0x0050_fa7b),
                link: rgb(0x008b_e9fd),
                broken: rgb(0x00ff_5555),
                hidden: rgb(0x0062_72a4),
                archive: rgb(0x00ff_b86c),
                media: rgb(0x00ff_79c6),
                doc: rgb(0x00f1_fa8c),
                code: rgb(0x00bd_93f9),
                temp: rgb(0x0062_72a4),
                cursor_fg: rgb(0x00f8_f8f2),
                cursor_bg: rgb(0x0044_475a),
                cursor_keeps_color: true,
                selected: rgb(0x00f1_fa8c),
                status: rgb(0x00f8_f8f2),
                info: rgb(0x00bd_93f9),
                cmd_fg: rgb(0x00f8_f8f2),
                cmd_bg: rgb(0x0021_222c),
                prompt: rgb(0x0050_fa7b),
                key_num_fg: rgb(0x00ff_79c6),
                key_num_bg: rgb(0x0021_222c),
                key_label_fg: rgb(0x00f8_f8f2),
                key_label_bg: rgb(0x0034_3746),
                dialog_fg: rgb(0x00f8_f8f2),
                dialog_bg: rgb(0x0034_3746),
                dialog_border: rgb(0x00bd_93f9),
                dialog_title: rgb(0x00ff_79c6),
                input_fg: rgb(0x00f8_f8f2),
                input_bg: rgb(0x0044_475a),
                focus_fg: rgb(0x0028_2a36),
                focus_bg: rgb(0x00bd_93f9),
                button_fg: rgb(0x00f8_f8f2),
                button_bg: rgb(0x0044_475a),
                danger_fg: rgb(0x00f8_f8f2),
                danger_bg: rgb(0x004a_2030),
                danger_border: rgb(0x00ff_5555),
            },
        }
    }
}

macro_rules! roles {
    ($($field:ident => $cs:literal, $en:literal;)*) => {
        impl Palette {
            /// Names of the colors that can be changed (`[colors.<palette>]`).
            pub const ROLES: &[&str] = &[$(stringify!($field),)*];

            /// What a color is used for.
            #[must_use]
            pub fn role_label(role: &str) -> Option<&'static str> {
                match role {
                    $(stringify!($field) => Some(nearmc_core::t!($cs, $en)),)*
                    _ => None,
                }
            }

            #[must_use]
            pub fn get(&self, role: &str) -> Option<Color> {
                match role {
                    $(stringify!($field) => Some(self.$field),)*
                    _ => None,
                }
            }

            /// Changes a color; `false` for an unknown name.
            pub fn set(&mut self, role: &str, color: Color) -> bool {
                match role {
                    $(stringify!($field) => self.$field = color,)*
                    _ => return false,
                }
                true
            }
        }
    };
}

roles! {
    screen_bg => "pozadí obrazovky", "screen background";
    panel_bg => "pozadí panelu", "panel background";
    panel_fg => "text panelu", "panel text";
    border => "rámeček panelu", "panel frame";
    border_active => "rámeček aktivního panelu", "active panel frame";
    title => "titulek panelu", "panel title";
    title_active_fg => "titulek aktivního panelu", "active panel title";
    title_active_bg => "pozadí titulku aktivního panelu", "active panel title background";
    header => "záhlaví sloupců", "column headers";
    dir => "adresáře", "folders";
    exec => "spustitelné soubory", "executables";
    link => "odkazy", "links";
    broken => "rozbité odkazy", "broken links";
    hidden => "skryté soubory", "hidden files";
    archive => "archivy", "archives";
    media => "média", "media";
    doc => "dokumenty", "documents";
    code => "zdrojové kódy", "source code";
    temp => "dočasné soubory", "temporary files";
    cursor_fg => "text pod kurzorem", "cursor text";
    cursor_bg => "kurzor", "cursor";
    selected => "označené soubory", "selected files";
    status => "stavový řádek panelu", "panel status line";
    info => "informace", "information";
    cmd_fg => "příkazová řádka", "command line";
    cmd_bg => "pozadí příkazové řádky", "command line background";
    prompt => "prompt", "prompt";
    key_num_fg => "čísla kláves dole", "key numbers";
    key_num_bg => "pozadí čísel kláves", "key numbers background";
    key_label_fg => "popisky kláves", "key labels";
    key_label_bg => "pozadí popisků kláves", "key labels background";
    dialog_fg => "text dialogu", "dialog text";
    dialog_bg => "pozadí dialogu", "dialog background";
    dialog_border => "rámeček dialogu", "dialog frame";
    dialog_title => "titulek dialogu", "dialog title";
    input_fg => "text vstupního pole", "input text";
    input_bg => "pozadí vstupního pole", "input background";
    focus_fg => "text vybrané položky", "focused item text";
    focus_bg => "vybraná položka", "focused item";
    button_fg => "text tlačítka", "button text";
    button_bg => "tlačítko", "button";
    danger_fg => "text varování", "warning text";
    danger_bg => "pozadí varování", "warning background";
    danger_border => "rámeček varování", "warning frame";
}

/// `#rrggbb` to a color.
#[must_use]
pub fn parse_hex(text: &str) -> Option<Color> {
    let hex = text.trim().strip_prefix('#')?;
    u32::from_str_radix(hex, 16).ok().filter(|_| hex.len() == 6 && hex.is_ascii()).map(rgb)
}

/// A color as `#rrggbb` (`?` for colors that are not RGB).
#[must_use]
pub fn hex(color: Color) -> String {
    match color {
        Color::Rgb(r, g, b) => format!("#{r:02x}{g:02x}{b:02x}"),
        _ => "?".to_string(),
    }
}

/// A highlighting rule as written in the configuration: masks and a color,
/// either a palette role (`archive`, `media`, `doc`, `code`, `temp`, `exec`,
/// `link`, `hidden`, `dir`, `broken`, `selected`, `fg`) or `#rrggbb`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Highlight {
    pub masks: String,
    pub color: String,
}

impl Highlight {
    /// The default groups: temporary files, archives, media, documents, code.
    #[must_use]
    pub fn defaults() -> Vec<Self> {
        [
            ("*~,*.bak,*.tmp,*.temp,*.swp,*.old,*.orig,*.log,*.part,*.crdownload", "temp"),
            ("*.zip,*.tar,*.gz,*.tgz,*.xz,*.txz,*.zst,*.bz2,*.7z,*.rar,*.deb,*.rpm,*.jar,*.apk,*.iso,*.cab", "archive"),
            (
                "*.png,*.jpg,*.jpeg,*.gif,*.webp,*.svg,*.bmp,*.ico,*.tif,*.tiff,*.heic,*.avif,\
                 *.mp3,*.flac,*.wav,*.ogg,*.opus,*.m4a,*.mp4,*.mkv,*.avi,*.mov,*.webm",
                "media",
            ),
            ("*.pdf,*.doc,*.docx,*.odt,*.xls,*.xlsx,*.ods,*.ppt,*.pptx,*.odp,*.md,*.txt,*.rtf,*.epub,*.csv", "doc"),
            (
                "*.rs,*.c,*.h,*.cc,*.cpp,*.hpp,*.py,*.js,*.mjs,*.ts,*.tsx,*.jsx,*.go,*.java,*.kt,*.php,*.rb,*.lua,\
                 *.zig,*.cs,*.sh,*.bash,*.html,*.css,*.scss,*.vue,*.svelte,*.json,*.toml,*.yaml,*.yml,*.xml,*.sql",
                "code",
            ),
        ]
        .into_iter()
        .map(|(masks, color)| Self { masks: masks.split_whitespace().collect(), color: color.to_string() })
        .collect()
    }
}

/// Where a highlight takes its color from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ColorRef {
    Archive,
    Media,
    Doc,
    Code,
    Temp,
    Exec,
    Link,
    Hidden,
    Dir,
    Broken,
    Selected,
    Fg,
    Rgb(Color),
}

impl ColorRef {
    fn parse(text: &str) -> Option<Self> {
        let text = text.trim();
        if text.starts_with('#') {
            return parse_hex(text).map(Self::Rgb);
        }
        Some(match text.to_ascii_lowercase().as_str() {
            "archive" => Self::Archive,
            "media" => Self::Media,
            "doc" => Self::Doc,
            "code" => Self::Code,
            "temp" => Self::Temp,
            "exec" => Self::Exec,
            "link" => Self::Link,
            "hidden" => Self::Hidden,
            "dir" => Self::Dir,
            "broken" => Self::Broken,
            "selected" => Self::Selected,
            "fg" => Self::Fg,
            _ => return None,
        })
    }

    const fn resolve(self, p: &Palette) -> Color {
        match self {
            Self::Archive => p.archive,
            Self::Media => p.media,
            Self::Doc => p.doc,
            Self::Code => p.code,
            Self::Temp => p.temp,
            Self::Exec => p.exec,
            Self::Link => p.link,
            Self::Hidden => p.hidden,
            Self::Dir => p.dir,
            Self::Broken => p.broken,
            Self::Selected => p.selected,
            Self::Fg => p.panel_fg,
            Self::Rgb(color) => color,
        }
    }
}

#[derive(Debug)]
struct HighlightRule {
    masks: MaskSet,
    color: ColorRef,
}

#[derive(Clone, Debug)]
pub struct Theme {
    pub style: LineStyle,
    pub palette: PaletteKind,
    pub lines: Lines,
    pub colors: Palette,
    /// Icons in front of names.
    pub icons: IconSet,
    highlights: Arc<[HighlightRule]>,
}

impl Default for Theme {
    fn default() -> Self {
        Self::new(LineStyle::default(), PaletteKind::default())
    }
}

impl Theme {
    #[must_use]
    pub fn new(style: LineStyle, palette: PaletteKind) -> Self {
        Self {
            style,
            palette,
            lines: Lines::of(style),
            colors: Palette::of(palette),
            icons: IconSet::Off,
            highlights: Arc::from([]),
        }
        .with_highlights(&Highlight::defaults())
    }

    /// Replaces the highlighting rules (rules with an unknown color are skipped).
    #[must_use]
    pub fn with_highlights(mut self, rules: &[Highlight]) -> Self {
        let rules: Vec<HighlightRule> = rules
            .iter()
            .filter_map(|r| {
                ColorRef::parse(&r.color).map(|color| HighlightRule { masks: MaskSet::new(&r.masks), color })
            })
            .collect();
        self.highlights = Arc::from(rules);
        self
    }

    pub fn set_style(&mut self, style: LineStyle) {
        self.style = style;
        self.lines = Lines::of(style);
    }

    pub fn set_palette(&mut self, palette: PaletteKind) {
        self.palette = palette;
        self.colors = Palette::of(palette);
    }

    /// The palette's own colors with these changed (role → `#rrggbb`);
    /// returns what it did not understand.
    pub fn set_colors<'a>(&mut self, changes: impl IntoIterator<Item = (&'a String, &'a String)>) -> Vec<String> {
        self.colors = Palette::of(self.palette);
        let mut errors = Vec::new();
        for (role, value) in changes {
            match parse_hex(value) {
                Some(color) if self.colors.set(role, color) => {}
                _ => errors.push(format!("{role} = \"{value}\"")),
            }
        }
        errors
    }

    /// Color of the first highlighting rule matching `name`.
    #[must_use]
    pub fn highlight(&self, name: &str) -> Option<Color> {
        self.highlights.iter().find(|r| r.masks.matches(name)).map(|r| r.color.resolve(&self.colors))
    }

    #[must_use]
    /// A complete cell style: it also clears bold and the like left by
    /// what was drawn below (a dialog over selected files).
    pub fn style(fg: Color, bg: Color) -> Style {
        Style::new().fg(fg).bg(bg).remove_modifier(Modifier::all())
    }

    #[must_use]
    pub fn bold(fg: Color, bg: Color) -> Style {
        Self::style(fg, bg).add_modifier(Modifier::BOLD)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn roles_and_changes() {
        assert_eq!(Palette::ROLES.len(), 44);
        let p = Palette::of(PaletteKind::Dark);
        for role in Palette::ROLES {
            assert!(p.get(role).is_some() && Palette::role_label(role).is_some(), "{role}");
        }
        assert_eq!(hex(p.dir), "#e6eaf2");
        assert_eq!(parse_hex(" #E6EAF2 "), Some(p.dir));
        assert_eq!(parse_hex("#e6eaf"), None);
        let mut theme = Theme::new(LineStyle::Modern, PaletteKind::Dark);
        let changes: Vec<(String, String)> =
            [("dir", "#ff0000"), ("nic", "#000000"), ("exec", "zelená")].map(|(a, b)| (a.into(), b.into())).into();
        let errors = theme.set_colors(changes.iter().map(|(a, b)| (a, b)));
        assert_eq!(theme.colors.dir, Color::Rgb(255, 0, 0));
        assert_eq!(theme.colors.exec, p.exec);
        assert_eq!(errors, ["nic = \"#000000\"", "exec = \"zelená\""]);
        // Back to the palette's own colors.
        theme.set_colors([]);
        assert_eq!(theme.colors.dir, p.dir);
    }

    #[test]
    fn highlighting_rules() {
        let theme = Theme::default();
        assert_eq!(theme.highlight("backup.tar.GZ"), Some(theme.colors.archive));
        assert_eq!(theme.highlight("main.rs"), Some(theme.colors.code));
        assert_eq!(theme.highlight("build.log"), Some(theme.colors.temp));
        assert_eq!(theme.highlight("Makefile"), None);
        let custom = theme.with_highlights(&[
            Highlight { masks: "*.rs".into(), color: "#ff0000".into() },
            Highlight { masks: "*".into(), color: "nonsense".into() },
        ]);
        assert_eq!(custom.highlight("lib.rs"), Some(Color::Rgb(255, 0, 0)));
        assert_eq!(custom.highlight("x.txt"), None);
    }
}
