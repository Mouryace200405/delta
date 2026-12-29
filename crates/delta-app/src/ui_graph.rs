//! The knowledge graph view: notes as nodes, links as edges.
//!
//! Building the graph reads every note, so it happens on a worker thread and the
//! result is cached until the vault changes. A small force simulation refines
//! the initial layout for a few ticks after a build, then rests: an idle graph
//! costs nothing and a dragged node wakes its neighbours just long enough to
//! rearrange. Drawing culls what is off-screen and labels only the nodes worth
//! labelling.

use crate::ui_settings::AppSettings;
use crate::{theme, ui_kit};
use egui::{Align2, Color32, FontId, Pos2, RichText, Rounding, Sense, Shape, Stroke, Vec2};
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::mpsc::{self, Receiver, TryRecvError};
use std::time::Duration;
use delta_core::graph::{self, Dir, Edge, Graph, Limits};
use delta_core::Vault;

/// Preferred distance between linked notes, in normalised graph units.
const IDEAL: f32 = 0.17;
/// Repulsion reaches no further than this; distant pairs are ignored.
const CUTOFF: f32 = 0.55;
/// Pull towards the middle, so loose components do not drift away.
const GRAVITY: f32 = 0.06;
const DAMPING: f32 = 0.62;
/// Longest distance a node may travel in one tick.
const MAX_STEP: f32 = 0.05;
const MAX_TICKS: usize = 3;
const REST_ALPHA: f32 = 0.02;
/// Position limit, so a hot simulation cannot throw nodes off the plane.
const BOUNDS: f32 = 1.4;

pub struct GraphState {
    graph: Option<Graph>,
    /// Node positions while the layout is settling or being dragged.
    sim: Option<Sim>,
    building: Option<Receiver<(Result<Graph, String>, Limits)>>,
    stale: bool,
    limits: Limits,
    zoom: f32,
    pan: Vec2,
    hovered: Option<usize>,
    selected: Option<usize>,
    /// The node currently held by the pointer, if any.
    drag: Option<usize>,
    filter: String,
    error: Option<String>,
}

/// A tiny force-directed layout: springs on the links, local repulsion and a
/// gentle gravity, integrated a few ticks at a time.
struct Sim {
    pos: Vec<[f32; 2]>,
    vel: Vec<[f32; 2]>,
    alpha: f32,
}

impl Sim {
    fn new(graph: &Graph) -> Self {
        Self {
            pos: graph.pos.clone(),
            vel: vec![[0.0; 2]; graph.nodes.len()],
            alpha: if graph.nodes.is_empty() { 0.0 } else { 1.0 },
        }
    }

    fn settle(&self) -> bool {
        self.alpha < REST_ALPHA
    }

