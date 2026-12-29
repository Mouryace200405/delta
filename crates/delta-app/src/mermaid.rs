//! Mermaid flowcharts, drawn with egui shapes instead of text.
//!
//! Fenced ```` ```mermaid ```` blocks are parsed as the subset notes and agents
//! actually write: `graph`/`flowchart` with `TD`/`TB`/`BT`/`LR`/`RL`, nodes in
//! `[]`, `()`, `{}` and `(())`, and the edges `-->`, `---`, `-.->`, `==>` with
//! an optional `|label|`. Unknown lines are ignored, so a diagram that uses a
//! feature we do not know still shows its boxes and arrows.
//!
//! Layout is a simple layered pass: each layer is packed along the cross axis
//! using the real width of every box, then centred, so boxes never overlap and
//! the picture stays symmetrical however long the labels are.

use crate::theme;
use egui::{Color32, FontId, Pos2, Rect, Rounding, Sense, Stroke, Vec2};

const LABEL_SIZE: f32 = 10.5;
const EDGE_LABEL_SIZE: f32 = 9.0;
/// Box height for a single line of text.
const ROW: f32 = 30.0;
/// Space between layers, along the flow direction.
const LAYER_GAP: f32 = 44.0;
/// Space between siblings, across the flow direction.
const SIBLING_GAP: f32 = 18.0;
const PADDING: f32 = 8.0;
/// Long labels are shortened so one word cannot stretch the whole diagram.
const MAX_LABEL: usize = 22;

struct Node {
    id: String,
    label: String,
    kind: Kind,
}

#[derive(Clone, Copy, PartialEq)]
enum Kind {
    Box,
    Rounded,
    Decision,
}

struct Edge {
    from: usize,
    to: usize,
    label: Option<String>,
    dashed: bool,
}

struct Graph {
    nodes: Vec<Node>,
    edges: Vec<Edge>,
    horizontal: bool,
    reversed: bool,
}

/// The diagram placed in its own natural coordinates, starting at (0, 0).
struct Scene {
    nodes: Vec<SceneNode>,
    edges: Vec<SceneEdge>,
    natural: Vec2,
}

struct SceneNode {
    rect: Rect,
    label: String,
    kind: Kind,
}

struct SceneEdge {
    from: Rect,
    to: Rect,
    label: Option<String>,
    dashed: bool,
}

/// Paint the diagram inside `rect`, scaled to fit. False when the source is not
/// a flowchart we can draw.
pub fn paint(painter: &egui::Painter, rect: Rect, source: &str) -> bool {
    let measure = |text: &str| {
        painter
            .layout_no_wrap(
                text.to_string(),
                FontId::proportional(LABEL_SIZE),
                Color32::WHITE,
            )
            .size()
    };
    let Some(scene) = scene(source, &measure) else {
        return false;
    };
    if scene.natural.x <= 0.0 || scene.natural.y <= 0.0 {
        return false;
    }
    let scale = (rect.width() / scene.natural.x)
        .min(rect.height() / scene.natural.y)
        .min(1.0);
    if !scale.is_finite() || scale <= 0.05 {
        return false;
    }

    let size = scene.natural * scale;
    let origin = rect.center() - size / 2.0;
    let map = |placed: Rect| {
        Rect::from_min_size(origin + placed.min.to_vec2() * scale, placed.size() * scale)
    };

    for edge in &scene.edges {
        let (start, end) = edge_points(map(edge.from), map(edge.to));
        if start.distance(end) < 2.0 {
            continue;
        }
        let stroke = Stroke::new((1.1 * scale).max(0.9), theme::text_faint());
        if edge.dashed {
            painter.add(egui::Shape::dashed_line(&[start, end], stroke, 4.0, 3.0));
        } else {
            painter.line_segment([start, end], stroke);
        }
        arrow_head(painter, start, end, theme::text_faint(), scale);
        if let Some(label) = &edge.label {
            let middle = Pos2::new((start.x + end.x) / 2.0, (start.y + end.y) / 2.0);
            let galley = painter.layout_no_wrap(
                label.clone(),
                FontId::proportional((EDGE_LABEL_SIZE * scale).max(6.0)),
                theme::text_dim(),
            );
            let box_rect =
                Rect::from_center_size(middle, galley.size() + Vec2::new(8.0, 3.0));
            painter.rect_filled(box_rect, Rounding::same(2.0), theme::bg_app());
            painter.galley(
                box_rect.center() - galley.size() / 2.0,
                galley,
                theme::text_dim(),
            );
        }
    }

    for node in &scene.nodes {
        let placed = map(node.rect);
        let rounding = match node.kind {
            Kind::Decision => Rounding::same(2.0),
            Kind::Rounded => Rounding::same(placed.height() / 2.0),
            Kind::Box => Rounding::same(3.0),
        };
        painter.rect_filled(placed, rounding, theme::bg_card());
        painter.rect_stroke(placed, rounding, Stroke::new(1.0, theme::line_soft()));
        let galley = painter.layout_no_wrap(
            node.label.clone(),
            FontId::proportional((LABEL_SIZE * scale).max(5.0)),
            theme::text(),
        );
        let offset = (placed.size() - galley.size()) / 2.0;
        painter.galley(placed.min + offset, galley, theme::text());
    }

    true
}

