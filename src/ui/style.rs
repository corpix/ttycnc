use egui::{Color32, CornerRadius, FontFamily, FontId, Style, TextStyle};

use crate::dialect::State;
use crate::machine::{Link, Snapshot};

pub const BUTTON: f32 = 40.0;
pub const PAD: f32 = 46.0;

pub fn apply(ctx: &egui::Context) {
    ctx.all_styles_mut(|style| {
        style.text_styles = [
            (
                TextStyle::Small,
                FontId::new(11.0, FontFamily::Proportional),
            ),
            (TextStyle::Body, FontId::new(14.0, FontFamily::Proportional)),
            (
                TextStyle::Button,
                FontId::new(15.0, FontFamily::Proportional),
            ),
            (
                TextStyle::Heading,
                FontId::new(18.0, FontFamily::Proportional),
            ),
            (
                TextStyle::Monospace,
                FontId::new(14.0, FontFamily::Monospace),
            ),
            (
                TextStyle::Name("dro".into()),
                FontId::new(22.0, FontFamily::Monospace),
            ),
        ]
        .into();
        style.spacing.item_spacing = egui::vec2(4.0, 4.0);
        style.spacing.button_padding = egui::vec2(6.0, 4.0);
        style.spacing.interact_size.y = 30.0;
        style.spacing.scroll.bar_width = 14.0;
        style.animation_time = 0.0;
        square(style);
    });
}

fn square(style: &mut Style) {
    let v = &mut style.visuals;
    v.window_corner_radius = CornerRadius::ZERO;
    v.menu_corner_radius = CornerRadius::ZERO;
    for w in [
        &mut v.widgets.noninteractive,
        &mut v.widgets.inactive,
        &mut v.widgets.hovered,
        &mut v.widgets.active,
        &mut v.widgets.open,
    ] {
        w.corner_radius = CornerRadius::ZERO;
    }
}

pub fn dro() -> TextStyle {
    TextStyle::Name("dro".into())
}

pub fn state_label(snapshot: &Snapshot) -> (String, Color32) {
    if snapshot.validation_error.is_some() {
        return ("Invalid".into(), Color32::from_rgb(183, 28, 28));
    }
    if snapshot.link != Link::Ready && snapshot.status.is_none() {
        let text = match snapshot.link {
            Link::Offline => "Offline",
            Link::Opening => "Opening",
            Link::Syncing => "Syncing",
            Link::Ready => "",
        };
        return (text.into(), Color32::from_gray(90));
    }
    match snapshot.state() {
        Some(State::Idle) => ("Idle".into(), Color32::from_rgb(56, 142, 60)),
        Some(State::Run) => ("Run".into(), Color32::from_rgb(25, 118, 210)),
        Some(State::Jog) => ("Jog".into(), Color32::from_rgb(0, 131, 143)),
        Some(State::Hold(n)) => (format!("Hold:{n}"), Color32::from_rgb(230, 145, 0)),
        Some(State::Door(n)) => (format!("Door:{n}"), Color32::from_rgb(230, 145, 0)),
        Some(State::Alarm) => ("Alarm".into(), Color32::from_rgb(211, 47, 47)),
        Some(State::Check) => ("Check".into(), Color32::from_rgb(117, 117, 117)),
        Some(State::Home) => ("Home".into(), Color32::from_rgb(123, 31, 162)),
        Some(State::Sleep) => ("Sleep".into(), Color32::from_gray(90)),
        Some(State::Unknown(s)) => (s.clone(), Color32::from_gray(90)),
        None => ("...".into(), Color32::from_gray(90)),
    }
}

pub fn time(seconds: f64) -> String {
    let s = seconds.max(0.0).round() as u64;
    if s >= 3600 {
        format!("{}:{:02}:{:02}", s / 3600, s / 60 % 60, s % 60)
    } else {
        format!("{}:{:02}", s / 60, s % 60)
    }
}

pub fn number(v: Option<f64>) -> String {
    match v {
        Some(v) => format!("{v:9.3}"),
        None => "      ---".into(),
    }
}

pub fn step(v: f64) -> String {
    let s = format!("{v}");
    s.strip_prefix("0.").map(|r| format!(".{r}")).unwrap_or(s)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn corners_are_square() {
        let ctx = egui::Context::default();
        apply(&ctx);
        for theme in [egui::Theme::Dark, egui::Theme::Light] {
            let style = ctx.style_of(theme);
            let v = &style.visuals;
            let w = &v.widgets;
            let radii = [
                v.window_corner_radius,
                v.menu_corner_radius,
                w.noninteractive.corner_radius,
                w.inactive.corner_radius,
                w.hovered.corner_radius,
                w.active.corner_radius,
                w.open.corner_radius,
            ];
            assert!(radii.iter().all(|r| *r == CornerRadius::ZERO));
        }
    }

    #[test]
    fn state_shows_while_connecting() {
        let mut snap = Snapshot {
            link: Link::Syncing,
            ..Snapshot::default()
        };
        assert_eq!(state_label(&snap).0, "Syncing");
        snap.status = Some(crate::dialect::Status::new(State::Home));
        assert_eq!(state_label(&snap).0, "Home");
    }

    #[test]
    fn formats() {
        assert_eq!(time(59.6), "1:00");
        assert_eq!(time(3725.0), "1:02:05");
        assert_eq!(number(Some(-1.5)), "   -1.500");
        assert_eq!(step(0.01), ".01");
        assert_eq!(step(10.0), "10");
    }
}
