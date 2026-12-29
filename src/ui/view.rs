use std::sync::Arc;

use egui::{Color32, CornerRadius, Pos2, Rect, RichText, Sense, Shape, Stroke, StrokeKind, Ui};

use super::app::App;
use super::keys::Action;
use super::style;
use crate::gcode::{Kind, PathPoint, Program};

const MARGIN: f32 = 8.0;
const MIN_STEP: f32 = 0.75;
const PATH_MATCH_MM: f32 = 0.02;
const RAPID: Color32 = Color32::from_gray(90);
const REMAINING: Color32 = Color32::from_gray(200);
const DONE: Color32 = Color32::from_rgb(102, 187, 106);
const ORIGIN: Color32 = Color32::from_rgb(255, 213, 79);
const TOOL: Color32 = Color32::from_rgb(239, 83, 80);

const MAX_ZOOM: f32 = 256.0;
const MIN_ZOOM: f32 = 1.0 / 16.0;
const PAN: f32 = 0.25;

pub struct ViewState {
    pub projection: Projection,
    pub zoom: f32,
    center: Option<[f32; 2]>,
    recenter: bool,
    fit_center: [f32; 2],
    tool: Option<[f32; 2]>,
    span: [f32; 2],
    pub(super) finished_program: Option<Arc<Program>>,
}

impl Default for ViewState {
    fn default() -> Self {
        Self {
            projection: Projection::Top,
            zoom: 1.0,
            center: None,
            recenter: false,
            fit_center: [0.0; 2],
            tool: None,
            span: [1.0; 2],
            finished_program: None,
        }
    }
}

impl ViewState {
    fn current_center(&self) -> [f32; 2] {
        self.center.unwrap_or(self.fit_center)
    }

    pub fn zoom_by(&mut self, factor: f32) {
        let zoom = (self.zoom * factor).clamp(MIN_ZOOM, MAX_ZOOM);
        let f = zoom / self.zoom;
        let c = self.current_center();
        let a = self.tool.unwrap_or(c);
        self.center = Some([a[0] + (c[0] - a[0]) / f, a[1] + (c[1] - a[1]) / f]);
        self.zoom = zoom;
    }

    pub fn fit(&mut self) {
        self.zoom = 1.0;
        self.center = None;
    }

    pub fn pan(&mut self, right: f32, up: f32) {
        let c = self.current_center();
        self.center = Some([
            c[0] + right * PAN * self.span[0],
            c[1] + up * PAN * self.span[1],
        ]);
    }

    pub fn center_on_tool(&mut self) {
        self.recenter = true;
    }