    /// One force-directed tick. `pinned` is held in place by the pointer.
    fn step(&mut self, edges: &[Edge], pinned: Option<usize>) {
        let count = self.pos.len();
        if count < 2 {
            self.alpha = 0.0;
            return;
        }

        let mut force = vec![[0.0f32; 2]; count];
        let alpha = self.alpha;

        // Repulsion between nearby nodes only, bucketed so the cost stays near
        // linear instead of comparing every pair.
        let cell = CUTOFF;
        let bucket_of = |point: [f32; 2]| {
            (
                (point[0] / cell).floor() as i32,
                (point[1] / cell).floor() as i32,
            )
        };
        let mut buckets: HashMap<(i32, i32), Vec<usize>> = HashMap::with_capacity(count);
        for (index, point) in self.pos.iter().enumerate() {
            buckets.entry(bucket_of(*point)).or_default().push(index);
        }
        let cutoff_sq = CUTOFF * CUTOFF;
        for (index, point) in self.pos.iter().enumerate() {
            let (cx, cy) = bucket_of(*point);
            for dx in -1..=1 {
                for dy in -1..=1 {
                    let Some(bucket) = buckets.get(&(cx + dx, cy + dy)) else {
                        continue;
                    };
                    for &other in bucket {
                        if other <= index {
                            continue;
                        }
                        let delta = [
                            point[0] - self.pos[other][0],
                            point[1] - self.pos[other][1],
                        ];
                        let dist_sq = delta[0] * delta[0] + delta[1] * delta[1];
                        if dist_sq > cutoff_sq || dist_sq < 1e-6 {
                            continue;
                        }
                        let dist = dist_sq.sqrt();
                        let push = IDEAL * IDEAL / dist_sq * 0.02 * alpha;
                        let ux = delta[0] / dist;
                        let uy = delta[1] / dist;
                        force[index][0] += ux * push;
                        force[index][1] += uy * push;
                        force[other][0] -= ux * push;
                        force[other][1] -= uy * push;
                    }
                }
            }
        }

        // Links behave like springs that are relaxed at `IDEAL` distance.
        for edge in edges {
            let delta = [
                self.pos[edge.to][0] - self.pos[edge.from][0],
                self.pos[edge.to][1] - self.pos[edge.from][1],
            ];
            let dist = (delta[0] * delta[0] + delta[1] * delta[1]).sqrt().max(1e-4);
            let pull = dist / IDEAL * 0.02 * alpha;
            let ux = delta[0] / dist;
            let uy = delta[1] / dist;
            force[edge.from][0] += ux * pull;
            force[edge.from][1] += uy * pull;
            force[edge.to][0] -= ux * pull;
            force[edge.to][1] -= uy * pull;
        }

        for index in 0..count {
            if Some(index) == pinned {
                self.vel[index] = [0.0, 0.0];
                continue;
            }
            force[index][0] -= self.pos[index][0] * GRAVITY * alpha;
            force[index][1] -= self.pos[index][1] * GRAVITY * alpha;

            let mut vx = (self.vel[index][0] + force[index][0] * 0.5) * DAMPING;
            let mut vy = (self.vel[index][1] + force[index][1] * 0.5) * DAMPING;
            let speed = (vx * vx + vy * vy).sqrt();
            if speed > MAX_STEP {
                let shrink = MAX_STEP / speed;
                vx *= shrink;
                vy *= shrink;
            }
            self.vel[index] = [vx, vy];
            self.pos[index][0] = (self.pos[index][0] + vx).clamp(-BOUNDS, BOUNDS);
            self.pos[index][1] = (self.pos[index][1] + vy).clamp(-BOUNDS, BOUNDS);
        }

        self.alpha *= 0.985;
    }
}

impl GraphState {
    pub fn new() -> Self {
        Self {
            graph: None,
            sim: None,
            building: None,
            stale: true,
            limits: Limits::default(),
            zoom: 1.0,
            pan: Vec2::ZERO,
            hovered: None,
            selected: None,
            drag: None,
            filter: String::new(),
            error: None,
        }
    }

    /// The vault changed on disk: rebuild before the next draw.
    pub fn invalidate(&mut self) {
        self.stale = true;
    }

    /// `(nodes, links, unresolved)` for the settings page.
    pub fn stats(&self) -> Option<(usize, usize, usize)> {
        self.graph
            .as_ref()
            .map(|graph| (graph.nodes.len(), graph.edges.len(), graph.dangling))
    }

    pub fn show(
        &mut self,
        ui: &mut egui::Ui,
        vault: &Vault,
        prefs: &AppSettings,
    ) -> Option<PathBuf> {
        let limits = Limits {
            max_nodes: prefs.graph_max_nodes,
            include_orphans: prefs.graph_show_orphans,
        };
        if limits != self.limits {
            self.limits = limits;
            self.stale = true;
        }

        self.poll(ui.ctx());
        if self.stale && self.building.is_none() {
            self.start(vault);
        }

        self.header(ui);
        ui.add_space(3.0);

        if self.graph.as_ref().map_or(true, |graph| graph.is_empty()) {
            let building = self.building.is_some();
            ui.vertical_centered(|ui| {
                ui.add_space(48.0);
                if building {
                    ui.spinner();
                    ui.add_space(4.0);
                    ui_kit::meta(ui, "reading notes…");
                } else if let Some(err) = &self.error {
                    ui.label(RichText::new(err).size(10.5).color(theme::danger()));
                } else {
                    ui_kit::title(ui, "no links yet", 14.0);
                    ui.add_space(3.0);
                    ui_kit::empty(ui, "link notes with [[Note name]] and they show up here");
                }
            });
            return None;
        }

        // Own the graph while drawing so the view state stays mutable.
        let graph = self.graph.take().expect("graph is present");
        let mut open = None;

        self.canvas(ui, &graph, prefs, &mut open);
        self.details(ui, &graph, &mut open);

        self.graph = Some(graph);
        open
    }

