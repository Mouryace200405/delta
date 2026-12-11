//! A small SVG rasteriser, enough for ```` ```svg ```` blocks in a note.
//!
//! Only what icons and diagrams actually use: `path` (M L H V C S Q T Z; arcs
//! become straight lines), `rect`, `circle`, `ellipse`, `line`, `polyline`,
//! `polygon`, nested `<g>` with `transform`, `fill` / `stroke` / `stroke-width`,
//! `opacity` and even-odd filling. Text and CSS classes are not rendered.
//!
//! Everything is drawn into a supersampled premultiplied buffer and averaged
//! down, which is where the antialiasing comes from.

use egui::{Color32, ColorImage, Pos2};
use std::collections::HashMap;

/// Sub-samples per axis. 3 keeps diagonal edges smooth at icon sizes.
const SUPERSAMPLE: usize = 3;
/// Padding around the drawing, in output pixels.
const PADDING: f32 = 6.0;

/// Rasterise `source` to fit inside `max_width` × `max_height`.
pub fn rasterize(source: &str, max_width: f32, max_height: f32) -> Option<ColorImage> {
    let document = parse(source);
    if document.shapes.is_empty() {
        return None;
    }
    let [vx, vy, vw, vh] = document.view;
    if vw <= 0.0 || vh <= 0.0 {
        return None;
    }

    let scale = ((max_width - PADDING * 2.0) / vw)
        .min((max_height - PADDING * 2.0) / vh)
        .max(0.02);
    let out_w = ((vw * scale + PADDING * 2.0).round() as usize).clamp(8, 4096);
    let out_h = ((vh * scale + PADDING * 2.0).round() as usize).clamp(8, 4096);

    let mut canvas = Canvas::new(out_w, out_h);
    let ss_scale = scale * SUPERSAMPLE as f32;
    let origin = [PADDING * SUPERSAMPLE as f32, PADDING * SUPERSAMPLE as f32];

    for shape in &document.shapes {
        let subs: Vec<Sub> = shape
            .subs
            .iter()
            .map(|sub| Sub {
                pts: sub
                    .pts
                    .iter()
                    .map(|point| {
                        Pos2::new(
                            (point.x - vx) * ss_scale + origin[0],
                            (point.y - vy) * ss_scale + origin[1],
                        )
                    })
                    .collect(),
                closed: sub.closed,
            })
            .collect();

        let (w, h) = (canvas.w, canvas.h);
        if let Some(fill) = shape.fill {
            canvas.paint(fill, |mask| fill_mask(mask, w, h, &subs));
        }
        if let Some(stroke) = shape.stroke {
            let width = (shape.width * ss_scale).max(0.6);
            canvas.paint(stroke, |mask| stroke_mask(mask, w, h, &subs, width));
        }
    }

    Some(canvas.finish(out_w, out_h))
}

// ---------------------------------------------------------------------------
// Document model

#[derive(Clone, Copy)]
struct Style {
    fill: Option<Color32>,
    stroke: Option<Color32>,
    width: f32,
}

impl Style {
    fn root() -> Self {
        Self {
            fill: Some(Color32::BLACK),
            stroke: None,
            width: 1.0,
        }
    }
}

#[derive(Clone, Copy)]
struct Transform {
    a: f32,
    b: f32,
    c: f32,
    d: f32,
    e: f32,
    f: f32,
}

impl Transform {
    const IDENTITY: Self = Self {
        a: 1.0,
        b: 0.0,
        c: 0.0,
        d: 1.0,
        e: 0.0,
        f: 0.0,
    };

    fn apply(self, point: Pos2) -> Pos2 {
        Pos2::new(
            self.a * point.x + self.c * point.y + self.e,
            self.b * point.x + self.d * point.y + self.f,
        )
    }

    /// `self` applied first, then `next`.
    fn then(self, next: Self) -> Self {
        Self {
            a: next.a * self.a + next.c * self.b,
            b: next.b * self.a + next.d * self.b,
            c: next.a * self.c + next.c * self.d,
            d: next.b * self.c + next.d * self.d,
            e: next.a * self.e + next.c * self.f + next.e,
            f: next.b * self.e + next.d * self.f + next.f,
        }
    }

    fn average_scale(self) -> f32 {
        let x = (self.a * self.a + self.b * self.b).sqrt();
        let y = (self.c * self.c + self.d * self.d).sqrt();
        ((x + y) / 2.0).max(0.01)
    }
}

#[derive(Clone)]
struct Sub {
    pts: Vec<Pos2>,
    closed: bool,
}

#[derive(Clone)]
struct Shape {
    subs: Vec<Sub>,
    fill: Option<Color32>,
    stroke: Option<Color32>,
    width: f32,
}

struct Document {
    shapes: Vec<Shape>,
    view: [f32; 4],
}