    pub fn set_projection(&mut self, projection: Projection) {
        self.projection = projection;
        self.center = None;
        self.recenter = self.zoom != 1.0;
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Projection {
    Top,
    Bottom,
    Left,
    Right,
    Iso,
}

impl Projection {
    pub const ALL: [Projection; 5] = [
        Projection::Top,
        Projection::Bottom,
        Projection::Left,
        Projection::Right,
        Projection::Iso,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Self::Top => "Top",
            Self::Bottom => "Bottom",
            Self::Left => "Left",
            Self::Right => "Right",
            Self::Iso => "Iso",
        }
    }

    pub fn next(self) -> Self {
        let i = Self::ALL.iter().position(|p| *p == self).unwrap_or(0);
        Self::ALL[(i + 1) % Self::ALL.len()]
    }

    pub fn toward_viewer(self) -> [f32; 3] {
        match self {
            Self::Top => [0.0, 0.0, 1.0],
            Self::Bottom => [0.0, 0.0, -1.0],
            Self::Left => [-1.0, 0.0, 0.0],
            Self::Right => [1.0, 0.0, 0.0],
            Self::Iso => [1.0, -1.0, 1.0],
        }
    }

    pub fn project(self, [x, y, z]: [f32; 3]) -> [f32; 2] {
        match self {
            Self::Top => [x, y],
            Self::Bottom => [x, -y],
            Self::Left => [-y, z],
            Self::Right => [y, z],
            Self::Iso => [
                (x + y) * std::f32::consts::FRAC_1_SQRT_2,
                (y - x + 2.0 * z) / 6f32.sqrt(),
            ],
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Face {
    Top,
    Bottom,
    Left,
    Right,
    Front,
    Back,
}

impl Face {
    const ALL: [(Face, [f32; 3]); 6] = [
        (Face::Top, [0.0, 0.0, 1.0]),
        (Face::Bottom, [0.0, 0.0, -1.0]),
        (Face::Left, [-1.0, 0.0, 0.0]),
        (Face::Right, [1.0, 0.0, 0.0]),
        (Face::Front, [0.0, -1.0, 0.0]),
        (Face::Back, [0.0, 1.0, 0.0]),
    ];

    fn label(self) -> &'static str {
        match self {
            Self::Top => "TOP",
            Self::Bottom => "BOTTOM",
            Self::Left => "LEFT",
            Self::Right => "RIGHT",
            Self::Front => "FRONT",
            Self::Back => "BACK",
        }
    }

    fn projection(self) -> Option<Projection> {
        match self {
            Self::Top => Some(Projection::Top),
            Self::Bottom => Some(Projection::Bottom),
            Self::Left => Some(Projection::Left),
            Self::Right => Some(Projection::Right),
            Self::Front | Self::Back => None,
        }
    }
}

pub struct CubeFace {
    pub face: Face,
    pub facing: f32,
    pub corners: [[f32; 2]; 4],
}

pub fn cube(projection: Projection) -> Vec<CubeFace> {
    let v = projection.toward_viewer();
    let mut faces: Vec<CubeFace> = Face::ALL
        .iter()
        .filter_map(|&(face, n)| {
            let facing = n[0] * v[0] + n[1] * v[1] + n[2] * v[2];
            if facing <= 1e-3 {
                return None;
            }
            let k = n.iter().position(|c| *c != 0.0)?;
            let (a, b) = ((k + 1) % 3, (k + 2) % 3);
            let corners = [(-1.0, -1.0), (1.0, -1.0), (1.0, 1.0), (-1.0, 1.0)].map(|(p, q)| {
                let mut c = n;
                c[a] = p;
                c[b] = q;
                projection.project(c)
            });
            Some(CubeFace {
                face,
                facing,
                corners,
            })
        })
        .collect();
    faces.sort_by(|a, b| a.facing.total_cmp(&b.facing));
    faces
}

fn inside(point: Pos2, polygon: &[Pos2]) -> bool {
    let mut sign = 0.0f32;
    for i in 0..polygon.len() {
        let a = polygon[i];
        let b = polygon[(i + 1) % polygon.len()];
        let cross = (b - a).x * (point - a).y - (b - a).y * (point - a).x;
        if cross != 0.0 {
            if sign != 0.0 && cross.signum() != sign {
                return false;
            }
            sign = cross.signum();
        }
    }
    true
}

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
        Self::around(
            [(min[0] + max[0]) / 2.0, (min[1] + max[1]) / 2.0],
            scale,
            area,
        )
    }

    pub fn around(center: [f32; 2], scale: f32, rect: Rect) -> Self {
        let c = rect.center();
        Self {
            scale,
            origin: Pos2::new(c.x - center[0] * scale, c.y + center[1] * scale),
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
    pos: [f32; 2],
    index: usize,
    line: u32,
    kind: Kind,
}

pub fn decimate(path: &[PathPoint], projection: Projection, tolerance: f32) -> Vec<Dot> {
    let mut out: Vec<Dot> = Vec::with_capacity(path.len().min(65536));
    for (i, p) in path.iter().enumerate() {
        let dot = Dot {
            pos: projection.project(p.pos),
            index: i,
            line: p.line,
            kind: p.kind,
        };
        let keep = match out.last() {
            None => true,
            Some(last) => {
                let d = (last.pos[0] - dot.pos[0]).hypot(last.pos[1] - dot.pos[1]);
                last.kind != dot.kind
                    || d >= tolerance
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

fn active_edge(path: &[PathPoint], line: u32, tool: [f32; 3]) -> Option<usize> {
    let start = path.partition_point(|p| p.line < line).max(1);
    let end = path.partition_point(|p| p.line <= line);
    let mut best = None;
    let mut best_distance = PATH_MATCH_MM * PATH_MATCH_MM;
    for i in start..end {
        if path[i].kind == Kind::Jump {
            continue;
        }
        let a = path[i - 1].pos;
        let delta = [0, 1, 2].map(|axis| path[i].pos[axis] - a[axis]);
        let length_squared = delta.iter().map(|d| d * d).sum::<f32>();
        if length_squared == 0.0 {
            continue;
        }
        let from_start = [0, 1, 2].map(|axis| tool[axis] - a[axis]);
        let fraction = (delta
            .iter()
            .zip(from_start)
            .map(|(d, p)| d * p)
            .sum::<f32>()
            / length_squared)
            .clamp(0.0, 1.0);
        let distance = delta
            .iter()
            .zip(from_start)
            .map(|(d, p)| (p - d * fraction).powi(2))
            .sum::<f32>();
        if distance < best_distance {
            best_distance = distance;
            best = Some(i);
        }
    }
    best
}

pub struct ViewCache {
    program: Arc<Program>,
    rect: Rect,
    scale: f32,
    projection: Projection,
    dots: Vec<Dot>,
}

fn bounds(program: &Program, projection: Projection) -> ([f32; 2], [f32; 2]) {
    let b = &program.bounds;
    if b.is_empty() {
        return ([-1.0, -1.0], [1.0, 1.0]);
    }
    let mut min = [0.0f32; 2];
    let mut max = [0.0f32; 2];
    for corner in 0..8 {
        let pick = |axis: usize| {
            if corner & (1 << axis) == 0 {
                b.min[axis] as f32
            } else {
                b.max[axis] as f32
            }
        };
        let p = projection.project([pick(0), pick(1), pick(2)]);
        for i in 0..2 {
            min[i] = min[i].min(p[i]);
            max[i] = max[i].max(p[i]);
        }
    }
    (min, max)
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
        let job = self
            .snap
            .job
            .as_ref()
            .filter(|j| j.name == loaded.name && j.total == program.lines.len());
        let active_line = job
            .filter(|j| j.errors == 0)
            .and_then(|j| j.executing)
            .and_then(|line| u32::try_from(line).ok());
        let finished = job.is_none()
            && self
                .view
                .finished_program
                .as_ref()
                .is_some_and(|p| Arc::ptr_eq(p, &program));
        let w = self.snap.wpos;
        let projection = self.view.projection;
        let tool_xyz = w.map(|p| p.map(|axis| axis as f32));
        let tool = tool_xyz.map(|p| projection.project(p));
        let mut clicked = None;
        ui.horizontal(|ui| {
            if let Some(job) = job {
                let total = program.lines.len().max(1) as f32;
                ui.label(format!("{:.0}% queued", job.acked as f32 / total * 100.0));
            }
            let zoom = self.view.zoom;
            if zoom > 1.0 {
                ui.label(RichText::new(format!("x{zoom:.0}")).weak());
            } else if zoom < 1.0 {
                ui.label(RichText::new(format!("x1/{:.0}", 1.0 / zoom)).weak());
            }
            ui.label(
                RichText::new(format!(
                    "X{} Y{} Z{}",
                    style::number(w.map(|p| p[0])).trim(),
                    style::number(w.map(|p| p[1])).trim(),
                    style::number(w.map(|p| p[2])).trim()
                ))
                .monospace(),
            );
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                for (label, action) in [
                    (projection.name(), Action::NextProjection),
                    ("Fit", Action::ZoomFit),
                    ("-", Action::ZoomOut),
                    ("+", Action::ZoomIn),
                ] {
                    let button = egui::Button::new(label).min_size(egui::vec2(28.0, 26.0));
                    if ui.add(button).clicked() {
                        clicked = Some(action);
                    }
                }
            });
        });
        if let Some(action) = clicked {
            self.act(action);
        }

        let (response, painter) = ui.allocate_painter(ui.available_size(), Sense::drag());
        let rect = response.rect;
        let (min, max) = bounds(&program, projection);
        let fit = Transform::fit(min, max, rect);
        self.view.fit_center = [(min[0] + max[0]) / 2.0, (min[1] + max[1]) / 2.0];
        self.view.tool = tool;
        if std::mem::take(&mut self.view.recenter) {
            self.view.center = if self.view.zoom == 1.0 && tool.is_none() {
                None
            } else {
                tool.or(self.view.center)
            };
        }
        let scale = fit.scale * self.view.zoom;
        let drag = if response.drag_started() {
            egui::Vec2::ZERO
        } else {
            response.drag_delta()
        };
        if drag != egui::Vec2::ZERO {
            let c = self.view.current_center();
            self.view.center = Some([c[0] - drag.x / scale, c[1] + drag.y / scale]);
        }
        self.view.span = [rect.width() / scale, rect.height() / scale];
        let transform = if self.view.center.is_none() && self.view.zoom == 1.0 {
            fit
        } else {
            Transform::around(self.view.current_center(), scale, rect)
        };
        let fresh = self.view_cache.as_ref().is_some_and(|c| {
            Arc::ptr_eq(&c.program, &program)
                && c.rect == rect
                && c.scale == transform.scale
                && c.projection == projection
        });
        if !fresh {
            self.view_cache = Some(ViewCache {
                dots: decimate(&program.path, projection, MIN_STEP / transform.scale),
                program: program.clone(),
                rect,
                scale: transform.scale,
                projection,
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
        let done_until = if finished {
            u32::MAX
        } else {
            active_line.unwrap_or(0)
        };
        let mut split = active_line
            .zip(tool_xyz)
            .and_then(|(line, xyz)| active_edge(&program.path, line, xyz))
            .zip(tool);
        let mut run: Vec<Pos2> = Vec::new();
        let mut run_stroke = Stroke::NONE;
        let flush = |run: &mut Vec<Pos2>, stroke: Stroke| {
            if run.len() > 1 {
                painter.add(Shape::line(std::mem::take(run), stroke));
            }
            run.clear();
        };
        let mut draw = |pos: [f32; 2], stroke: Stroke| {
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
            run.push(transform.screen(pos[0], pos[1]));
        };
        for dot in &cache.dots {
            if let Some((index, pos)) = split
                && dot.index >= index
            {
                let stroke = if program.path[index].kind == Kind::Rapid {
                    Stroke::new(1.0, RAPID)
                } else {
                    Stroke::new(2.0, DONE)
                };
                draw(pos, stroke);
                split = None;
            }
            let stroke = match dot.kind {
                Kind::Jump => Stroke::NONE,
                Kind::Rapid => Stroke::new(1.0, RAPID),
                Kind::Cut
                    if dot.line < done_until
                        || split.is_some() && Some(dot.line) == active_line =>
                {
                    Stroke::new(2.0, DONE)
                }
                Kind::Cut => Stroke::new(1.0, REMAINING),
            };
            draw(dot.pos, stroke);
        }
        flush(&mut run, run_stroke);

        let o = transform.screen(0.0, 0.0);
        let s = Stroke::new(1.0, ORIGIN);
        for (i, name) in ["X", "Y", "Z"].iter().enumerate() {
            let mut axis = [0.0; 3];
            axis[i] = 1.0;
            let [u, v] = projection.project(axis);
            let dir = egui::vec2(u, -v);
            if dir.length() < 0.1 {
                continue;
            }
            let tip = o + dir.normalized() * 12.0 * dir.length().min(1.0);
            painter.line_segment([o, tip], s);
            painter.text(
                tip + dir.normalized() * 6.0,
                egui::Align2::CENTER_CENTER,
                name,
                egui::FontId::proportional(10.0),
                ORIGIN,
            );
        }

        if let Some(t) = tool {
            let p = transform.screen(t[0], t[1]);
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

        self.view_cube(ui, rect);
        if response.hovered() {
            self.pinch_and_wheel(ui);
        }
    }

    fn view_cube(&mut self, ui: &mut Ui, rect: Rect) {
        let size = 64.0;
        let area = Rect::from_min_size(
            rect.left_bottom() + egui::vec2(4.0, -4.0 - size),
            egui::vec2(size, size),
        );
        let faces = cube(self.view.projection);
        let extent = faces
            .iter()
            .flat_map(|f| f.corners)
            .fold(0.0f32, |m, [u, v]| m.max(u.abs()).max(v.abs()));
        let scale = (size / 2.0 - 2.0) / extent.max(1e-3);
        let c = area.center();
        let to_screen = |[u, v]: [f32; 2]| Pos2::new(c.x + u * scale, c.y - v * scale);
        let response = ui.interact(area, ui.scope_id().with("view cube"), Sense::click());
        let painter = ui.painter();
        let best = faces.last().map(|f| f.face);
        let mut picked = None;
        for f in &faces {
            let points: Vec<Pos2> = f.corners.iter().map(|p| to_screen(*p)).collect();
            let fill = if Some(f.face) == best {
                Color32::from_gray(80)
            } else {
                Color32::from_gray(50)
            };
            if response.clicked()
                && let Some(pointer) = response.interact_pointer_pos()
                && inside(pointer, &points)
            {
                picked = Some(f.face);
            }
            let center = points.iter().fold(egui::Vec2::ZERO, |s, p| s + p.to_vec2()) / 4.0;
            let width = Rect::from_points(&points).width();
            painter.add(Shape::convex_polygon(
                points,
                fill,
                Stroke::new(1.0, Color32::from_gray(150)),
            ));
            let font = egui::FontId::proportional(9.0);
            let color = Color32::from_gray(220);
            let mut galley = painter.layout_no_wrap(f.face.label().into(), font.clone(), color);
            if galley.size().x > width - 6.0 {
                galley = painter.layout_no_wrap(f.face.label()[..1].into(), font, color);
            }
            let at = center.to_pos2() - galley.size() / 2.0;
            painter.galley(at, galley, color);
        }
        if let Some(projection) = picked.and_then(Face::projection) {
            self.act(Action::Projection(projection));
        }
    }

    fn pinch_and_wheel(&mut self, ui: &mut Ui) {
        let (pinch, scroll) = ui.input(|i| {
            let wheel: f32 = i
                .events
                .iter()
                .filter_map(|e| match e {
                    egui::Event::MouseWheel { delta, .. } => Some(delta.y),
                    _ => None,
                })
                .sum();
            (i.zoom_delta(), wheel)
        });
        if pinch != 1.0 {
            self.view.zoom_by(pinch);
        } else if scroll > 0.0 {
            self.act(Action::ZoomIn);
        } else if scroll < 0.0 {
            self.act(Action::ZoomOut);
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

    #[test]
    fn zoom_centers_on_a_point() {
        let t = Transform::around([3.0, -4.0], 40.0, rect());
        assert_eq!(t.screen(3.0, -4.0), rect().center());
        assert_eq!(t.screen(4.0, -4.0), rect().center() + egui::vec2(40.0, 0.0));
        assert_eq!(t.screen(3.0, -3.0), rect().center() - egui::vec2(0.0, 40.0));
    }

    #[test]
    fn side_views_look_along_an_axis() {
        let p = [1.0, 2.0, 3.0];
        assert_eq!(Projection::Top.project(p), [1.0, 2.0]);
        assert_eq!(Projection::Bottom.project(p), [1.0, -2.0]);
        assert_eq!(Projection::Left.project(p), [-2.0, 3.0]);
        assert_eq!(Projection::Right.project(p), [2.0, 3.0]);
        assert_eq!(Projection::Right.next(), Projection::Iso);
        assert_eq!(Projection::Iso.next(), Projection::Top);
    }

    #[test]
    fn iso_shows_x_down_right_y_up_right_z_up() {
        let iso = |p| Projection::Iso.project(p);
        let [xu, xv] = iso([1.0, 0.0, 0.0]);
        let [yu, yv] = iso([0.0, 1.0, 0.0]);
        let [zu, zv] = iso([0.0, 0.0, 1.0]);
        assert!(xu > 0.0 && xv < 0.0);
        assert!(yu > 0.0 && yv > 0.0);
        assert!(zu == 0.0 && zv > 0.0);
        assert!((xu.hypot(xv) - yu.hypot(yv)).abs() < 1e-6);
        assert!((xu.hypot(xv) - zv).abs() < 1e-6);
    }

    #[test]
    fn cube_shows_the_faces_toward_the_viewer() {
        let faces = |p| cube(p).iter().map(|f| f.face).collect::<Vec<_>>();
        assert_eq!(faces(Projection::Top), vec![Face::Top]);
        assert_eq!(faces(Projection::Bottom), vec![Face::Bottom]);
        assert_eq!(faces(Projection::Left), vec![Face::Left]);
        let mut iso = faces(Projection::Iso);
        iso.sort_by_key(|f| *f as u8);
        assert_eq!(iso, vec![Face::Top, Face::Right, Face::Front]);
        let top = &cube(Projection::Top)[0];
        assert_eq!(top.corners.map(|[u, v]| (u, v)).len(), 4);
        assert!(
            top.corners
                .iter()
                .all(|[u, v]| u.abs() == 1.0 && v.abs() == 1.0)
        );
    }

    #[test]
    fn zoom_keeps_the_tool_in_place() {
        let mut v = ViewState {
            fit_center: [10.0, 10.0],
            tool: Some([14.0, 10.0]),
            ..ViewState::default()
        };
        v.zoom_by(2.0);
        assert_eq!(v.zoom, 2.0);
        assert_eq!(v.current_center(), [12.0, 10.0]);
        v.zoom_by(1.0 / 64.0);
        assert_eq!(v.zoom, MIN_ZOOM);
        v.fit();
        assert_eq!((v.zoom, v.center), (1.0, None));
        v.tool = None;
        v.zoom_by(4.0);
        assert_eq!(v.current_center(), [10.0, 10.0]);
    }

    #[test]
    fn pan_moves_a_quarter_of_the_view() {
        let mut v = ViewState {
            fit_center: [0.0, 0.0],
            span: [40.0, 20.0],
            ..ViewState::default()
        };
        v.pan(1.0, 0.0);
        v.pan(0.0, -1.0);
        assert_eq!(v.current_center(), [10.0, -5.0]);
    }

    #[test]
    fn point_in_face() {
        let square = [
            Pos2::new(0.0, 0.0),
            Pos2::new(10.0, 0.0),
            Pos2::new(10.0, 10.0),
            Pos2::new(0.0, 10.0),
        ];
        assert!(inside(Pos2::new(5.0, 5.0), &square));
        assert!(!inside(Pos2::new(15.0, 5.0), &square));
    }

    #[test]
    fn bounds_follow_the_projection() {
        let program = Program::parse(
            "G0 X10 Y20 Z-3\nG1 X30 Y40 Z5 F100\n",
            &crate::gcode::Rates::default(),
            &|_| Vec::new(),
        );
        assert_eq!(
            bounds(&program, Projection::Top),
            ([0.0, 0.0], [30.0, 40.0])
        );
        assert_eq!(
            bounds(&program, Projection::Right),
            ([0.0, -3.0], [40.0, 5.0])
        );
        assert_eq!(
            bounds(&program, Projection::Left),
            ([-40.0, -3.0], [0.0, 5.0])
        );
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
        let mut path = vec![pt(0.0, 0, Kind::Jump)];
        for i in 1..=100 {
            path.push(pt(i as f32 * 0.01, 1, Kind::Cut));
        }
        path.push(pt(1.5, 2, Kind::Rapid));
        path.push(pt(1.51, 3, Kind::Cut));
        let coarse = decimate(&path, Projection::Top, 0.4);
        let kinds: Vec<_> = coarse.iter().map(|d| d.kind).collect();
        assert_eq!(kinds.first(), Some(&Kind::Jump));
        assert_eq!(coarse.last().unwrap().kind, Kind::Cut);
        assert!(coarse.len() < 10, "{}", coarse.len());
        let cut_end = coarse
            .iter()
            .rfind(|d| d.kind == Kind::Cut && d.line == 1)
            .unwrap();
        assert_eq!(cut_end.pos, [1.0, 0.0]);
        assert!(kinds.contains(&Kind::Rapid));
        let fine = decimate(&path, Projection::Top, 0.005);
        assert_eq!(fine.len(), path.len());
    }

    #[test]
    fn active_edge_matches_in_xyz_even_when_iso_paths_overlap() {
        let path = [
            pt(0.0, 0, Kind::Jump),
            pt(10.0, 1, Kind::Cut),
            PathPoint {
                pos: [1.0, -1.0, 1.0],
                line: 2,
                kind: Kind::Jump,
            },
            PathPoint {
                pos: [11.0, -1.0, 1.0],
                line: 3,
                kind: Kind::Cut,
            },
        ];
        let tool = [6.0, -1.0, 1.0];
        assert_eq!(
            Projection::Iso.project(tool),
            Projection::Iso.project([5.0, 0.0, 0.0])
        );
        assert_eq!(active_edge(&path, 3, tool), Some(3));
        assert_eq!(active_edge(&path, 1, tool), None);
        assert_eq!(active_edge(&path, 2, tool), None);
    }
}
