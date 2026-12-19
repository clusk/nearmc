//! Themes = line style (which characters draw frames) + palette (colors).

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
    pub const fn label(self) -> &'static str {
        match self {
            Self::Modern => "Moderní (tenké linky, zaoblené rohy)",
            Self::Minimal => "Minimalistický (bez rámečků)",
            Self::Bold => "Tučný",
            Self::Edge => "Okrajový (tenký rámeček na hraně)",
            Self::FarClassic => "FAR klasik (dvojité čáry)",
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
}

impl PaletteKind {
    pub const ALL: [Self; 3] = [Self::Dark, Self::FarBlue, Self::Light];

    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::Dark => "Tmavé",
            Self::FarBlue => "FAR modré",
            Self::Light => "Světlé",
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
    #[allow(clippy::too_many_lines, reason = "three palettes spelled out")]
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
        }
    }
}

#[derive(Clone, Copy, Debug)]
pub struct Theme {
    pub style: LineStyle,
    pub palette: PaletteKind,
    pub lines: Lines,
    pub colors: Palette,
}

impl Default for Theme {
    fn default() -> Self {
        Self::new(LineStyle::default(), PaletteKind::default())
    }
}

impl Theme {
    #[must_use]
    pub const fn new(style: LineStyle, palette: PaletteKind) -> Self {
        Self { style, palette, lines: Lines::of(style), colors: Palette::of(palette) }
    }

    #[must_use]
    pub fn style(fg: Color, bg: Color) -> Style {
        Style::new().fg(fg).bg(bg)
    }

    #[must_use]
    pub fn bold(fg: Color, bg: Color) -> Style {
        Style::new().fg(fg).bg(bg).add_modifier(Modifier::BOLD)
    }
}