/// The size the diagram wants, so a caller can reserve room for it.
pub fn size(ui: &egui::Ui, source: &str) -> Option<Vec2> {
    let measure = |text: &str| {
        ui.fonts(|fonts| {
            fonts
                .layout_no_wrap(
                    text.to_string(),
                    FontId::proportional(LABEL_SIZE),
                    Color32::WHITE,
                )
                .size()
        })
    };
    scene(source, &measure).map(|scene| scene.natural)
}

/// Allocate the diagram at its natural size and paint it (used by the rendered
/// markdown view, where the caller does not own the layout).
pub fn show(ui: &mut egui::Ui, source: &str) -> bool {
    let Some(natural) = size(ui, source) else {
        return false;
    };
    let width = ui.available_width().clamp(120.0, 680.0);
    let scale = (width / natural.x).min(1.0);
    let want = Vec2::new(natural.x * scale, natural.y * scale);
    let (rect, _) = ui.allocate_exact_size(want, Sense::hover());
    paint(ui.painter(), rect, source)
}

fn scene(source: &str, measure: &dyn Fn(&str) -> Vec2) -> Option<Scene> {
    let graph = parse(source)?;
    if graph.nodes.is_empty() {
        return None;
    }

    let labels: Vec<String> = graph
        .nodes
        .iter()
        .map(|node| shorten(&node.label))
        .collect();
    let label_sizes: Vec<Vec2> = labels.iter().map(|label| measure(label)).collect();
    let widths: Vec<f32> = label_sizes
        .iter()
        .map(|size| (size.x + 28.0).max(88.0))
        .collect();
    let height = label_sizes
        .iter()
        .map(|size| size.y + 16.0)
        .fold(ROW, f32::max);

    let layers = layers(&graph);
    let depth = layers.iter().copied().max().unwrap_or(0) + 1;
    let mut groups: Vec<Vec<usize>> = vec![Vec::new(); depth];
    for (index, layer) in layers.iter().enumerate() {
        groups[(*layer).min(depth - 1)].push(index);
    }

    // Pack every layer by its real box widths, then centre it on zero.
    let mut cross = vec![0.0f32; graph.nodes.len()];
    let mut span = 0.0f32;
    for members in &groups {
        let total: f32 = members.iter().map(|index| widths[*index]).sum::<f32>()
            + SIBLING_GAP * members.len().saturating_sub(1) as f32;
        span = span.max(total);
        let mut cursor = -total / 2.0;
        for index in members {
            cross[*index] = cursor + widths[*index] / 2.0;
            cursor += widths[*index] + SIBLING_GAP;
        }
    }

    let step = height + LAYER_GAP;

    let mut rects: Vec<Rect> = (0..graph.nodes.len())
        .map(|index| {
            let along = layers[index] as f32 * step;
            let center = if graph.horizontal {
                Pos2::new(along, cross[index])
            } else {
                Pos2::new(cross[index], along)
            };
            Rect::from_center_size(center, Vec2::new(widths[index], height))
        })
        .collect();

    // Normalise so the drawing starts at the padding corner.
    let mut min = Pos2::new(f32::INFINITY, f32::INFINITY);
    let mut max = Pos2::new(f32::NEG_INFINITY, f32::NEG_INFINITY);
    for rect in &rects {
        min = min.min(rect.min);
        max = max.max(rect.max);
    }
    let shift = min.to_vec2() - Vec2::splat(PADDING);
    for rect in &mut rects {
        *rect = rect.translate(-shift);
    }
    let natural = max - min + Vec2::splat(PADDING * 2.0);

    let nodes = graph
        .nodes
        .iter()
        .enumerate()
        .map(|(index, node)| SceneNode {
            rect: rects[index],
            label: labels[index].clone(),
            kind: node.kind,
        })
        .collect();
    let edges = graph
        .edges
        .iter()
        .map(|edge| SceneEdge {
            from: rects[edge.from],
            to: rects[edge.to],
            label: edge.label.clone(),
            dashed: edge.dashed,
        })
        .collect();

    Some(Scene {
        nodes,
        edges,
        natural,
    })
}

