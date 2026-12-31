/// COLORREF (`0x00BBGGRR`) helper for Win32 GDI.
pub const fn rgb(r: u8, g: u8, b: u8) -> u32 {
    (r as u32) | ((g as u32) << 8) | ((b as u32) << 16)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ThemePalette {
    pub id: &'static str,
    pub name: &'static str,
    pub dark: bool,
    pub bg: u32,
    pub panel: u32,
    pub card: u32,
    pub border: u32,
    pub hover: u32,
    pub accent: u32,
    pub accent2: u32,
    pub text: u32,
    pub muted: u32,
    pub ok: u32,
    pub danger: u32,
}

/// 13 switchable themes matching `src/core/theme.rs` + WinRust styles.
pub const THEMES: &[ThemePalette] = &[
    ThemePalette {
        id: "slate_indigo", name: "Slate Indigo", dark: true,
        bg: rgb(15, 20, 32), panel: rgb(20, 27, 45),
        card: rgb(24, 32, 50), border: rgb(42, 55, 82), hover: rgb(32, 43, 68),
        accent: rgb(91, 108, 255), accent2: rgb(34, 211, 238),
        text: rgb(236, 242, 255), muted: rgb(148, 163, 184),
        ok: rgb(16, 185, 129), danger: rgb(244, 63, 94),
    },
    ThemePalette {
        id: "normal", name: "WinRust Normal", dark: true,
        bg: rgb(22, 26, 34), panel: rgb(29, 34, 45),
        card: rgb(36, 42, 56), border: rgb(56, 66, 88), hover: rgb(46, 54, 72),
        accent: rgb(0, 120, 212), accent2: rgb(96, 205, 255),
        text: rgb(243, 246, 252), muted: rgb(160, 174, 192),
        ok: rgb(16, 185, 129), danger: rgb(239, 68, 68),
    },
    ThemePalette {
        id: "terminal", name: "Terminal Matrix", dark: true,
        bg: rgb(6, 12, 8), panel: rgb(10, 18, 12),
        card: rgb(14, 24, 16), border: rgb(34, 84, 48), hover: rgb(20, 36, 24),
        accent: rgb(34, 197, 94), accent2: rgb(74, 222, 128),
        text: rgb(209, 250, 229), muted: rgb(110, 180, 130),
        ok: rgb(34, 197, 94), danger: rgb(248, 113, 113),
    },
    ThemePalette {
        id: "tiling", name: "Tiling Amber", dark: true,
        bg: rgb(19, 17, 15), panel: rgb(28, 25, 23),
        card: rgb(36, 32, 29), border: rgb(72, 62, 54), hover: rgb(48, 42, 38),
        accent: rgb(245, 158, 11), accent2: rgb(251, 191, 36),
        text: rgb(254, 243, 199), muted: rgb(180, 165, 145),
        ok: rgb(16, 185, 129), danger: rgb(239, 68, 68),
    },
    ThemePalette {
        id: "ruby", name: "Ruby Garnet", dark: true,
        bg: rgb(24, 10, 16), panel: rgb(36, 14, 23),
        card: rgb(46, 18, 30), border: rgb(92, 34, 56), hover: rgb(62, 24, 40),
        accent: rgb(225, 29, 72), accent2: rgb(251, 113, 133),
        text: rgb(255, 228, 230), muted: rgb(200, 140, 155),
        ok: rgb(16, 185, 129), danger: rgb(244, 63, 94),
    },
    ThemePalette {
        id: "lagoon", name: "Lagoon Teal", dark: true,
        bg: rgb(8, 24, 28), panel: rgb(12, 34, 40),
        card: rgb(16, 44, 52), border: rgb(32, 82, 92), hover: rgb(22, 58, 68),
        accent: rgb(20, 184, 166), accent2: rgb(56, 189, 248),
        text: rgb(224, 250, 248), muted: rgb(130, 185, 190),
        ok: rgb(16, 185, 129), danger: rgb(244, 63, 94),
    },
    ThemePalette {
        id: "sakura", name: "Sakura Lilac", dark: false,
        bg: rgb(252, 244, 248), panel: rgb(248, 234, 242),
        card: rgb(255, 250, 252), border: rgb(228, 192, 212), hover: rgb(244, 222, 234),
        accent: rgb(219, 39, 119), accent2: rgb(168, 85, 247),
        text: rgb(45, 20, 38), muted: rgb(130, 88, 112),
        ok: rgb(5, 150, 105), danger: rgb(225, 29, 72),
    },
    ThemePalette {
        id: "win11_light", name: "Win11 Light", dark: false,
        bg: rgb(243, 244, 246), panel: rgb(235, 237, 240),
        card: rgb(255, 255, 255), border: rgb(209, 213, 219), hover: rgb(234, 236, 240),
        accent: rgb(0, 103, 192), accent2: rgb(14, 165, 233),
        text: rgb(17, 24, 39), muted: rgb(107, 114, 128),
        ok: rgb(5, 150, 105), danger: rgb(220, 38, 38),
    },
    ThemePalette {
        id: "win98", name: "Classic 98", dark: false,
        bg: rgb(192, 192, 192), panel: rgb(212, 208, 200),
        card: rgb(224, 222, 216), border: rgb(128, 128, 128), hover: rgb(212, 208, 200),
        accent: rgb(0, 0, 128), accent2: rgb(16, 132, 208),
        text: rgb(0, 0, 0), muted: rgb(64, 64, 64),
        ok: rgb(0, 128, 0), danger: rgb(192, 0, 0),
    },
    ThemePalette {
        id: "win11_dark", name: "Win11 Dark", dark: true,
        bg: rgb(32, 32, 32), panel: rgb(40, 40, 40),
        card: rgb(45, 45, 45), border: rgb(66, 66, 66), hover: rgb(56, 56, 56),
        accent: rgb(96, 205, 255), accent2: rgb(0, 120, 212),
        text: rgb(255, 255, 255), muted: rgb(157, 157, 157),
        ok: rgb(16, 185, 129), danger: rgb(239, 68, 68),
    },
    ThemePalette {
        id: "win7", name: "Win7 Aero", dark: true,
        bg: rgb(38, 62, 92), panel: rgb(48, 76, 112),
        card: rgb(56, 88, 126), border: rgb(92, 122, 158), hover: rgb(68, 104, 148),
        accent: rgb(112, 200, 255), accent2: rgb(180, 228, 255),
        text: rgb(255, 255, 255), muted: rgb(184, 201, 222),
        ok: rgb(48, 209, 88), danger: rgb(255, 69, 58),
    },
    ThemePalette {
        id: "white_road", name: "White Road", dark: false,
        bg: rgb(247, 245, 240), panel: rgb(238, 233, 222),
        card: rgb(255, 253, 249), border: rgb(226, 220, 207), hover: rgb(238, 233, 222),
        accent: rgb(176, 134, 52), accent2: rgb(217, 169, 76),
        text: rgb(28, 26, 22), muted: rgb(124, 117, 104),
        ok: rgb(5, 150, 105), danger: rgb(220, 38, 38),
    },
    ThemePalette {
        id: "dock", name: "Floating Dock", dark: true,
        bg: rgb(17, 18, 25), panel: rgb(24, 26, 36),
        card: rgb(29, 31, 42), border: rgb(48, 52, 70), hover: rgb(38, 41, 56),
        accent: rgb(124, 134, 255), accent2: rgb(56, 189, 248),
        text: rgb(240, 241, 246), muted: rgb(138, 142, 160),
        ok: rgb(16, 185, 129), danger: rgb(244, 63, 94),
    },
];

pub fn get_theme(id: &str) -> &'static ThemePalette {
    THEMES.iter().find(|t| t.id == id).unwrap_or(&THEMES[0])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_13_themes_present() {
        assert_eq!(THEMES.len(), 13);
        assert_eq!(get_theme("slate_indigo").id, "slate_indigo");
        assert_eq!(get_theme("unknown").id, "slate_indigo");
        assert_eq!(get_theme("win11_dark").id, "win11_dark");
    }
}