fn parse(source: &str) -> Document {
    let mut shapes = Vec::new();
    let mut view = [0.0, 0.0, 100.0, 100.0];
    let mut stack: Vec<(Style, Transform)> = vec![(Style::root(), Transform::IDENTITY)];
    let mut cursor = 0usize;

    while let Some(open) = source[cursor..].find('<') {
        let start = cursor + open;
        let Some(len) = source[start..].find('>') else {
            break;
        };
        let end = start + len;
        let raw = source[start + 1..end].trim();
        cursor = end + 1;

        if raw.starts_with('!') || raw.starts_with('?') {
            continue;
        }
        if let Some(closing) = raw.strip_prefix('/') {
            let name = element_name(closing);
            if matches!(name, "g" | "svg") && stack.len() > 1 {
                stack.pop();
            }
            continue;
        }

        let self_closing = raw.ends_with('/');
        let body = raw.trim_end_matches('/');
        let name = element_name(body);
        let attrs = attributes(body);

        let (parent_style, parent_transform) = *stack.last().expect("root style");
        let mut style = parent_style;
        let mut opacity = 1.0f32;
        if let Some(fill) = attrs.get("fill") {
            style.fill = parse_color(fill);
        }
        if let Some(stroke) = attrs.get("stroke") {
            style.stroke = parse_color(stroke);
        }
        if let Some(width) = attrs.get("stroke-width") {
            style.width = length(width).unwrap_or(style.width);
        }
        if let Some(value) = attrs.get("opacity") {
            opacity = value
                .trim()
                .parse::<f32>()
                .unwrap_or(1.0)
                .clamp(0.0, 1.0);
        }
        // Exports from Figma, Inkscape and friends put the paint in `style`.
        if let Some(declarations) = attrs.get("style") {
            for declaration in declarations.split(';') {
                let mut pair = declaration.splitn(2, ':');
                let key = pair.next().unwrap_or("").trim().to_ascii_lowercase();
                let value = pair.next().unwrap_or("").trim();
                match key.as_str() {
                    "fill" => style.fill = parse_color(value),
                    "stroke" => style.stroke = parse_color(value),
                    "stroke-width" => style.width = length(value).unwrap_or(style.width),
                    "opacity" => {
                        opacity = value.parse::<f32>().unwrap_or(1.0).clamp(0.0, 1.0);
                    }
                    _ => {}
                }
            }
        }
        let transform = attrs
            .get("transform")
            .map(|text| parse_transform(text))
            .unwrap_or(Transform::IDENTITY)
            .then(parent_transform);

        match name {
            "svg" => {
                if let Some(box_) = view_box(&attrs) {
                    view = box_;
                }
                if !self_closing {
                    stack.push((style, transform));
                }
            }
            "g" => {
                if !self_closing {
                    stack.push((style, transform));
                }
            }
            "defs" | "symbol" | "clipPath" | "mask" | "style" | "title" | "desc" | "metadata" => {
                if !self_closing {
                    skip_element(source, &mut cursor, name);
                }
            }
            _ => {
                let Some(subs) = element_subs(name, &attrs) else {
                    if !self_closing {
                        skip_element(source, &mut cursor, name);
                    }
                    continue;
                };
                let subs: Vec<Sub> = subs
                    .into_iter()
                    .map(|sub| Sub {
                        pts: sub.pts.into_iter().map(|p| transform.apply(p)).collect(),
                        closed: sub.closed,
                    })
                    .collect();
                shapes.push(Shape {
                    subs,
                    fill: fade(style.fill, opacity),
                    stroke: fade(style.stroke, opacity),
                    width: style.width * transform.average_scale(),
                });
            }
        }
    }

    Document { shapes, view }
}

fn fade(color: Option<Color32>, opacity: f32) -> Option<Color32> {
    let color = color?;
    if opacity >= 0.999 {
        return Some(color);
    }
    let alpha = (color.a() as f32 * opacity).round().clamp(0.0, 255.0) as u8;
    Some(Color32::from_rgba_unmultiplied(
        color.r(),
        color.g(),
        color.b(),
        alpha,
    ))
}

/// Skip the children of an element we do not draw, honouring nesting.
fn skip_element(source: &str, cursor: &mut usize, name: &str) {
    let closing = format!("</{name}");
    let mut depth = 1;
    while *cursor < source.len() {
        let Some(open) = source[*cursor..].find('<') else {
            return;
        };
        let start = *cursor + open;
        let Some(len) = source[start..].find('>') else {
            return;
        };
        let end = start + len;
        let raw = source[start + 1..end].trim();
        *cursor = end + 1;
        if raw.starts_with(&closing[1..]) {
            depth -= 1;
        } else if element_name(raw.trim_end_matches('/')) == name && !raw.ends_with('/') {
            depth += 1;
        }
        if depth == 0 {
            return;
        }
    }
}