fn shorten(label: &str) -> String {
    let clean = label.trim();
    if clean.chars().count() <= MAX_LABEL {
        return clean.to_string();
    }
    let mut shortened: String = clean.chars().take(MAX_LABEL - 1).collect();
    shortened.push('…');
    shortened
}

/// Where the line leaves and meets the boxes, so it stops at their borders.
fn edge_points(from: Rect, to: Rect) -> (Pos2, Pos2) {
    let start = from.center();
    let end = to.center();
    let delta = end - start;
    if delta.length() < 0.01 {
        return (start, end);
    }
    let leave = boundary(start, delta, from);
    let arrive = boundary(end, -delta, to);
    let back = (arrive - leave).normalized() * 2.5;
    (leave, arrive - back)
}

fn boundary(center: Pos2, direction: Vec2, rect: Rect) -> Pos2 {
    let half = rect.size() / 2.0;
    let scale_x = if direction.x.abs() > 1e-4 {
        half.x / direction.x.abs()
    } else {
        f32::INFINITY
    };
    let scale_y = if direction.y.abs() > 1e-4 {
        half.y / direction.y.abs()
    } else {
        f32::INFINITY
    };
    center + direction * scale_x.min(scale_y)
}

fn arrow_head(painter: &egui::Painter, start: Pos2, end: Pos2, color: Color32, scale: f32) {
    let direction = (end - start).normalized();
    if !direction.is_finite() {
        return;
    }
    let length = (9.0 * scale).max(6.0);
    let half_width = (4.0 * scale).max(3.0);
    let side = Vec2::new(-direction.y, direction.x) * half_width;
    let back = end - direction * length;
    painter.add(egui::Shape::convex_polygon(
        vec![end, back + side, back - side],
        color,
        Stroke::NONE,
    ));
}

/// Longest-path layer per node; cycles are capped at the node count.
fn layers(graph: &Graph) -> Vec<usize> {
    let mut layers = vec![0usize; graph.nodes.len()];
    for _ in 0..graph.nodes.len() {
        let mut changed = false;
        for edge in &graph.edges {
            let wanted = layers[edge.from] + 1;
            if wanted > layers[edge.to] && wanted < graph.nodes.len() {
                layers[edge.to] = wanted;
                changed = true;
            }
        }
        if !changed {
            break;
        }
    }
    layers
}

fn parse(source: &str) -> Option<Graph> {
    let mut graph = Graph {
        nodes: Vec::new(),
        edges: Vec::new(),
        horizontal: false,
        reversed: false,
    };
    let mut header = false;

    for raw in source.lines() {
        let line = raw.trim().trim_end_matches(';').trim();
        if line.is_empty() || line.starts_with("%%") {
            continue;
        }
        if !header {
            let lower = line.to_ascii_lowercase();
            if let Some(rest) = lower
                .strip_prefix("graph")
                .or_else(|| lower.strip_prefix("flowchart"))
            {
                header = true;
                let direction = rest.trim();
                graph.horizontal = direction.starts_with("lr") || direction.starts_with("rl");
                graph.reversed = direction.starts_with("bt") || direction.starts_with("rl");
            }
            continue;
        }
        statement(&mut graph, line);
    }

    header.then_some(graph)
}

