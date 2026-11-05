use std::sync::Arc;

use egui::{Color32, CornerRadius, Pos2, Rect, RichText, Sense, Shape, Stroke, StrokeKind, Ui};

use super::app::App;
use super::style;
use crate::gcode::{Kind, PathPoint, Program};

const MARGIN: f32 = 8.0;
const MIN_STEP: f32 = 0.75;
const RAPID: Color32 = Color32::from_gray(90);
const REMAINING: Color32 = Color32::from_gray(200);
const DONE: Color32 = Color32::from_rgb(102, 187, 106);
const ORIGIN: Color32 = Color32::from_rgb(255, 213, 79);
const TOOL: Color32 = Color32::from_rgb(239, 83, 80);

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Transform {
    scale: f32,
    origin: Pos2,
}

impl Transform {
    pub fn fit(min: [f32; 2], max: [f32; 2], rect: Rect) -> Self {
        let area = rect.shrink(MARGIN);
        let w = (max[0] - min[0]).max(1e-3);
        let h = (max[1] - min[1]).max(1e-3);
        let scale = (area.width() / w).min(area.height() / h);
        let cx = (min[0] + max[0]) / 2.0;
        let cy = (min[1] + max[1]) / 2.0;
        let c = area.center();
        Self {
            scale,
            origin: Pos2::new(c.x - cx * scale, c.y + cy * scale),
        }
    }