fn element_name(tag: &str) -> &str {
    tag.split(|ch: char| ch.is_whitespace() || ch == '/')
        .find(|part| !part.is_empty())
        .unwrap_or("")
}

fn attributes(tag: &str) -> HashMap<String, String> {
    let mut attrs = HashMap::new();
    let bytes: Vec<char> = tag.chars().collect();
    let mut index = 0;
    // Skip the element name.
    while index < bytes.len() && !bytes[index].is_whitespace() {
        index += 1;
    }
    while index < bytes.len() {
        while index < bytes.len() && (bytes[index].is_whitespace() || bytes[index] == '/') {
            index += 1;
        }
        let name_start = index;
        while index < bytes.len()
            && !bytes[index].is_whitespace()
            && bytes[index] != '='
            && bytes[index] != '/'
        {
            index += 1;
        }
        let name: String = bytes[name_start..index].iter().collect();
        while index < bytes.len() && bytes[index].is_whitespace() {
            index += 1;
        }
        if index >= bytes.len() || bytes[index] != '=' {
            continue;
        }
        index += 1;
        while index < bytes.len() && bytes[index].is_whitespace() {
            index += 1;
        }
        if index >= bytes.len() {
            break;
        }
        let quote = bytes[index];
        if quote != '"' && quote != '\'' {
            continue;
        }
        index += 1;
        let value_start = index;
        while index < bytes.len() && bytes[index] != quote {
            index += 1;
        }
        let value: String = bytes[value_start..index].iter().collect();
        index += 1;
        if !name.is_empty() {
            attrs.insert(name, value);
        }
    }
    attrs
}

fn view_box(attrs: &HashMap<String, String>) -> Option<[f32; 4]> {
    if let Some(raw) = attrs.get("viewBox").or_else(|| attrs.get("viewbox")) {
        let numbers = numbers(raw);
        if numbers.len() == 4 && numbers[2] > 0.0 && numbers[3] > 0.0 {
            return Some([numbers[0], numbers[1], numbers[2], numbers[3]]);
        }
    }
    let width = attrs.get("width").and_then(|v| length(v))?;
    let height = attrs.get("height").and_then(|v| length(v))?;
    (width > 0.0 && height > 0.0).then_some([0.0, 0.0, width, height])
}

fn length(raw: &str) -> Option<f32> {
    let trimmed = raw.trim();
    let digits: String = trimmed
        .trim_end_matches(|ch: char| ch.is_alphabetic() || ch == '%')
        .to_string();
    digits.trim().parse().ok()
}

fn numbers(raw: &str) -> Vec<f32> {
    let mut out = Vec::new();
    let mut current = String::new();
    for ch in raw.chars() {
        let numeric = ch.is_ascii_digit() || ch == '.' || ch == '-' || ch == '+' || ch == 'e';
        if numeric {
            current.push(ch);
        } else if !current.is_empty() {
            if let Ok(value) = current.parse() {
                out.push(value);
            }
            current.clear();
        }
    }
    if !current.is_empty() {
        if let Ok(value) = current.parse() {
            out.push(value);
        }
    }
    out
}

fn element_subs(name: &str, attrs: &HashMap<String, String>) -> Option<Vec<Sub>> {
    let value = |key: &str| attrs.get(key).and_then(|raw| numbers(raw).first().copied());
    match name {
        "path" => attrs.get("d").map(|d| path_subs(d)),
        "rect" => {
            let x = value("x").unwrap_or(0.0);
            let y = value("y").unwrap_or(0.0);
            let w = value("width")?;
            let h = value("height")?;
            if w <= 0.0 || h <= 0.0 {
                return None;
            }
            Some(vec![Sub {
                pts: vec![
                    Pos2::new(x, y),
                    Pos2::new(x + w, y),
                    Pos2::new(x + w, y + h),
                    Pos2::new(x, y + h),
                ],
                closed: true,
            }])
        }
        "circle" => {
            let cx = value("cx").unwrap_or(0.0);
            let cy = value("cy").unwrap_or(0.0);
            let r = value("r")?;
            Some(vec![ellipse(cx, cy, r, r)])
        }
        "ellipse" => {
            let cx = value("cx").unwrap_or(0.0);
            let cy = value("cy").unwrap_or(0.0);
            Some(vec![ellipse(cx, cy, value("rx")?, value("ry")?)])
        }
        "line" => Some(vec![Sub {
            pts: vec![
                Pos2::new(value("x1").unwrap_or(0.0), value("y1").unwrap_or(0.0)),
                Pos2::new(value("x2").unwrap_or(0.0), value("y2").unwrap_or(0.0)),
            ],
            closed: false,
        }]),
        "polyline" | "polygon" => {
            let raw = attrs.get("points")?;
            let values = numbers(raw);
            let pts: Vec<Pos2> = values
                .chunks_exact(2)
                .map(|pair| Pos2::new(pair[0], pair[1]))
                .collect();
            (!pts.is_empty()).then_some(vec![Sub {
                pts,
                closed: name == "polygon",
            }])
        }
        _ => None,
    }
}