/// One `A[Start] -->|go| B{Ready}` statement, possibly chained.
fn statement(graph: &mut Graph, line: &str) {
    let mut rest = line;
    let mut previous: Option<usize> = None;
    let mut label: Option<String> = None;
    let mut dashed = false;

    loop {
        let (token, tail) = split_node(rest.trim_start());
        if token.is_empty() {
            break;
        }
        let (id, text, kind) = node_text(token);
        let index = ensure_node(graph, id, text, kind);
        if let Some(from) = previous {
            graph.edges.push(Edge {
                from,
                to: index,
                label: label.take(),
                dashed,
            });
        }
        previous = Some(index);

        let trimmed = tail.trim_start();
        match arrow(trimmed) {
            Some((is_dashed, after)) => {
                dashed = is_dashed;
                let (edge_label, after_label) = read_edge_label(after);
                label = edge_label;
                rest = after_label;
            }
            None => break,
        }
    }
}

/// `-.->`, `-->`, `==>`, `---`, `--`: the arrow and whether it is dashed.
fn arrow(text: &str) -> Option<(bool, &str)> {
    for (pattern, dashed) in [
        ("-.->", true),
        ("-->", false),
        ("==>", false),
        ("---", false),
        ("--", false),
    ] {
        if let Some(rest) = text.strip_prefix(pattern) {
            return Some((dashed, rest));
        }
    }
    None
}

/// Cut the first node token (`A`, `A[Box]`, `A{Decide}`, `A((Round))`) off a line.
fn split_node(text: &str) -> (&str, &str) {
    let id_end = text
        .find(|ch: char| !(ch.is_alphanumeric() || ch == '_'))
        .unwrap_or(text.len());
    let mut end = id_end;
    let rest = &text[id_end..];
    for (open, close) in [("((", "))"), ("[", "]"), ("(", ")"), ("{", "}")] {
        if let Some(after) = rest.strip_prefix(open) {
            if let Some(offset) = after.find(close) {
                end = id_end + open.len() + offset + close.len();
            }
            break;
        }
    }
    (&text[..end], &text[end..])
}

fn node_text(token: &str) -> (&str, String, Kind) {
    let id_end = token
        .find(|ch: char| !(ch.is_alphanumeric() || ch == '_'))
        .unwrap_or(token.len());
    let id = &token[..id_end];
    let rest = &token[id_end..];

    let (open, close, kind) = if rest.starts_with("((") {
        ("((", "))", Kind::Rounded)
    } else if rest.starts_with('[') {
        ("[", "]", Kind::Box)
    } else if rest.starts_with('(') {
        ("(", ")", Kind::Rounded)
    } else if rest.starts_with('{') {
        ("{", "}", Kind::Decision)
    } else {
        return (id, String::new(), Kind::Box);
    };

    let inner = &rest[open.len()..];
    let Some(end) = inner.find(close) else {
        return (id, String::new(), Kind::Box);
    };
    let label = inner[..end]
        .trim()
        .trim_matches(|ch| ch == '"' || ch == '\'')
        .to_string();
    (id, label, kind)
}

fn ensure_node(graph: &mut Graph, id: &str, label: String, kind: Kind) -> usize {
    if let Some(index) = graph.nodes.iter().position(|node| node.id == id) {
        if !label.is_empty() {
            graph.nodes[index].label = label;
            graph.nodes[index].kind = kind;
        }
        return index;
    }
    graph.nodes.push(Node {
        id: id.to_string(),
        label: if label.is_empty() {
            id.to_string()
        } else {
            label
        },
        kind,
    });
    graph.nodes.len() - 1
}