    fn header(&mut self, ui: &mut egui::Ui) {
        let narrow = ui.available_width() < 560.0;
        ui.horizontal(|ui| {
            ui_kit::icon(ui, ui_kit::Icon::Graph, theme::text_faint());
            ui_kit::section(ui, "graph");
            if !narrow {
                if let Some(summary) = self.summary() {
                    ui.add_space(6.0);
                    ui_kit::meta(ui, summary);
                }
            }
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if ui
                    .add(egui::Button::new(RichText::new("rebuild").size(9.5)).frame(false))
                    .on_hover_text("re-read the notes folder")
                    .clicked()
                {
                    self.invalidate();
                }
                if ui
                    .add(egui::Button::new(RichText::new("reset view").size(9.5)).frame(false))
                    .on_hover_text("re-run the layout and reset zoom and pan")
                    .clicked()
                {
                    if let Some(graph) = &self.graph {
                        self.sim = Some(Sim::new(graph));
                    }
                    self.zoom = 1.0;
                    self.pan = Vec2::ZERO;
                }
                if self.building.is_some() {
                    ui.spinner();
                }
            });
        });
        // A phone reads the counters and the search on their own lines.
        if narrow {
            if let Some(summary) = self.summary() {
                ui_kit::meta(ui, summary);
            }
        }
        ui.add_space(3.0);

        if narrow {
            ui_kit::meta(ui, "drag to pan · tap a note to open it");
            ui.horizontal(|ui| {
                let width = (ui.available_width() - 52.0).max(100.0);
                ui.add(
                    egui::TextEdit::singleline(&mut self.filter)
                        .hint_text("find a note…")
                        .desired_width(width),
                );
                if !self.filter.is_empty()
                    && ui
                        .add(egui::Button::new(RichText::new("clear").size(9.0)).frame(false))
                        .clicked()
                {
                    self.filter.clear();
                }
            });
            return;
        }

        // Hint on the left, the search field on the trailing edge.
        ui.horizontal(|ui| {
            ui_kit::meta(
                ui,
                "drag to pan · drag a node to move it · scroll to zoom · click to select · double-click to open",
            );
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if !self.filter.is_empty()
                    && ui
                        .add(egui::Button::new(RichText::new("clear").size(9.0)).frame(false))
                        .clicked()
                {
                    self.filter.clear();
                }
                ui.add(
                    egui::TextEdit::singleline(&mut self.filter)
                        .hint_text("find a note…")
                        .desired_width(190.0),
                );
            });
        });
    }

    /// `6 nodes · 5 links`, plus what was left out, for the header.
    fn summary(&self) -> Option<String> {
        let graph = self.graph.as_ref()?;
        let mut summary = format!("{} nodes · {} links", graph.nodes.len(), graph.edges.len());
        if graph.dangling > 0 {
            summary.push_str(&format!(" · {} unresolved", graph.dangling));
        }
        if graph.omitted > 0 {
            summary.push_str(&format!(" · {} hidden", graph.omitted));
        }
        Some(summary)
    }

    fn canvas(
        &mut self,
        ui: &mut egui::Ui,
        graph: &Graph,
        prefs: &AppSettings,
        open: &mut Option<PathBuf>,
    ) {
        let height = (ui.available_height() - 72.0).max(200.0);
        let size = Vec2::new(ui.available_width(), height);
        let (rect, response) = ui.allocate_exact_size(size, Sense::click_and_drag());
        ui.painter()
            .rect_filled(rect, Rounding::ZERO, theme::bg_app());

        if response.hovered() {
            let scroll = ui.input(|input| input.smooth_scroll_delta.y);
            if scroll.abs() > 0.01 {
                self.zoom = (self.zoom * (1.0 + scroll * 0.0015)).clamp(0.3, 4.0);
            }
        }

        let mut sim = self.sim.take().unwrap_or_else(|| Sim::new(graph));

        // Advance the layout a few ticks per frame while it is still moving, so
        // a settled graph stops costing anything.
        let pinned = self.drag;
        if !sim.settle() {
            for _ in 0..MAX_TICKS {
                if sim.settle() {
                    break;
                }
                sim.step(&graph.edges, pinned);
            }
            ui.ctx().request_repaint_after(Duration::from_millis(16));
        }

        let scale = rect.width().min(rect.height()) * 0.46 * self.zoom;
        let pan = self.pan;
        let project =
            |point: [f32; 2]| rect.center() + pan + Vec2::new(point[0], point[1]) * scale;

        let needle = self.filter.trim().to_lowercase();
        let matches = |index: usize| {
            needle.is_empty() || graph.nodes[index].title.to_lowercase().contains(&needle)
        };

        // Find the node under the pointer before anything is painted, so
        // hover feedback, dragging and clicks use the same answer.
        let pointer = response.hover_pos();
        self.hovered = None;
        if let Some(pointer) = pointer {
            let mut best = (8.0 * self.zoom).clamp(8.0, 16.0);
            for (index, point) in sim.pos.iter().enumerate() {
                let distance = project(*point).distance(pointer);
                if distance <= best {
                    best = distance;
                    self.hovered = Some(index);
                }
            }
        }

        if response.drag_started() {
            self.drag = self.hovered;
        }
        if response.dragged() {
            match self.drag {
                // Hold the node under the pointer and let the springs follow.
                Some(index) => {
                    if let (Some(pointer), Some(slot)) =
                        (response.interact_pointer_pos(), sim.pos.get_mut(index))
                    {
                        let local = (pointer - rect.center() - pan) / scale;
                        *slot = [local.x, local.y];
                        sim.vel[index] = [0.0, 0.0];
                        sim.alpha = sim.alpha.max(0.45);
                        ui.ctx().request_repaint_after(Duration::from_millis(16));
                    }
                }
                None => self.pan += response.drag_delta(),
            }
        }
        if response.drag_stopped() {
            self.drag = None;
        }

        if self.drag.is_some() {
            ui.ctx().set_cursor_icon(egui::CursorIcon::Grabbing);
        } else if self.hovered.is_some() {
            ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
        }

        let highlight = self.hovered.or(self.selected);
        let neighbours: HashSet<usize> = match highlight {
            Some(index) => neighbours_of(graph, index).into_iter().collect(),
            None => HashSet::new(),
        };
        let painter = ui.painter_at(rect);
        let view = rect.expand(24.0);

        let radius_of = |node_degree: usize| {
            (3.0 + (node_degree as f32).sqrt() * 1.9).clamp(3.0, 11.0) * self.zoom.clamp(0.6, 1.7)
        };

        let mut hot_links: Vec<(Vec<Pos2>, Dir)> = Vec::new();
        for edge in &graph.edges {
            let touched = matches(edge.from) || matches(edge.to);
            let is_hot = highlight.is_some_and(|index| index == edge.from || index == edge.to);
            if !touched && !is_hot {
                continue;
            }
            let a = project(sim.pos[edge.from]);
            let b = project(sim.pos[edge.to]);
            if !view.intersects(egui::Rect::from_two_pos(a, b).expand(24.0)) {
                continue;
            }

            // A shallow curve keeps links legible where several meet, and the
            // arrows say which note links to which.
            let length = (b - a).length();
            let sign = if (edge.from + edge.to) % 2 == 0 { 1.0 } else { -1.0 };
            let points = curve(a, b, sign * length * 0.10);

            if is_hot {
                hot_links.push((points, edge.dir));
            } else {
                let color = theme::line_soft();
                arrow(&painter, &points, edge.dir, color);
                painter.add(Shape::line(points, Stroke::new(1.0, color)));
            }
        }

        // Hot links on top, in the accent colour, so a hovered note's
        // neighbourhood reads at a glance.
        for (points, dir) in hot_links {
            arrow(&painter, &points, dir, theme::accent());
            painter.add(Shape::line(points, Stroke::new(1.5, theme::accent())));
        }

        for (index, node) in graph.nodes.iter().enumerate() {
            let center = project(sim.pos[index]);
            if !view.contains(center) {
                continue;
            }
            let radius = radius_of(node.degree);
            let selected = Some(index) == self.selected;
            let hovered = Some(index) == self.hovered;
            let neighbor = neighbours.contains(&index);

            if neighbor && !selected && !hovered {
                painter.circle_filled(
                    center,
                    radius + 4.0,
                    Color32::from_rgba_unmultiplied(
                        theme::accent().r(),
                        theme::accent().g(),
                        theme::accent().b(),
                        28,
                    ),
                );
            }

            if node.degree == 0 {
                // Notes nothing links to read as an outline, not a solid dot.
                painter.circle_stroke(
                    center,
                    radius,
                    Stroke::new(1.2, theme::text_faint()),
                );
            } else {
                let color = if selected {
                    theme::accent()
                } else if hovered {
                    theme::text()
                } else if neighbor {
                    theme::accent_soft()
                } else if !matches(index) {
                    theme::text_faint()
                } else {
                    theme::accent_soft()
                };
                painter.circle_filled(center, radius, color);
            }

            if selected {
                painter.circle_stroke(center, radius + 3.5, Stroke::new(1.0, theme::accent()));
            }
        }

        if prefs.graph_labels {
            let mut labels = 0usize;
            for (index, node) in graph.nodes.iter().enumerate() {
                let focus = Some(index) == highlight;
                let neighbor = neighbours.contains(&index);
                if !focus && !neighbor && labels >= 140 {
                    break;
                }
                // Neighbours of the hovered/selected note are named, so the
                // interesting part of the graph is readable without clicking.
                let crowded_ok = needle.is_empty()
                    && graph.nodes.len() <= 160
                    && node.degree >= 2
                    && self.zoom >= 0.7;
                if !focus && !neighbor && !crowded_ok {
                    continue;
                }
                labels += 1;
                let center = project(sim.pos[index]);
                if !view.contains(center) {
                    continue;
                }
                let radius = radius_of(node.degree);
                let (color, chip) = if focus {
                    (theme::text(), true)
                } else if neighbor {
                    (theme::text_dim(), true)
                } else {
                    (theme::text_dim(), false)
                };
                let origin = center + Vec2::new(radius + 5.0, 0.0);
                if chip {
                    let width = node.title.chars().count() as f32 * 5.4 + 4.0;
                    painter.rect_filled(
                        egui::Rect::from_min_size(
                            origin - Vec2::new(2.0, 6.5),
                            Vec2::new(width, 13.0),
                        ),
                        theme::radius_sm(),
                        theme::bg_panel(),
                    );
                }
                painter.text(
                    origin,
                    Align2::LEFT_CENTER,
                    &node.title,
                    FontId::proportional(9.5),
                    color,
                );
            }
        }

        if response.clicked() {
            self.selected = self.hovered;
        }
        if response.double_clicked() {
            if let Some(index) = self.hovered {
                self.selected = Some(index);
                *open = Some(graph.nodes[index].rel.clone());
            }
        }

        self.sim = Some(sim);
    }

    fn details(&mut self, ui: &mut egui::Ui, graph: &Graph, open: &mut Option<PathBuf>) {
        ui.add_space(4.0);
        let selected = self.selected;

        let Some(node) = selected.and_then(|index| graph.nodes.get(index)) else {
            ui.horizontal(|ui| {
                ui_kit::meta(ui, "click a node to see what it is connected to");
            });
            return;
        };
        let index = selected.expect("checked above");

        ui.horizontal(|ui| {
            ui.label(RichText::new(&node.title).size(11.5).color(theme::text()));
            ui_kit::meta(
                ui,
                format!(
                    "{} link{} · {}",
                    node.degree,
                    if node.degree == 1 { "" } else { "s" },
                    node.rel.display()
                ),
            );
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if ui.button(RichText::new("open note").size(10.5)).clicked() {
                    *open = Some(node.rel.clone());
                }
            });
        });

        // Every note this one links to (or is linked from), as a row of chips:
        // one click walks the graph instead of hunting for the node.
        let linked = neighbours_of(graph, index);
        if linked.is_empty() {
            ui_kit::meta(ui, "nothing links to or from this note yet");
            return;
        }
        ui.add_space(2.0);
        egui::ScrollArea::horizontal()
            .id_salt("graph-neighbours")
            .auto_shrink([false, true])
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    for other in linked {
                        let label = RichText::new(&graph.nodes[other].title)
                            .size(9.5)
                            .color(theme::text_dim());
                        if ui.add(egui::Button::new(label).frame(false)).clicked() {
                            self.selected = Some(other);
                        }
                    }
                });
            });
    }

    fn start(&mut self, vault: &Vault) {
        self.stale = false;
        self.error = None;
        let vault = vault.clone();
        let limits = self.limits;
        let (tx, rx) = mpsc::channel();
        self.building = Some(rx);
        std::thread::spawn(move || {
            let result = graph::build(&vault, limits).map_err(|err| err.to_string());
            let _ = tx.send((result, limits));
        });
    }

    fn poll(&mut self, ctx: &egui::Context) {
        let Some(rx) = self.building.take() else {
            return;
        };
        match rx.try_recv() {
            Ok((result, limits)) => {
                if limits != self.limits {
                    // The limits changed while building: ask again.
                    self.stale = true;
                    return;
                }
                match result {
                    Ok(graph) => {
                        self.selected = self.selected.filter(|index| *index < graph.nodes.len());
                        self.sim = Some(Sim::new(&graph));
                        self.graph = Some(graph);
                    }
                    Err(err) => {
                        self.error = Some(err);
                        self.stale = false;
                    }
                }
            }
            Err(TryRecvError::Empty) => {
                self.building = Some(rx);
                ctx.request_repaint_after(Duration::from_millis(80));
            }
            Err(TryRecvError::Disconnected) => {
                self.error = Some("the graph builder stopped unexpectedly".to_string());
                self.stale = false;
            }
        }
    }
}