fn ellipse(cx: f32, cy: f32, rx: f32, ry: f32) -> Sub {
    let steps = 48;
    let pts = (0..steps)
        .map(|step| {
            let angle = step as f32 * std::f32::consts::TAU / steps as f32;
            Pos2::new(cx + rx * angle.cos(), cy + ry * angle.sin())
        })
        .collect();
    Sub { pts, closed: true }
}

// ---------------------------------------------------------------------------
// Path data

fn path_subs(data: &str) -> Vec<Sub> {
    // Commands and numbers are pushed as separate words: `M32` is `M 32`, and
    // `10-5` is two numbers.
    let mut text = String::with_capacity(data.len() + 8);
    let mut previous: Option<char> = None;
    for ch in data.chars() {
        if ch.is_ascii_alphabetic() {
            text.push(' ');
            text.push(ch);
            text.push(' ');
        } else if ch == ',' || ch.is_whitespace() {
            text.push(' ');
        } else if ch == '-' && previous.is_some_and(|last| last.is_ascii_digit() || last == '.') {
            text.push(' ');
            text.push(ch);
        } else if ch.is_ascii_digit() || matches!(ch, '.' | '-' | '+') {
            text.push(ch);
        } else {
            text.push(' ');
        }
        previous = Some(ch);
    }

    let mut parts = text.split_whitespace().peekable();

    let mut subs: Vec<Sub> = Vec::new();
    let mut open: Vec<Pos2> = Vec::new();
    let mut cursor = Pos2::ZERO;
    let mut start = Pos2::ZERO;
    let mut last_cubic: Option<Pos2> = None;
    let mut last_quad: Option<Pos2> = None;
    let mut command = 'M';
    let mut last_command = 'M';

    let next_number = |parts: &mut std::iter::Peekable<std::str::SplitWhitespace>| -> Option<f32> {
        parts.peek()?;
        parts.next().and_then(|token| token.parse::<f32>().ok())
    };

    loop {
        if let Some(peek) = parts.peek() {
            if peek.len() == 1 && peek.chars().next().is_some_and(|ch| ch.is_ascii_alphabetic())
            {
                command = parts.next().unwrap().chars().next().unwrap();
            } else if matches!(command, 'Z' | 'z') {
                command = last_command;
            }
        } else {
            break;
        }

        // A drawing command after a `Z` continues from the closed subpath's
        // start, so it opens a fresh one.
        if !matches!(command.to_ascii_uppercase(), 'M' | 'Z') && open.is_empty() {
            open.push(cursor);
        }

        let relative = command.is_ascii_lowercase();
        let base = if relative { cursor } else { Pos2::ZERO };
        let point = |x: f32, y: f32| Pos2::new(base.x + x, base.y + y);

        match command.to_ascii_uppercase() {
            'M' => {
                let (Some(x), Some(y)) = (next_number(&mut parts), next_number(&mut parts)) else {
                    break;
                };
                let target = point(x, y);
                if !open.is_empty() {
                    subs.push(Sub {
                        pts: std::mem::take(&mut open),
                        closed: false,
                    });
                }
                cursor = target;
                start = target;
                open.push(target);
                command = if relative { 'l' } else { 'L' };
                last_command = 'M';
            }
            'L' => {
                let (Some(x), Some(y)) = (next_number(&mut parts), next_number(&mut parts)) else {
                    break;
                };
                cursor = point(x, y);
                open.push(cursor);
                last_command = 'L';
            }
            'H' => {
                let Some(x) = next_number(&mut parts) else { break };
                cursor = Pos2::new(if relative { cursor.x + x } else { x }, cursor.y);
                open.push(cursor);
                last_command = 'H';
            }
            'V' => {
                let Some(y) = next_number(&mut parts) else { break };
                cursor = Pos2::new(cursor.x, if relative { cursor.y + y } else { y });
                open.push(cursor);
                last_command = 'V';
            }
            'C' => {
                let values: Vec<f32> = (0..6).filter_map(|_| next_number(&mut parts)).collect();
                if values.len() < 6 {
                    break;
                }
                let c1 = point(values[0], values[1]);
                let c2 = point(values[2], values[3]);
                let end = point(values[4], values[5]);
                flatten_cubic(&mut open, cursor, c1, c2, end);
                last_cubic = Some(c2);
                cursor = end;
                last_command = 'C';
            }
            'S' => {
                let values: Vec<f32> = (0..4).filter_map(|_| next_number(&mut parts)).collect();
                if values.len() < 4 {
                    break;
                }
                let c1 = last_cubic
                    .map(|previous| Pos2::new(2.0 * cursor.x - previous.x, 2.0 * cursor.y - previous.y))
                    .unwrap_or(cursor);
                let c2 = point(values[0], values[1]);
                let end = point(values[2], values[3]);
                flatten_cubic(&mut open, cursor, c1, c2, end);
                last_cubic = Some(c2);
                cursor = end;
                last_command = 'S';
            }
            'Q' => {
                let values: Vec<f32> = (0..4).filter_map(|_| next_number(&mut parts)).collect();
                if values.len() < 4 {
                    break;
                }
                let control = point(values[0], values[1]);
                let end = point(values[2], values[3]);
                flatten_quad(&mut open, cursor, control, end);
                last_quad = Some(control);
                cursor = end;
                last_command = 'Q';
            }
            'T' => {
                let values: Vec<f32> = (0..2).filter_map(|_| next_number(&mut parts)).collect();
                if values.len() < 2 {
                    break;
                }
                let control = last_quad
                    .map(|previous| Pos2::new(2.0 * cursor.x - previous.x, 2.0 * cursor.y - previous.y))
                    .unwrap_or(cursor);
                let end = point(values[0], values[1]);
                flatten_quad(&mut open, cursor, control, end);
                last_quad = Some(control);
                cursor = end;
                last_command = 'T';
            }
            'A' => {
                // Arcs are straightened; the endpoint still lands where the
                // author asked, which is enough for the diagrams we draw.
                let values: Vec<f32> = (0..7).filter_map(|_| next_number(&mut parts)).collect();
                if values.len() < 7 {
                    break;
                }
                let end = point(values[5], values[6]);
                open.push(end);
                cursor = end;
                last_command = 'A';
            }
            'Z' => {
                if !open.is_empty() {
                    subs.push(Sub {
                        pts: std::mem::take(&mut open),
                        closed: true,
                    });
                }
                cursor = start;
                last_command = 'Z';
            }
            _ => break,
        }

        if !matches!(command.to_ascii_uppercase(), 'Z') {
            last_command = command.to_ascii_uppercase();
        }
    }

    if open.len() > 1 {
        subs.push(Sub {
            pts: open,
            closed: false,
        });
    }
    subs
}

