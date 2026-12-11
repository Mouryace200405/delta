//! Knowledge graph over `<vault>/notes/`: one node per note, one edge per link.
//!
//! The graph is built in one pass over the files and laid out deterministically,
//! so the UI can draw it from a cached value without any per-frame work. Only
//! `[[wiki links]]` and markdown links to `.md` files count as edges; links that
//! point at nothing are counted rather than guessed at.

use crate::notes::list_notes;
use crate::vault::Vault;
use anyhow::Result;
use std::collections::{HashMap, VecDeque};
use std::path::PathBuf;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Node {
    /// Path relative to `notes/`.
    pub rel: PathBuf,
    pub title: String,
    /// Number of links touching this note, in either direction.
    pub degree: usize,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Edge {
    pub from: usize,
    pub to: usize,
    /// Which way the link points: `Forward` is `from` → `to`, `Back` the other
    /// way and `Both` when the two notes link to each other.
    pub dir: Dir,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Dir {
    Forward,
    Back,
    Both,
}

#[derive(Clone, Debug, Default)]
pub struct Graph {
    pub nodes: Vec<Node>,
    /// One normalised position per node, inside roughly `[-1, 1]`.
    pub pos: Vec<[f32; 2]>,
    pub edges: Vec<Edge>,
    /// Links that point at a note which does not exist.
    pub dangling: usize,
    /// Notes left out because of the node limit or the orphan setting.
    pub omitted: usize,
}

impl Graph {
    pub fn is_empty(&self) -> bool {
        self.nodes.is_empty()
    }

    /// Positions are deterministic: the same notes always draw the same way.
    fn set_positions(&mut self) {
        self.pos = layout(&self.nodes, &self.edges);
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Limits {
    pub max_nodes: usize,
    pub include_orphans: bool,
}

impl Default for Limits {
    fn default() -> Self {
        Self {
            max_nodes: 400,
            include_orphans: true,
        }
    }
}

/// Build the graph for a vault. Reads every note once; no other IO.
pub fn build(vault: &Vault, limits: Limits) -> Result<Graph> {
    let entries = list_notes(vault)?;

    let mut rels: Vec<PathBuf> = Vec::new();
    let mut titles: Vec<String> = Vec::new();
    let mut links: Vec<Vec<String>> = Vec::new();

    for entry in entries.iter().filter(|entry| !entry.is_dir) {
        let path = vault.notes_dir().join(&entry.rel);
        let body = std::fs::read_to_string(&path).unwrap_or_default();
        rels.push(entry.rel.clone());
        titles.push(entry.title().to_string());
        links.push(links_in(&body));
    }

    let total = rels.len();

    // Resolution tables: path without `.md`, then bare title.
    let mut by_path: HashMap<String, usize> = HashMap::new();
    let mut by_title: HashMap<String, Vec<usize>> = HashMap::new();
    for (index, title) in titles.iter().enumerate() {
        let mut rel = rels[index].to_string_lossy().replace('\\', "/");
        if let Some(stem) = rel.strip_suffix(".md") {
            rel = stem.to_string();
        }
        by_path.entry(normalise(&rel)).or_insert(index);
        by_title.entry(normalise(title)).or_default().push(index);
    }

    let mut raw_edges: Vec<(usize, usize, Dir)> = Vec::new();
    let mut seen: HashMap<(usize, usize), usize> = HashMap::new();
    let mut dangling = 0usize;

    for (from, targets) in links.iter().enumerate() {
        for target in targets {
            let Some(to) = resolve(target, &by_path, &by_title) else {
                dangling += 1;
                continue;
            };
            if to == from {
                continue;
            }
            let ordered = if from < to { (from, to) } else { (to, from) };
            let dir = if from < to { Dir::Forward } else { Dir::Back };
            match seen.get(&ordered) {
                Some(&slot) => raw_edges[slot].2 = Dir::Both,
                None => {
                    seen.insert(ordered, raw_edges.len());
                    raw_edges.push((ordered.0, ordered.1, dir));
                }
            }
        }
    }

    let mut degree = vec![0usize; total];
    for (a, b, _) in &raw_edges {
        degree[*a] += 1;
        degree[*b] += 1;
    }

    // Keep the best connected notes when the vault is larger than the limit.
    let mut keep: Vec<usize> = (0..total).collect();
    if limits.max_nodes > 0 && total > limits.max_nodes {
        keep.sort_by(|a, b| {
            degree[*b]
                .cmp(&degree[*a])
                .then_with(|| titles[*a].cmp(&titles[*b]))
        });
        keep.truncate(limits.max_nodes);
        keep.sort_unstable();
    }
    if !limits.include_orphans {
        keep.retain(|index| degree[*index] > 0);
    }

    let mut slot: Vec<Option<usize>> = vec![None; total];
    let mut nodes: Vec<Node> = Vec::with_capacity(keep.len());
    for (new, old) in keep.iter().enumerate() {
        slot[*old] = Some(new);
        nodes.push(Node {
            rel: rels[*old].clone(),
            title: titles[*old].clone(),
            degree: degree[*old],
        });
    }

    let mut edges: Vec<Edge> = Vec::new();
    for (a, b, dir) in &raw_edges {
        if let (Some(from), Some(to)) = (slot[*a], slot[*b]) {
            edges.push(Edge {
                from,
                to,
                dir: *dir,
            });
        }
    }
    edges.sort_by_key(|edge| (edge.from, edge.to));

    let mut graph = Graph {
        nodes,
        pos: Vec::new(),
        edges,
        dangling,
        omitted: total - keep.len(),
    };
    graph.set_positions();
    Ok(graph)
}

/// Every link target in a note, in the order it appears.
pub fn links_in(text: &str) -> Vec<String> {
    let bytes = text.as_bytes();
    let mut out = Vec::new();
    let mut i = 0;

    while i < bytes.len() {
        if bytes[i] == b'[' {
            if bytes.get(i + 1) == Some(&b'[') {
                if let Some(end) = text[i + 2..].find("]]") {
                    if let Some(link) = clean_wiki(&text[i + 2..i + 2 + end]) {
                        out.push(link);
                    }
                    i += 2 + end + 2;
                    continue;
                }
            } else if let Some(close) = text[i + 1..].find(']') {
                let after = i + 1 + close + 1;
                if bytes.get(after) == Some(&b'(') {
                    if let Some(paren) = text[after + 1..].find(')') {
                        if let Some(link) = clean_markdown(&text[after + 1..after + 1 + paren]) {
                            out.push(link);
                        }
                        i = after + 1 + paren + 1;
                        continue;
                    }
                }
            }
        }
        i += 1;
    }

    out
}

/// `[[Target]]`, `[[Target|alias]]` and `[[Target#heading]]` all name `Target`.
fn clean_wiki(inner: &str) -> Option<String> {
    let target = inner.split('|').next()?.split('#').next()?.trim();
    let target = target.strip_suffix(".md").unwrap_or(target).trim();
    (!target.is_empty() && !target.contains("://")).then(|| target.to_string())
}

/// Only links to a real `.md` file count; images, anchors and URLs are ignored.
fn clean_markdown(target: &str) -> Option<String> {
    let target = target.trim();
    if target.is_empty() || target.contains("://") || target.starts_with("mailto:") {
        return None;
    }
    // `Note.md#heading` points at the note, not at the heading.
    let target = target.split('#').next()?.trim();
    if !target.to_lowercase().ends_with(".md") {
        return None;
    }
    let target = target.strip_suffix(".md").unwrap_or(target).trim();
    (!target.is_empty()).then(|| target.to_string())
}

fn normalise(text: &str) -> String {
    text.trim().to_lowercase().replace('\\', "/")
}

fn resolve(
    target: &str,
    by_path: &HashMap<String, usize>,
    by_title: &HashMap<String, Vec<usize>>,
) -> Option<usize> {
    let key = normalise(target);
    if key.is_empty() {
        return None;
    }
    let key = key.strip_prefix("./").unwrap_or(&key).to_string();

    if let Some(index) = by_path.get(&key) {
        return Some(*index);
    }
    if let Some(list) = by_title.get(&key) {
        return list.first().copied();
    }
    // `[[Projects/Plan]]` may still mean the only note called "Plan".
    if let Some(tail) = key.rsplit('/').next() {
        if let Some(list) = by_title.get(tail) {
            return list.first().copied();
        }
    }
    None
}

/// A deterministic layout: each connected component is packed on a spiral, and
/// inside a component nodes sit on rings by breadth-first distance from its
/// busiest note. Linear in the number of nodes, so it is cheap on big vaults.
fn layout(nodes: &[Node], edges: &[Edge]) -> Vec<[f32; 2]> {
    let count = nodes.len();
    if count == 0 {
        return Vec::new();
    }

    let mut adj: Vec<Vec<usize>> = vec![Vec::new(); count];
    for edge in edges {
        adj[edge.from].push(edge.to);
        adj[edge.to].push(edge.from);
    }

    // Connected components, biggest first.
    let mut seen = vec![false; count];
    let mut components: Vec<Vec<usize>> = Vec::new();
    for start in 0..count {
        if seen[start] {
            continue;
        }
        let mut component = Vec::new();
        let mut queue = VecDeque::from([start]);
        seen[start] = true;
        while let Some(node) = queue.pop_front() {
            component.push(node);
            for &next in &adj[node] {
                if !seen[next] {
                    seen[next] = true;
                    queue.push_back(next);
                }
            }
        }
        components.push(component);
    }
    components.sort_by(|a, b| b.len().cmp(&a.len()).then_with(|| a[0].cmp(&b[0])));

    let mut pos = vec![[0.0f32; 2]; count];
    let mut extent: f32 = 0.0;

    for (component_index, component) in components.iter().enumerate() {
        // Golden-angle spiral keeps components apart without a packing pass.
        let ring = (component_index as f32).sqrt() * 0.5;
        let angle = component_index as f32 * 2.399_963;
        let center = [ring * angle.cos(), ring * angle.sin()];

        let root = *component
            .iter()
            .max_by_key(|index| (nodes[**index].degree, std::cmp::Reverse(**index)))
            .unwrap_or(&component[0]);

        let mut layer: HashMap<usize, usize> = HashMap::new();
        layer.insert(root, 0);
        let mut order = Vec::new();
        let mut queue = VecDeque::from([root]);
        while let Some(node) = queue.pop_front() {
            order.push(node);
            let depth = layer[&node];
            for &next in &adj[node] {
                if !layer.contains_key(&next) {
                    layer.insert(next, depth + 1);
                    queue.push_back(next);
                }
            }
        }
        for &node in component {
            if !layer.contains_key(&node) {
                layer.insert(node, 0);
                order.push(node);
            }
        }

        let depths = layer.values().copied().max().unwrap_or(0);
        let mut per_layer = vec![0usize; depths + 1];
        for node in &order {
            per_layer[layer[node]] += 1;
        }
        let mut placed_in_layer = vec![0usize; depths + 1];

        for node in order {
            let depth = layer[&node];
            let index = placed_in_layer[depth];
            placed_in_layer[depth] += 1;
            let radius = depth as f32 * 0.24;
            let fraction = (index as f32 + 0.5) / per_layer[depth].max(1) as f32;
            // Stagger each ring so links do not line up into spokes.
            let theta = fraction * std::f32::consts::TAU + depth as f32 * 0.6;
            let point = [
                center[0] + radius * theta.cos(),
                center[1] + radius * theta.sin(),
            ];
            extent = extent.max(point[0].abs()).max(point[1].abs());
            pos[node] = point;
        }
    }

    // Normalise into [-1, 1] so the view can scale by its own size.
    let scale = if extent > 1e-4 { 1.0 / extent } else { 1.0 };
    for point in &mut pos {
        point[0] *= scale;
        point[1] *= scale;
    }
    pos
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::notes::write_note;

    fn vault_with_notes(notes: &[(&str, &str)]) -> (tempfile::TempDir, Vault) {
        let dir = tempfile::tempdir().unwrap();
        let vault = Vault::open(dir.path()).unwrap();
        for (rel, body) in notes {
            write_note(&vault, rel, body).unwrap();
        }
        (dir, vault)
    }

    #[test]
    fn parses_wiki_aliases_headings_and_markdown_links() {
        let links = links_in(
            "see [[Alpha]] and [[Beta|bee]] and [[Gamma#part]]\n\
             ![img](photo.png) and [doc](Projects/Delta.md#top) and [web](https://x.test/a.md)\n\
             unclosed [[ nope",
        );
        assert_eq!(links, vec!["Alpha", "Beta", "Gamma", "Projects/Delta"]);
    }

    #[test]
    fn links_become_edges_between_notes() {
        let (_dir, vault) = vault_with_notes(&[
            ("Alpha.md", "# Alpha\n\n[[Beta]]"),
            ("Beta.md", "# Beta\n\n[[alpha]] and [[Missing]]"),
            ("Projects/Delta.md", "# Delta\n\n[alpha](../Alpha.md)"),
        ]);
        let graph = build(&vault, Limits::default()).unwrap();

        assert_eq!(graph.nodes.len(), 3);
        let index = |title: &str| {
            graph
                .nodes
                .iter()
                .position(|node| node.title == title)
                .unwrap()
        };
        let edge = |a: usize, b: usize| {
            graph
                .edges
                .iter()
                .find(|edge| edge.from == a.min(b) && edge.to == a.max(b))
                .unwrap_or_else(|| panic!("no edge between {a} and {b}"))
        };
        // Alpha and Beta link to each other; only Delta links to Alpha.
        assert_eq!(
            edge(index("Alpha"), index("Beta")).dir,
            Dir::Both
        );
        assert_ne!(
            edge(index("Alpha"), index("Delta")).dir,
            Dir::Both
        );

        let alpha = &graph.nodes[index("Alpha")];
        let beta = &graph.nodes[index("Beta")];
        let delta = &graph.nodes[index("Delta")];
        assert_eq!((alpha.degree, beta.degree, delta.degree), (2, 1, 1));
        assert_eq!(graph.dangling, 1);
    }

    #[test]
    fn orphans_can_be_hidden() {
        let (_dir, vault) = vault_with_notes(&[
            ("Alpha.md", "[[Beta]]"),
            ("Beta.md", "nothing"),
            ("Loose.md", "nothing"),
        ]);
        let full = build(&vault, Limits::default()).unwrap();
        assert_eq!(full.nodes.len(), 3);

        let linked = build(
            &vault,
            Limits {
                include_orphans: false,
                ..Limits::default()
            },
        )
        .unwrap();
        assert_eq!(linked.nodes.len(), 2);
        assert_eq!(linked.omitted, 1);
        assert!(linked.nodes.iter().all(|node| node.title != "Loose"));
    }

    #[test]
    fn node_limit_keeps_the_busiest_notes() {
        let mut notes = Vec::new();
        for index in 0..8 {
            notes.push((
                format!("Note {index}.md"),
                format!("[[Note {}]]", (index + 1) % 8),
            ));
        }
        let pairs: Vec<(&str, &str)> = notes
            .iter()
            .map(|(rel, body)| (rel.as_str(), body.as_str()))
            .collect();
        let (_dir, vault) = vault_with_notes(&pairs);

        let graph = build(
            &vault,
            Limits {
                max_nodes: 4,
                include_orphans: true,
            },
        )
        .unwrap();
        assert_eq!(graph.nodes.len(), 4);
        assert_eq!(graph.omitted, 4);
        assert!(graph.edges.iter().all(|edge| edge.from < 4 && edge.to < 4));
    }

    #[test]
    fn layout_is_finite_stable_and_inside_the_box() {
        let (_dir, vault) = vault_with_notes(&[
            ("Alpha.md", "[[Beta]] [[Delta]]"),
            ("Beta.md", "[[Gamma]]"),
            ("Gamma.md", ""),
            ("Delta.md", ""),
            ("Loose.md", ""),
        ]);
        let graph = build(&vault, Limits::default()).unwrap();
        assert_eq!(graph.pos.len(), graph.nodes.len());
        for point in &graph.pos {
            assert!(point[0].is_finite() && point[1].is_finite());
            assert!(point[0].abs() <= 1.001 && point[1].abs() <= 1.001);
        }
        assert_ne!(graph.pos[0], graph.pos[1]);

        let again = build(&vault, Limits::default()).unwrap();
        assert_eq!(graph.pos, again.pos);
    }

    #[test]
    fn empty_vault_has_an_empty_graph() {
        let (_dir, vault) = vault_with_notes(&[]);
        let graph = build(&vault, Limits::default()).unwrap();
        assert!(graph.is_empty());
        assert!(graph.pos.is_empty());
        assert!(graph.edges.is_empty());
    }

    #[test]
    fn link_direction_is_remembered() {
        let (_dir, vault) = vault_with_notes(&[
            ("Alpha.md", "[[Beta]]"),
            ("Beta.md", ""),
            ("Gamma.md", "[beta](Beta.md)"),
            ("Delta.md", "[[Alpha]]"),
        ]);
        let graph = build(&vault, Limits::default()).unwrap();
        let dir = |a: &str, b: &str| {
            let find = |title: &str| {
                graph
                    .nodes
                    .iter()
                    .position(|node| node.title == title)
                    .unwrap()
            };
            let (a, b) = (find(a), find(b));
            graph
                .edges
                .iter()
                .find(|edge| edge.from == a && edge.to == b)
                .map(|edge| edge.dir)
                .unwrap()
        };
        // One-way links keep their direction instead of becoming undirected.
        assert_ne!(dir("Alpha", "Beta"), Dir::Both);
        assert_ne!(dir("Beta", "Gamma"), Dir::Both);
        assert_ne!(dir("Alpha", "Delta"), Dir::Both);
    }
}