/// Every node directly connected to `index`, in edge order.
fn neighbours_of(graph: &Graph, index: usize) -> Vec<usize> {
    let mut out = Vec::new();
    for edge in &graph.edges {
        if edge.from == index {
            out.push(edge.to);
        } else if edge.to == index {
            out.push(edge.from);
        }
    }
    out
}

/// A shallow quadratic curve between two nodes, so links that share a node do
/// not stack on one line. Very short links stay straight.
fn curve(a: Pos2, b: Pos2, bend: f32) -> Vec<Pos2> {
    let delta = b - a;
    let length = delta.length();
    if length < 12.0 || bend.abs() < 0.5 {
        return vec![a, b];
    }
    let normal = Vec2::new(-delta.y, delta.x) / length;
    let control = a + delta * 0.5 + normal * bend;
    let mut points = Vec::with_capacity(17);
    for step in 0..=16 {
        let t = step as f32 / 16.0;
        let u = 1.0 - t;
        points.push(
            (a.to_vec2() * (u * u) + control.to_vec2() * (2.0 * u * t) + b.to_vec2() * (t * t))
                .to_pos2(),
        );
    }
    points
}

/// A small arrow head on the curve, showing which way the link points.
fn arrow(painter: &egui::Painter, points: &[Pos2], dir: Dir, color: Color32) {
    let count = points.len();
    if count < 3 {
        return;
    }
    let (from, tip) = match dir {
        Dir::Forward => (points[count - 4], points[count - 1]),
        Dir::Back => (points[3], points[0]),
        // Mutual links have no single direction to point at.
        Dir::Both => return,
    };
    let delta = tip - from;
    let length = delta.length();
    if length < 8.0 {
        return;
    }
    let direction = delta / length;
    let tip = tip - direction * 5.0;
    let base = tip - direction * 6.0;
    let normal = Vec2::new(-direction.y, direction.x) * 3.0;
    painter.line_segment([base + normal, tip], Stroke::new(1.0, color));
    painter.line_segment([base - normal, tip], Stroke::new(1.0, color));
}