fn flatten_cubic(out: &mut Vec<Pos2>, from: Pos2, c1: Pos2, c2: Pos2, to: Pos2) {
    const STEPS: usize = 14;
    for step in 1..=STEPS {
        let t = step as f32 / STEPS as f32;
        let u = 1.0 - t;
        let x = u * u * u * from.x + 3.0 * u * u * t * c1.x + 3.0 * u * t * t * c2.x + t * t * t * to.x;
        let y = u * u * u * from.y + 3.0 * u * u * t * c1.y + 3.0 * u * t * t * c2.y + t * t * t * to.y;
        out.push(Pos2::new(x, y));
    }
}

fn flatten_quad(out: &mut Vec<Pos2>, from: Pos2, control: Pos2, to: Pos2) {
    const STEPS: usize = 12;
    for step in 1..=STEPS {
        let t = step as f32 / STEPS as f32;
        let u = 1.0 - t;
        let x = u * u * from.x + 2.0 * u * t * control.x + t * t * to.x;
        let y = u * u * from.y + 2.0 * u * t * control.y + t * t * to.y;
        out.push(Pos2::new(x, y));
    }
}

// ---------------------------------------------------------------------------
// Transforms and colours

fn parse_transform(raw: &str) -> Transform {
    let mut result = Transform::IDENTITY;
    let mut rest = raw;
    while let Some(open) = rest.find('(') {
        let name = rest[..open].trim();
        let Some(close) = rest[open..].find(')') else {
            break;
        };
        let arguments = numbers(&rest[open + 1..open + close]);
        let step = match name {
            "translate" => Transform {
                e: arguments.first().copied().unwrap_or(0.0),
                f: arguments.get(1).copied().unwrap_or(0.0),
                ..Transform::IDENTITY
            },
            "scale" => {
                let sx = arguments.first().copied().unwrap_or(1.0);
                let sy = arguments.get(1).copied().unwrap_or(sx);
                Transform {
                    a: sx,
                    d: sy,
                    ..Transform::IDENTITY
                }
            }
            "rotate" => {
                let angle = arguments.first().copied().unwrap_or(0.0).to_radians();
                let (sin, cos) = angle.sin_cos();
                let rotation = Transform {
                    a: cos,
                    b: sin,
                    c: -sin,
                    d: cos,
                    e: 0.0,
                    f: 0.0,
                };
                if arguments.len() >= 3 {
                    let cx = arguments[1];
                    let cy = arguments[2];
                    Transform {
                        e: cx,
                        f: cy,
                        ..Transform::IDENTITY
                    }
                    .then(rotation)
                    .then(Transform {
                        e: -cx,
                        f: -cy,
                        ..Transform::IDENTITY
                    })
                } else {
                    rotation
                }
            }
            "matrix" if arguments.len() >= 6 => Transform {
                a: arguments[0],
                b: arguments[1],
                c: arguments[2],
                d: arguments[3],
                e: arguments[4],
                f: arguments[5],
            },
            _ => Transform::IDENTITY,
        };
        result = result.then(step);
        rest = &rest[open + close + 1..];
    }
    result
}

