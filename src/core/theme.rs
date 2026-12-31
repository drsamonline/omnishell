use egui::{Color32, CornerRadius, Margin, Stroke, Vec2, Visuals};

#[derive(Debug, Clone, Copy)]
pub struct OmniTheme {
    pub id: &'static str,
    pub name: &'static str,
    pub dark: bool,
    pub bg: Color32,
    pub panel: Color32,
    pub card: Color32,
    pub border: Color32,
    pub accent: Color32,
    pub accent2: Color32,
    pub text: Color32,
    pub muted: Color32,
    pub ok: Color32,
    pub danger: Color32,
}

pub const THEMES: &[OmniTheme] = &[
    OmniTheme {
        id: "slate_indigo", name: "Slate Indigo", dark: true,
        bg: Color32::from_rgb(15, 20, 32), panel: Color32::from_rgb(20, 27, 45),
        card: Color32::from_rgb(24, 32, 50), border: Color32::from_rgb(42, 55, 82),
        accent: Color32::from_rgb(91, 108, 255), accent2: Color32::from_rgb(34, 211, 238),
        text: Color32::from_rgb(236, 242, 255), muted: Color32::from_rgb(148, 163, 184),
        ok: Color32::from_rgb(16, 185, 129), danger: Color32::from_rgb(244, 63, 94),
    },
    OmniTheme {
        id: "normal", name: "WinRust Normal", dark: true,
        bg: Color32::from_rgb(22, 26, 34), panel: Color32::from_rgb(29, 34, 45),
        card: Color32::from_rgb(36, 42, 56), border: Color32::from_rgb(56, 66, 88),
        accent: Color32::from_rgb(0, 120, 212), accent2: Color32::from_rgb(96, 205, 255),
        text: Color32::from_rgb(243, 246, 252), muted: Color32::from_rgb(160, 174, 192),
        ok: Color32::from_rgb(16, 185, 129), danger: Color32::from_rgb(239, 68, 68),
    },
    OmniTheme {
        id: "terminal", name: "Terminal Matrix", dark: true,
        bg: Color32::from_rgb(6, 12, 8), panel: Color32::from_rgb(10, 18, 12),
        card: Color32::from_rgb(14, 24, 16), border: Color32::from_rgb(34, 84, 48),
        accent: Color32::from_rgb(34, 197, 94), accent2: Color32::from_rgb(74, 222, 128),
        text: Color32::from_rgb(209, 250, 229), muted: Color32::from_rgb(110, 180, 130),
        ok: Color32::from_rgb(34, 197, 94), danger: Color32::from_rgb(248, 113, 113),
    },
    OmniTheme {
        id: "tiling", name: "Tiling Amber", dark: true,
        bg: Color32::from_rgb(19, 17, 15), panel: Color32::from_rgb(28, 25, 23),
        card: Color32::from_rgb(36, 32, 29), border: Color32::from_rgb(72, 62, 54),
        accent: Color32::from_rgb(245, 158, 11), accent2: Color32::from_rgb(251, 191, 36),
        text: Color32::from_rgb(254, 243, 199), muted: Color32::from_rgb(180, 165, 145),
        ok: Color32::from_rgb(16, 185, 129), danger: Color32::from_rgb(239, 68, 68),
    },
    OmniTheme {
        id: "ruby", name: "Ruby Garnet", dark: true,
        bg: Color32::from_rgb(24, 10, 16), panel: Color32::from_rgb(36, 14, 23),
        card: Color32::from_rgb(46, 18, 30), border: Color32::from_rgb(92, 34, 56),
        accent: Color32::from_rgb(225, 29, 72), accent2: Color32::from_rgb(251, 113, 133),
        text: Color32::from_rgb(255, 228, 230), muted: Color32::from_rgb(200, 140, 155),
        ok: Color32::from_rgb(16, 185, 129), danger: Color32::from_rgb(244, 63, 94),
    },
    OmniTheme {
        id: "lagoon", name: "Lagoon Teal", dark: true,
        bg: Color32::from_rgb(8, 24, 28), panel: Color32::from_rgb(12, 34, 40),
        card: Color32::from_rgb(16, 44, 52), border: Color32::from_rgb(32, 82, 92),
        accent: Color32::from_rgb(20, 184, 166), accent2: Color32::from_rgb(56, 189, 248),
        text: Color32::from_rgb(224, 250, 248), muted: Color32::from_rgb(130, 185, 190),
        ok: Color32::from_rgb(16, 185, 129), danger: Color32::from_rgb(244, 63, 94),
    },
    OmniTheme {
        id: "sakura", name: "Sakura Lilac", dark: false,
        bg: Color32::from_rgb(252, 244, 248), panel: Color32::from_rgb(248, 234, 242),
        card: Color32::from_rgb(255, 250, 252), border: Color32::from_rgb(228, 192, 212),
        accent: Color32::from_rgb(219, 39, 119), accent2: Color32::from_rgb(168, 85, 247),
        text: Color32::from_rgb(45, 20, 38), muted: Color32::from_rgb(130, 88, 112),
        ok: Color32::from_rgb(5, 150, 105), danger: Color32::from_rgb(225, 29, 72),
    },
    OmniTheme {
        id: "win11_light", name: "Win11 Light", dark: false,
        bg: Color32::from_rgb(243, 244, 246), panel: Color32::from_rgb(235, 237, 240),
        card: Color32::from_rgb(255, 255, 255), border: Color32::from_rgb(209, 213, 219),
        accent: Color32::from_rgb(0, 103, 192), accent2: Color32::from_rgb(14, 165, 233),
        text: Color32::from_rgb(17, 24, 39), muted: Color32::from_rgb(107, 114, 128),
        ok: Color32::from_rgb(5, 150, 105), danger: Color32::from_rgb(220, 38, 38),
    },
    OmniTheme {
        id: "win98", name: "Classic 98", dark: false,
        bg: Color32::from_rgb(192, 192, 192), panel: Color32::from_rgb(212, 208, 200),
        card: Color32::from_rgb(224, 222, 216), border: Color32::from_rgb(128, 128, 128),
        accent: Color32::from_rgb(0, 0, 128), accent2: Color32::from_rgb(16, 132, 208),
        text: Color32::from_rgb(0, 0, 0), muted: Color32::from_rgb(64, 64, 64),
        ok: Color32::from_rgb(0, 128, 0), danger: Color32::from_rgb(192, 0, 0),
    },
];