    pub fn screen(&self, x: f32, y: f32) -> Pos2 {
        Pos2::new(
            self.origin.x + x * self.scale,
            self.origin.y - y * self.scale,
        )
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Dot {
    pos: Pos2,
    line: u32,
    kind: Kind,
}

pub fn decimate(path: &[PathPoint], t: &Transform) -> Vec<Dot> {
    let mut out: Vec<Dot> = Vec::with_capacity(path.len().min(65536));
    for (i, p) in path.iter().enumerate() {
        let dot = Dot {
            pos: t.screen(p.pos[0], p.pos[1]),
            line: p.line,
            kind: p.kind,
        };
        let keep = match out.last() {
            None => true,
            Some(last) => {
                last.kind != dot.kind
                    || last.pos.distance(dot.pos) >= MIN_STEP
                    || i + 1 == path.len()
                    || path[i + 1].kind != p.kind
            }
        };
        if keep {
            out.push(dot);
        }
    }
    out
}

pub struct ViewCache {
    program: Arc<Program>,
    rect: Rect,
    transform: Transform,
    dots: Vec<Dot>,
}

fn bounds(program: &Program) -> ([f32; 2], [f32; 2]) {
    let b = &program.bounds;
    if b.is_empty() {
        return ([-1.0, -1.0], [1.0, 1.0]);
    }
    (
        [b.min[0].min(0.0) as f32, b.min[1].min(0.0) as f32],
        [b.max[0].max(0.0) as f32, b.max[1].max(0.0) as f32],
    )
}

impl App {
    pub(super) fn view_screen(&mut self, ui: &mut Ui) {
        let Some(loaded) = &self.loaded else {
            ui.centered_and_justified(|ui| {
                ui.label(RichText::new("load a file on the Files screen").weak());
            });
            return;
        };
        let program = loaded.program.clone();
        let acked = self
            .snap
            .job
            .as_ref()
            .filter(|j| j.name == loaded.name && j.total == program.lines.len())
            .map(|j| j.acked as u32);
        let w = self.snap.wpos;
        ui.horizontal(|ui| {
            ui.label(RichText::new(&loaded.name).strong());
            if let Some(acked) = acked {
                let total = program.lines.len().max(1) as f32;
                ui.label(format!("{:.0}%", acked as f32 / total * 100.0));
            }
            let s = program.bounds.size();
            ui.label(RichText::new(format!("{:.1} x {:.1} mm", s[0], s[1])).weak());
            ui.label(
                RichText::new(format!(
                    "X{} Y{} Z{}",
                    style::number(w.map(|p| p[0])).trim(),
                    style::number(w.map(|p| p[1])).trim(),
                    style::number(w.map(|p| p[2])).trim()
                ))
                .monospace(),
            );
        });

        let (response, painter) = ui.allocate_painter(ui.available_size(), Sense::hover());
        let rect = response.rect;
        let fresh = self
            .view_cache
            .as_ref()
            .is_some_and(|c| Arc::ptr_eq(&c.program, &program) && c.rect == rect);
        if !fresh {
            let (min, max) = bounds(&program);
            let transform = Transform::fit(min, max, rect);
            self.view_cache = Some(ViewCache {
                dots: decimate(&program.path, &transform),
                program: program.clone(),
                rect,
                transform,
            });
        }
        let Some(cache) = &self.view_cache else {
            return;
        };

        painter.rect_stroke(
            rect,
            CornerRadius::ZERO,
            Stroke::new(1.0, Color32::from_gray(60)),
            StrokeKind::Inside,
        );
        let painter = painter.with_clip_rect(rect.shrink(1.0));
        let done_until = acked.unwrap_or(0);
        let mut run: Vec<Pos2> = Vec::new();
        let mut run_stroke = Stroke::NONE;
        let flush = |run: &mut Vec<Pos2>, stroke: Stroke| {
            if run.len() > 1 {
                painter.add(Shape::line(std::mem::take(run), stroke));
            }
            run.clear();
        };
        for dot in &cache.dots {
            let stroke = match dot.kind {
                Kind::Jump => Stroke::NONE,
                Kind::Rapid => Stroke::new(1.0, RAPID),
                Kind::Cut if dot.line < done_until => Stroke::new(2.0, DONE),
                Kind::Cut => Stroke::new(1.0, REMAINING),
            };
            if stroke != run_stroke {
                let last = run.last().copied();
                flush(&mut run, run_stroke);
                if let Some(last) = last {
                    run.push(last);
                }
                run_stroke = stroke;
            }
            if stroke == Stroke::NONE {
                run.clear();
            }
            run.push(dot.pos);
        }
        flush(&mut run, run_stroke);

        let o = cache.transform.screen(0.0, 0.0);
        let s = Stroke::new(1.0, ORIGIN);
        painter.line_segment([o - egui::vec2(6.0, 0.0), o + egui::vec2(6.0, 0.0)], s);
        painter.line_segment([o - egui::vec2(0.0, 6.0), o + egui::vec2(0.0, 6.0)], s);

        if let Some(w) = w {
            let p = cache.transform.screen(w[0] as f32, w[1] as f32);
            let inside = rect.shrink(4.0);
            let shown = inside.clamp(p);
            let s = Stroke::new(2.0, TOOL);
            let marker = Rect::from_center_size(shown, egui::vec2(8.0, 8.0));
            if inside.contains(p) {
                painter.rect_filled(marker, CornerRadius::ZERO, TOOL);
            } else {
                painter.rect_stroke(marker, CornerRadius::ZERO, s, StrokeKind::Middle);
            }
            painter.line_segment(
                [shown - egui::vec2(10.0, 0.0), shown + egui::vec2(10.0, 0.0)],
                s,
            );
            painter.line_segment(
                [shown - egui::vec2(0.0, 10.0), shown + egui::vec2(0.0, 10.0)],
                s,
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rect() -> Rect {
        Rect::from_min_size(Pos2::new(0.0, 0.0), egui::vec2(216.0, 116.0))
    }

    #[test]
    fn fit_keeps_aspect_and_flips_y() {
        let t = Transform::fit([0.0, 0.0], [20.0, 10.0], rect());
        assert_eq!(t.scale, 10.0);
        assert_eq!(t.screen(0.0, 0.0), Pos2::new(8.0, 108.0));
        assert_eq!(t.screen(20.0, 10.0), Pos2::new(208.0, 8.0));
        let tall = Transform::fit([0.0, 0.0], [10.0, 50.0], rect());
        assert_eq!(tall.scale, 2.0);
        assert_eq!(tall.screen(5.0, 25.0), rect().center());
    }

    fn pt(x: f32, line: u32, kind: Kind) -> PathPoint {
        PathPoint {
            pos: [x, 0.0, 0.0],
            line,
            kind,
        }
    }

    #[test]
    fn decimation_keeps_ends_and_kind_changes() {
        let t = Transform::fit([0.0, -1.0], [100.0, 1.0], rect());
        let mut path = vec![pt(0.0, 0, Kind::Jump)];
        for i in 1..=100 {
            path.push(pt(i as f32 * 0.01, 1, Kind::Cut));
        }
        path.push(pt(1.5, 2, Kind::Rapid));
        path.push(pt(1.51, 3, Kind::Cut));
        let dots = decimate(&path, &t);
        let kinds: Vec<_> = dots.iter().map(|d| d.kind).collect();
        assert_eq!(kinds.first(), Some(&Kind::Jump));
        assert_eq!(dots.last().unwrap().kind, Kind::Cut);
        assert!(dots.len() < 10, "{}", dots.len());
        let cut_end = dots
            .iter()
            .rfind(|d| d.kind == Kind::Cut && d.line == 1)
            .unwrap();
        assert_eq!(cut_end.pos, t.screen(1.0, 0.0));
        assert!(kinds.contains(&Kind::Rapid));
    }
}