fn parse_color(raw: &str) -> Option<Color32> {
    let value = raw.trim();
    if value.is_empty() || value.eq_ignore_ascii_case("none") || value == "transparent" {
        return None;
    }
    if let Some(hex) = value.strip_prefix('#') {
        let digits: Vec<u8> = hex
            .chars()
            .map(|ch| ch.to_digit(16).unwrap_or(0) as u8)
            .collect();
        return match digits.len() {
            3 => Some(Color32::from_rgb(
                digits[0] * 17,
                digits[1] * 17,
                digits[2] * 17,
            )),
            4 => Some(Color32::from_rgba_unmultiplied(
                digits[0] * 17,
                digits[1] * 17,
                digits[2] * 17,
                digits[3] * 17,
            )),
            6 => Some(Color32::from_rgb(
                digits[0] * 16 + digits[1],
                digits[2] * 16 + digits[3],
                digits[4] * 16 + digits[5],
            )),
            8 => Some(Color32::from_rgba_unmultiplied(
                digits[0] * 16 + digits[1],
                digits[2] * 16 + digits[3],
                digits[4] * 16 + digits[5],
                digits[6] * 16 + digits[7],
            )),
            _ => None,
        };
    }
    if let Some(inner) = value
        .strip_prefix("rgb(")
        .or_else(|| value.strip_prefix("rgba("))
        .and_then(|rest| rest.strip_suffix(')'))
    {
        let parts = numbers(inner);
        if parts.len() >= 3 {
            let alpha = parts
                .get(3)
                .map(|a| (a * 255.0).clamp(0.0, 255.0) as u8)
                .unwrap_or(255);
            return Some(Color32::from_rgba_unmultiplied(
                parts[0].clamp(0.0, 255.0) as u8,
                parts[1].clamp(0.0, 255.0) as u8,
                parts[2].clamp(0.0, 255.0) as u8,
                alpha,
            ));
        }
    }
    let named = match value.to_ascii_lowercase().as_str() {
        "black" => Color32::BLACK,
        "white" => Color32::WHITE,
        "red" => Color32::from_rgb(0xff, 0x00, 0x00),
        "green" => Color32::from_rgb(0x00, 0x80, 0x00),
        "lime" => Color32::from_rgb(0x00, 0xff, 0x00),
        "blue" => Color32::from_rgb(0x00, 0x00, 0xff),
        "cyan" | "aqua" => Color32::from_rgb(0x00, 0xff, 0xff),
        "magenta" | "fuchsia" => Color32::from_rgb(0xff, 0x00, 0xff),
        "yellow" => Color32::from_rgb(0xff, 0xff, 0x00),
        "orange" => Color32::from_rgb(0xff, 0xa5, 0x00),
        "purple" => Color32::from_rgb(0x80, 0x00, 0x80),
        "gray" | "grey" => Color32::from_rgb(0x80, 0x80, 0x80),
        "silver" => Color32::from_rgb(0xc0, 0xc0, 0xc0),
        "navy" => Color32::from_rgb(0x00, 0x00, 0x80),
        "teal" => Color32::from_rgb(0x00, 0x80, 0x80),
        "maroon" => Color32::from_rgb(0x80, 0x00, 0x00),
        "olive" => Color32::from_rgb(0x80, 0x80, 0x00),
        "brown" => Color32::from_rgb(0xa5, 0x2a, 0x2a),
        "pink" => Color32::from_rgb(0xff, 0xc0, 0xcb),
        "currentcolor" => Color32::from_rgb(0xab, 0xb2, 0xbf),
        _ => return None,
    };
    Some(named)
}

// ---------------------------------------------------------------------------
// Rasterising

struct Canvas {
    w: usize,
    h: usize,
    /// Premultiplied RGBA, straight from the compositor.
    pixels: Vec<[f32; 4]>,
    mask: Vec<bool>,
}

impl Canvas {
    fn new(out_w: usize, out_h: usize) -> Self {
        let w = out_w * SUPERSAMPLE;
        let h = out_h * SUPERSAMPLE;
        Self {
            w,
            h,
            pixels: vec![[0.0; 4]; w * h],
            mask: vec![false; w * h],
        }
    }

