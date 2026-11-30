//! The design tokens of docs/05 section 2.1, in the two themes, as
//! `0xRRGGBB`. Contrast+ shares every measure with the normal theme and
//! changes colour only.

/// A theme.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Theme {
    Normal,
    /// Contrast+ (`ui.contrast=high`, `Ctrl+F12`).
    Contrast,
}

/// A colour by what it is for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Token {
    /// The ground of the desktop.
    Void,
    /// The top bar and the shelf.
    Base,
    /// Panels and tables.
    Panel,
    /// Buttons and headers.
    Raised,
    /// The selected row.
    Select,
    /// Primary text.
    Text,
    /// Secondary text and column headers.
    Text2,
    /// Hints.
    Muted,
    /// Focus, selection, the trusted band.
    Cyan,
    CyanDeep,
    /// Something failed or was revoked.
    Red,
    /// A decision or a risk.
    Amber,
    /// Hairlines that nothing rests on.
    Border,
    /// Boundaries a person must see.
    BorderStrong,
    /// Behind red text.
    DangerBg,
    /// Behind amber text.
    WarnBg,
}

/// Every token, in the order of the table of docs/05.
pub const TOKENS: [Token; 16] = [
    Token::Void,
    Token::Base,
    Token::Panel,
    Token::Raised,
    Token::Select,
    Token::Text,
    Token::Text2,
    Token::Muted,
    Token::Cyan,
    Token::CyanDeep,
    Token::Red,
    Token::Amber,
    Token::Border,
    Token::BorderStrong,
    Token::DangerBg,
    Token::WarnBg,
];

impl Theme {
    /// The colour of a token in this theme.
    pub const fn rgb(self, token: Token) -> u32 {
        if let Theme::Contrast = self {
            match token {
                Token::Panel | Token::Raised | Token::Select | Token::DangerBg | Token::WarnBg => return 0x00_00_00,
                Token::Text => return 0xFF_FF_FF,
                Token::Text2 | Token::Muted => return 0xAA_B6_C5,
                // Every boundary is drawn in `border-strong`.
                Token::Border => return 0x6B_7F_99,
                _ => {}
            }
        }
        match token {
            Token::Void => 0x06_08_0C,
            Token::Base => 0x0A_0D_12,
            Token::Panel => 0x10_15_1D,
            Token::Raised => 0x18_20_2B,
            Token::Select => 0x1B_2A_38,
            Token::Text => 0xE9_EE_F5,
            Token::Text2 => 0xAA_B6_C5,
            Token::Muted => 0x84_92_A6,
            Token::Cyan => 0x3D_DC_FF,
            Token::CyanDeep => 0x12_A5_CC,
            Token::Red => 0xFF_6B_74,
            Token::Amber => 0xFF_B9_38,
            Token::Border => 0x2A_36_46,
            Token::BorderStrong => 0x6B_7F_99,
            Token::DangerBg => 0x2A_12_16,
            Token::WarnBg => 0x2A_20_10,
        }
    }

    /// The word a line of text has for the theme.
    pub const fn name(self) -> &'static str {
        match self {
            Theme::Normal => "normal",
            Theme::Contrast => "contrast",
        }
    }

    /// What the colour `rgb` is under a modal sheet: each channel through
    /// the dim table, or flat black in Contrast+.
    pub const fn dimmed(self, rgb: u32) -> u32 {
        match self {
            Theme::Normal => {
                let (r, g, b) = (dim((rgb >> 16) as u8), dim((rgb >> 8) as u8), dim(rgb as u8));
                ((r as u32) << 16) | ((g as u32) << 8) | b as u32
            }
            Theme::Contrast => 0,
        }
    }
}

/// A stored channel value under a modal sheet: 0.45 of it, rounded (docs/05
/// section 2.3).
pub const fn dim(value: u8) -> u8 {
    ((value as u32 * 45 + 50) / 100) as u8
}

/// [`dim`] of every value.
pub const DIM: [u8; 256] = {
    let mut table = [0u8; 256];
    let mut value = 0;
    while value < 256 {
        table[value] = dim(value as u8);
        value += 1;
    }
    table
};

/// The panel of the normal theme (docs/05 section 6, stage 1): the two
/// stops of its gradient, the highlight on its top edge and the shadow
/// under its bottom edge.
pub const PANEL_TOP: u32 = 0x13_19_24;
pub const PANEL_BOTTOM: u32 = 0x0E_13_1A;
pub const HIGHLIGHT: u32 = 0x2C_3A_4C;
pub const SHADOW: u32 = 0x04_06_0A;

/// The tokens of the first frame in the normal theme.
pub const VOID: u32 = Theme::Normal.rgb(Token::Void);
pub const BASE: u32 = Theme::Normal.rgb(Token::Base);
pub const CYAN: u32 = Theme::Normal.rgb(Token::Cyan);