pub fn get_theme(id: &str) -> &'static OmniTheme {
    THEMES.iter().find(|t| t.id == id).unwrap_or(&THEMES[0])
}

pub fn apply_winrust_style(ctx: &egui::Context, theme: &OmniTheme) {
    let mut style = (*ctx.style()).clone();
    // WinRust-inspired: airy layout spacing, tight zero-waste buttons
    style.spacing.item_spacing = Vec2::new(8.0, 7.0);
    style.spacing.button_padding = Vec2::new(9.0, 4.0);
    style.spacing.window_margin = Margin::same(10);
    style.spacing.indent = 14.0;
    style.spacing.interact_size = Vec2::new(36.0, 24.0);

    let radius = if theme.id == "win98" || theme.id == "terminal" {
        CornerRadius::same(2)
    } else {
        CornerRadius::same(7)
    };

    let mut vis = if theme.dark { Visuals::dark() } else { Visuals::light() };
    vis.panel_fill = theme.bg;
    vis.window_fill = theme.panel;
    vis.extreme_bg_color = theme.card;
    vis.faint_bg_color = theme.panel;
    vis.selection.bg_fill = theme.accent;
    vis.selection.stroke = Stroke::new(1.0_f32, Color32::WHITE);

    vis.widgets.noninteractive.bg_fill = theme.card;
    vis.widgets.noninteractive.bg_stroke = Stroke::new(1.0_f32, theme.border);
    vis.widgets.noninteractive.fg_stroke = Stroke::new(1.0_f32, theme.text);
    vis.widgets.noninteractive.corner_radius = radius;

    vis.widgets.inactive.bg_fill = theme.panel;
    vis.widgets.inactive.bg_stroke = Stroke::new(1.0_f32, theme.border);
    vis.widgets.inactive.fg_stroke = Stroke::new(1.0_f32, theme.text);
    vis.widgets.inactive.corner_radius = radius;

    vis.widgets.hovered.bg_fill = theme.accent.gamma_multiply(0.28);
    vis.widgets.hovered.bg_stroke = Stroke::new(1.0_f32, theme.accent2);
    vis.widgets.hovered.fg_stroke = Stroke::new(1.0_f32, theme.text);
    vis.widgets.hovered.corner_radius = radius;

    vis.widgets.active.bg_fill = theme.accent;
    vis.widgets.active.bg_stroke = Stroke::new(1.0_f32, theme.accent2);
    vis.widgets.active.fg_stroke = Stroke::new(1.0_f32, Color32::WHITE);
    vis.widgets.active.corner_radius = radius;

    style.visuals = vis;
    ctx.set_style(style);
}

pub fn card_frame(theme: &OmniTheme) -> egui::Frame {
    egui::Frame::new()
        .fill(theme.card)
        .stroke(Stroke::new(1.0_f32, theme.border))
        .corner_radius(CornerRadius::same(8))
        .inner_margin(Margin::same(10))
}