    /// Draw one coverage mask of `color` over what is already there.
    fn paint(&mut self, color: Color32, build: impl FnOnce(&mut [bool])) {
        self.mask.fill(false);
        build(&mut self.mask);

        let alpha = color.a() as f32 / 255.0;
        if alpha <= 0.0 {
            return;
        }
        let src = [
            color.r() as f32 / 255.0 * alpha,
            color.g() as f32 / 255.0 * alpha,
            color.b() as f32 / 255.0 * alpha,
            alpha,
        ];
        for (index, covered) in self.mask.iter().enumerate() {
            if *covered {
                let dst = &mut self.pixels[index];
                for channel in 0..3 {
                    dst[channel] = src[channel] + dst[channel] * (1.0 - alpha);
                }
                dst[3] = alpha + dst[3] * (1.0 - alpha);
            }
        }
    }

    fn finish(&self, out_w: usize, out_h: usize) -> ColorImage {
        let mut pixels = Vec::with_capacity(out_w * out_h);
        let samples = (SUPERSAMPLE * SUPERSAMPLE) as f32;
        for y in 0..out_h {
            for x in 0..out_w {
                let mut sum = [0.0f32; 4];
                for sy in 0..SUPERSAMPLE {
                    for sx in 0..SUPERSAMPLE {
                        let index = (y * SUPERSAMPLE + sy) * self.w + (x * SUPERSAMPLE + sx);
                        let pixel = self.pixels[index];
                        for (channel, value) in pixel.iter().enumerate() {
                            sum[channel] += value;
                        }
                    }
                }
                let alpha = sum[3] / samples;
                if alpha <= 0.002 {
                    pixels.push(Color32::TRANSPARENT);
                    continue;
                }
                pixels.push(Color32::from_rgba_unmultiplied(
                    ((sum[0] / samples / alpha) * 255.0).round().clamp(0.0, 255.0) as u8,
                    ((sum[1] / samples / alpha) * 255.0).round().clamp(0.0, 255.0) as u8,
                    ((sum[2] / samples / alpha) * 255.0).round().clamp(0.0, 255.0) as u8,
                    (alpha * 255.0).round().clamp(0.0, 255.0) as u8,
                ));
            }
        }
        ColorImage {
            size: [out_w, out_h],
            pixels,
        }
    }
}

fn fill_mask(mask: &mut [bool], w: usize, h: usize, subs: &[Sub]) {
    let mut edges: Vec<(f32, f32, f32, f32)> = Vec::new();
    let mut min_y = f32::INFINITY;
    let mut max_y = f32::NEG_INFINITY;
    for sub in subs {
        if sub.pts.len() < 2 {
            continue;
        }
        let count = if sub.closed {
            sub.pts.len()
        } else {
            sub.pts.len() - 1
        };
        for index in 0..count {
            let a = sub.pts[index];
            let b = sub.pts[(index + 1) % sub.pts.len()];
            min_y = min_y.min(a.y.min(b.y));
            max_y = max_y.max(a.y.max(b.y));
            edges.push((a.x, a.y, b.x, b.y));
        }
    }
    if edges.is_empty() {
        return;
    }
    let first = min_y.max(0.0).floor() as usize;
    let last = (max_y.floor() as usize + 1).min(h);
    let mut crossings: Vec<f32> = Vec::new();
    for y in first..last {
        let center = y as f32 + 0.5;
        crossings.clear();
        for (x0, y0, x1, y1) in &edges {
            if (*y0 <= center && *y1 > center) || (*y1 <= center && *y0 > center) {
                let t = (center - *y0) / (*y1 - *y0);
                crossings.push(*x0 + t * (*x1 - *x0));
            }
        }
        crossings.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
        for pair in crossings.chunks_exact(2) {
            let start = pair[0].max(0.0);
            let end = pair[1].min(w as f32);
            if end <= start {
                continue;
            }
            let row = y * w;
            let from = start.floor() as usize;
            let to = (end.ceil() as usize).min(w);
            for x in from..to {
                if (x as f32 + 0.5) >= start && (x as f32 + 0.5) < end {
                    mask[row + x] = true;
                }
            }
        }
    }
}

fn stroke_mask(mask: &mut [bool], w: usize, h: usize, subs: &[Sub], width: f32) {
    let half = (width / 2.0).max(0.5);
    for sub in subs {
        if sub.pts.len() < 2 {
            continue;
        }
        let count = if sub.closed {
            sub.pts.len()
        } else {
            sub.pts.len() - 1
        };
        for index in 0..count {
            let a = sub.pts[index];
            let b = sub.pts[(index + 1) % sub.pts.len()];
            let direction = b - a;
            let length = direction.length();
            if length < 0.01 {
                stamp_circle(mask, w, h, a, half);
                continue;
            }
            let normal = egui::Vec2::new(-direction.y, direction.x) / length * half;
            let quad = [a + normal, b + normal, b - normal, a - normal];
            stamp_polygon(mask, w, h, &quad);
        }
        // Round caps and joins fall out of a disc at every vertex.
        for point in &sub.pts {
            stamp_circle(mask, w, h, *point, half);
        }
    }
}