/// `|text|` between an arrow and its target.
fn read_edge_label(text: &str) -> (Option<String>, &str) {
    let trimmed = text.trim_start();
    if let Some(after) = trimmed.strip_prefix('|') {
        if let Some(end) = after.find('|') {
            let label = after[..end].trim().to_string();
            return ((!label.is_empty()).then_some(label), &after[end + 1..]);
        }
    }
    (None, text)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn measure(text: &str) -> Vec2 {
        Vec2::new(text.chars().count() as f32 * 6.0, 14.0)
    }

    #[test]
    fn parses_boxes_edges_and_labels() {
        let graph =
            parse("graph TD\n  A[Start] -->|yes| B{Ready}\n  B --> C(Stop)\n").expect("graph");
        assert_eq!(graph.nodes.len(), 3);
        assert_eq!(graph.nodes[0].label, "Start");
        assert!(matches!(graph.nodes[1].kind, Kind::Decision));
        assert!(matches!(graph.nodes[2].kind, Kind::Rounded));
        assert_eq!(graph.edges.len(), 2);
        assert_eq!(graph.edges[0].label.as_deref(), Some("yes"));
        assert_eq!(graph.edges[1].label, None);
    }

    #[test]
    fn direction_selects_the_axis() {
        assert!(parse("flowchart LR\n A --> B\n").expect("graph").horizontal);
        assert!(parse("graph BT\n A --> B\n").expect("graph").reversed);
    }

    #[test]
    fn non_mermaid_text_is_rejected() {
        assert!(parse("just some code").is_none());
        assert!(parse("```\nA --> B\n```").is_none());
    }

    #[test]
    fn layers_follow_the_edges() {
        let graph = parse("graph TD\nA --> B\nB --> C\n").expect("graph");
        assert_eq!(layers(&graph), vec![0, 1, 2]);
    }

    #[test]
    fn chained_edges_share_one_line() {
        let graph = parse("graph TD\nA --> B --> C\n").expect("graph");
        assert_eq!(graph.nodes.len(), 3);
        assert_eq!(graph.edges.len(), 2);
    }

    #[test]
    fn arrows_stop_at_the_box_borders() {
        let from = Rect::from_min_size(Pos2::new(0.0, 0.0), Vec2::new(100.0, 30.0));
        let to = Rect::from_min_size(Pos2::new(0.0, 80.0), Vec2::new(100.0, 30.0));
        let (start, end) = edge_points(from, to);
        assert!((start.y - from.bottom()).abs() < 0.01, "start {start:?}");
        assert!((end.y - (to.top() - 2.5)).abs() < 0.01, "end {end:?}");
    }

    #[test]
    fn siblings_in_a_layer_never_overlap() {
        // Two nodes at the same depth with long labels: the layer must widen to
        // fit them instead of letting the boxes sit on top of each other.
        let scene = scene(
            "graph TD\n  A[Start] --> B[A fairly long label]\n  A --> C[Another long one]\n",
            &measure,
        )
        .expect("scene");
        let b = scene.nodes[1].rect;
        let c = scene.nodes[2].rect;
        assert!(b.right() <= c.left() + 0.01, "b {b:?} c {c:?}");
        assert!(scene.natural.x >= b.width() + c.width(), "{:?}", scene.natural);
    }

    #[test]
    fn layers_are_centred_on_each_other() {
        let scene = scene("graph TD\n  A[Root] --> B[One]\n  A --> C[Two]\n", &measure).expect("scene");
        let root = scene.nodes[0].rect.center().x;
        let left = scene.nodes[1].rect.center().x;
        let right = scene.nodes[2].rect.center().x;
        assert!((root - (left + right) / 2.0).abs() < 0.51, "{root} {left} {right}");
    }

    #[test]
    fn the_scene_starts_at_the_padding_corner() {
        let scene = scene("graph TD\nA[Start] --> B[Next]\n", &measure).expect("scene");
        assert!(scene.nodes.iter().all(|node| node.rect.min.x >= 0.0 && node.rect.min.y >= 0.0));
        assert!(scene.natural.x > 80.0 && scene.natural.y > 60.0);
    }
}
