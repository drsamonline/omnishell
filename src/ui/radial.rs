use crate::core::theme::OmniTheme;
use egui::{Align2, Color32, FontId, Pos2, Sense, Stroke, Vec2};
use std::f32::consts::TAU;

#[derive(Debug, Clone, Copy)]
pub enum RadialAction {
    QuickSearch,
    PinActive,
    RollActive,
    Glass75,
    ToggleAwake,
    NightLight,
    MinimizeAll,
    Screenshot,
    SwitchDesktop,
    PanicBoss,
}

pub struct RadialSector {
    pub label: &'static str,
    pub short: &'static str,
    pub action: RadialAction,
}

pub const RADIAL_SECTORS: &[RadialSector] = &[
    RadialSector { label: "Search", short: "SRC", action: RadialAction::QuickSearch },
    RadialSector { label: "Pin Top", short: "PIN", action: RadialAction::PinActive },
    RadialSector { label: "Roll", short: "ROL", action: RadialAction::RollActive },
    RadialSector { label: "Glass 75%", short: "GLS", action: RadialAction::Glass75 },
    RadialSector { label: "Awake", short: "AWK", action: RadialAction::ToggleAwake },
    RadialSector { label: "Night", short: "NLT", action: RadialAction::NightLight },
    RadialSector { label: "Min All", short: "MIN", action: RadialAction::MinimizeAll },
    RadialSector { label: "Capture", short: "CAP", action: RadialAction::Screenshot },
    RadialSector { label: "Desk 1/2", short: "DSK", action: RadialAction::SwitchDesktop },
    RadialSector { label: "PANIC", short: "BOS", action: RadialAction::PanicBoss },
];

/// Renders an interactive Floating Radial Circle Launcher overlay inside `ctx`.
/// Returns `Some(RadialAction)` if a sector was clicked, or `Some(close)` via `open` flag.
pub fn show_radial_launcher(
    ctx: &egui::Context,
    open: &mut bool,
    theme: &OmniTheme,
) -> Option<RadialAction> {
    if !*open {
        return None;
    }
    let mut triggered = None;

    egui::Area::new(egui::Id::new("omnishell_radial_launcher"))
        .anchor(Align2::CENTER_CENTER, Vec2::ZERO)
        .order(egui::Order::Foreground)
        .show(ctx, |ui| {
            let size = Vec2::splat(300.0);
            let (rect, _) = ui.allocate_exact_size(size, Sense::hover());
            let center = rect.center();
            let painter = ui.painter_at(rect);

            // Outer translucent ring backdrop
            painter.circle_filled(center, 144.0, theme.bg.gamma_multiply(0.95));
            painter.circle_stroke(center, 144.0, Stroke::new(2.0_f32, theme.accent));
            painter.circle_stroke(center, 52.0, Stroke::new(1.5_f32, theme.accent2));

            let count = RADIAL_SECTORS.len();
            let ring_r = 96.0;
            let btn_r = 30.0;

            for (i, sec) in RADIAL_SECTORS.iter().enumerate() {
                let angle = (i as f32 / count as f32) * TAU - std::f32::consts::FRAC_PI_2;
                let pos = Pos2::new(center.x + ring_r * angle.cos(), center.y + ring_r * angle.sin());
                let hit_rect = egui::Rect::from_center_size(pos, Vec2::splat(btn_r * 2.0));
                let resp = ui.interact(hit_rect, ui.id().with(("rad", i)), Sense::click());

                let is_panic = matches!(sec.action, RadialAction::PanicBoss);
                let fill = if resp.hovered() {
                    if is_panic { theme.danger } else { theme.accent }
                } else if is_panic {
                    theme.danger.gamma_multiply(0.35)
                } else {
                    theme.card
                };
                let border = if resp.hovered() { theme.accent2 } else { theme.border };

                painter.circle_filled(pos, btn_r, fill);
                painter.circle_stroke(pos, btn_r, Stroke::new(1.5_f32, border));
                painter.text(
                    pos + Vec2::new(0.0, -5.0),
                    Align2::CENTER_CENTER,
                    sec.short,
                    FontId::proportional(11.0),
                    if resp.hovered() { Color32::WHITE } else { theme.accent2 },
                );
                painter.text(
                    pos + Vec2::new(0.0, 9.0),
                    Align2::CENTER_CENTER,
                    sec.label,
                    FontId::proportional(9.5),
                    if resp.hovered() { Color32::WHITE } else { theme.text },
                );

                if resp.clicked() {
                    triggered = Some(sec.action);
                    *open = false;
                }
            }

            // Center close hub
            let hub_rect = egui::Rect::from_center_size(center, Vec2::splat(78.0));
            let hub_resp = ui.interact(hub_rect, ui.id().with("rad_hub"), Sense::click());
            painter.circle_filled(
                center,
                39.0,
                if hub_resp.hovered() { theme.accent.gamma_multiply(0.4) } else { theme.panel },
            );
            painter.text(
                center + Vec2::new(0.0, -6.0),
                Align2::CENTER_CENTER,
                "OMNI",
                FontId::proportional(12.0),
                theme.text,
            );
            painter.text(
                center + Vec2::new(0.0, 9.0),
                Align2::CENTER_CENTER,
                "Close",
                FontId::proportional(10.0),
                theme.muted,
            );
            if hub_resp.clicked() {
                *open = false;
            }
        });

    triggered
}