fn stamp_polygon(mask: &mut [bool], w: usize, h: usize, points: &[Pos2]) {
    let mut min_y = f32::INFINITY;
    let mut max_y = f32::NEG_INFINITY;
    for point in points {
        min_y = min_y.min(point.y);
        max_y = max_y.max(point.y);
    }
    let first = min_y.max(0.0).floor() as usize;
    let last = (max_y.floor() as usize + 1).min(h);
    let mut crossings: Vec<f32> = Vec::new();
    for y in first..last {
        let center = y as f32 + 0.5;
        crossings.clear();
        for index in 0..points.len() {
            let a = points[index];
            let b = points[(index + 1) % points.len()];
            if (a.y <= center && b.y > center) || (b.y <= center && a.y > center) {
                let t = (center - a.y) / (b.y - a.y);
                crossings.push(a.x + t * (b.x - a.x));
            }
        }
        crossings.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
        for pair in crossings.chunks_exact(2) {
            let start = pair[0].max(0.0);
            let end = pair[1].min(w as f32);
            if end <= start {
                continue;
            }
            let row = y * w;
            for x in start.floor() as usize..(end.ceil() as usize).min(w) {
                if (x as f32 + 0.5) >= start && (x as f32 + 0.5) < end {
                    mask[row + x] = true;
                }
            }
        }
    }
}

fn stamp_circle(mask: &mut [bool], w: usize, h: usize, center: Pos2, radius: f32) {
    if radius < 0.3 {
        return;
    }
    const SIDES: usize = 10;
    let points: Vec<Pos2> = (0..SIDES)
        .map(|side| {
            let angle = side as f32 * std::f32::consts::TAU / SIDES as f32;
            Pos2::new(
                center.x + radius * angle.cos(),
                center.y + radius * angle.sin(),
            )
        })
        .collect();
    stamp_polygon(mask, w, h, &points);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_viewbox_shapes_and_colours() {
        let document = parse(
            r##"<svg viewBox="0 0 10 20"><g fill="#f00"><rect x="1" y="1" width="4" height="4"/></g></svg>"##,
        );
        assert_eq!(document.view, [0.0, 0.0, 10.0, 20.0]);
        assert_eq!(document.shapes.len(), 1);
        assert_eq!(document.shapes[0].fill, Some(Color32::from_rgb(255, 0, 0)));
        assert!(document.shapes[0].subs[0].closed);
    }

    #[test]
    fn path_subpaths_keep_their_closure() {
        let subs = path_subs("M0 0 L10 0 L10 10 Z M2 2 L4 2 L4 4 Z");
        assert_eq!(subs.len(), 2);
        assert!(subs[0].closed && subs[1].closed);
        assert_eq!(subs[0].pts.len(), 3);
    }

    #[test]
    fn rasterises_a_square_through_the_middle() {
        let image = rasterize(
            r##"<svg viewBox="0 0 10 10"><rect width="10" height="10" fill="#000"/></svg>"##,
            64.0,
            64.0,
        )
        .expect("image");
        let center = image.size[1] / 2 * image.size[0] + image.size[0] / 2;
        assert_eq!(image.pixels[center], Color32::BLACK);
        assert_eq!(image.pixels[0], Color32::TRANSPARENT);
    }

    #[test]
    fn the_app_logo_renders_its_counter_through() {
        let image = rasterize(include_str!("../assets/logo.svg"), 256.0, 256.0).expect("logo");
        let (w, h) = (image.size[0], image.size[1]);
        let at = |x: usize, y: usize| image.pixels[y * w + x];
        // The middle-lower box is the inverted counter: the surface shows.
        assert_eq!(at(w / 2, h * 67 / 100), Color32::TRANSPARENT);
        // Just above it, the band is solid accent.
        assert!(at(w / 2, h * 47 / 100).a() > 240);
        // And the corners of the canvas stay empty.
        assert_eq!(at(0, 0), Color32::TRANSPARENT);
    }

    #[test]
    fn style_attributes_supply_the_paint() {
        let image = rasterize(
            r##"<svg viewBox="0 0 10 10"><rect width="10" height="10" style="fill:#61afef"/></svg>"##,
            64.0,
            64.0,
        )
        .expect("image");
        let center = image.size[1] / 2 * image.size[0] + image.size[0] / 2;
        assert_eq!(image.pixels[center], Color32::from_rgb(0x61, 0xaf, 0xef));
    }

    #[test]
    fn empty_documents_are_rejected() {
        assert!(rasterize("<svg></svg>", 64.0, 64.0).is_none());
        assert!(rasterize("not svg at all", 64.0, 64.0).is_none());
    }
}
