//! Deterministic staged layout, compound geometry, port assignment and mental-map metrics.
use crate::collections::{OrderedMap, OrderedSet, StableSort};
use crate::{
    Error,
    model::*,
    ownership::Packing,
    solver::{self, Constraint, L1Term, Weights},
    topology::{FlowAxis, TopologyPlan},
};
use serde::{Deserialize, Serialize};
mod corridors;
mod energy;
mod fans;
mod parallel;
mod stages;
mod typography;
pub(crate) mod viewport;
use corridors::Corridors;
use energy::leader_cost;
pub use energy::{LayoutEnergy, energy};
pub(crate) use energy::{fixed_energy, path_energy, routing_cost};
pub use typography::{CaptionWrap, Typography};
pub use viewport::Viewport;
pub const GRID: f64 = 16.;
// Compare page fit on a frame thirty lines of normal caption text high.
const PAGE_HEIGHT: f64 = 30. * 15.;
const PAGE_ASPECT: f64 = 1.6;
pub(crate) fn is_class_shape(shape: &str) -> bool {
    matches!(shape, "class" | "uml_class")
}
pub(crate) fn is_record_shape(shape: &str) -> bool {
    shape == "sql_table" || is_class_shape(shape)
}
pub(crate) fn is_compact_pseudostate(node: &Node) -> bool {
    let tail = node.id.rsplit('.').next().unwrap_or(&node.id);
    node.ports.is_empty()
        && (matches!(node.shape.as_str(), "initial" | "final")
            || (matches!(node.shape.as_str(), "history" | "deep_history")
                && (node.label.is_empty()
                    || node.label == node.id
                    || node.label == tail
                    || node.label.chars().count() <= 2)))
}
pub(crate) fn class_extra_rows(node: &Node) -> (Vec<String>, Vec<String>) {
    if !is_class_shape(&node.shape) {
        return (Vec::new(), Vec::new());
    }
    let parse = |key: &str| -> Vec<String> {
        node.attrs
            .get(key)
            .map(|v| {
                crate::model::unquote(v.text.trim())
                    .lines()
                    .map(str::trim)
                    .filter(|line| !line.is_empty())
                    .map(str::to_string)
                    .collect()
            })
            .unwrap_or_default()
    };
    (parse("fields"), parse("methods"))
}
pub(crate) fn class_header_height(node: &Node) -> f64 {
    if !is_class_shape(&node.shape) {
        return 0.;
    }
    let stereo = if node
        .attrs
        .get("stereotype")
        .is_some_and(|v| !crate::model::unquote(v.text.trim()).trim().is_empty())
    {
        16.
    } else {
        0.
    };
    let title = crate::labels::node_title(node);
    stereo + title.lines().count().max(1) as f64 * 20. + 16.
}
pub(crate) fn record_slot_offset(node: &Node, offset_grid: f64, grid: f64) -> f64 {
    class_header_height(node) + offset_grid * grid
}
pub(crate) fn record_row_width(raw: &str) -> f64 {
    let (left, right) = crate::labels::split_record_row(raw);
    if let Some(ty) = right {
        crate::labels::text_width(left) * 13. / 15.
            + crate::labels::text_width(ty) * 12. / 15.
            + 52.
    } else {
        crate::labels::text_width(raw) * 13. / 15. + 28.
    }
}
pub(crate) fn header_height(node: &Node) -> f64 {
    24. + (node.label.split('\n').count() - 1) as f64 * 20.
}
pub(crate) fn container_header_rect(node: &Node, r: Rect) -> Option<Rect> {
    if !node.container || is_record_shape(&node.shape) {
        return None;
    }
    let width = (crate::labels::text_width(&node.label) * 16. / 15. + 8.).min((r.w - 24.).max(0.));
    let h = header_height(node);
    Some(Rect::new(
        r.left() + 12. + width / 2.,
        r.top() + 19. + (h - 24.) / 2.,
        width,
        28. + h - 24.,
    ))
}
pub(crate) fn container_header_rect_with_ports(
    node: &Node,
    r: Rect,
    ports: &OrderedMap<String, PortPlacement>,
) -> Option<Rect> {
    let base = container_header_rect(node, r)?;
    if base.w <= 0. {
        return Some(base);
    }
    let min_x = r.left() + 12.;
    let max_x = r.right() - 12.;
    if max_x - min_x < base.w {
        return Some(base);
    }
    let mut blocked: Vec<(f64, f64)> = ports
        .values()
        .filter(|p| {
            p.side == Side::N
                && (p.point.y - r.top()).abs() <= 12. + 1e-6
                && p.point.x >= r.left() - 1e-6
                && p.point.x <= r.right() + 1e-6
        })
        .map(|p| ((p.point.x - 12.).max(min_x), (p.point.x + 12.).min(max_x)))
        .filter(|(lo, hi)| hi > lo)
        .collect();
    if blocked.is_empty() {
        return Some(base);
    }
    blocked.stable_sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.total_cmp(&b.1)));
    let mut cursor = min_x;
    for (lo, hi) in blocked {
        if cursor + base.w <= lo + 1e-6 {
            return Some(Rect::new(cursor + base.w / 2., base.y, base.w, base.h));
        }
        cursor = cursor.max(hi);
    }
    if cursor + base.w <= max_x + 1e-6 {
        return Some(Rect::new(cursor + base.w / 2., base.y, base.w, base.h));
    }
    Some(base)
}
pub(crate) fn sql_table_title_rect(node: &Node, r: Rect) -> Option<Rect> {
    if node.shape != "sql_table" {
        return None;
    }
    let title = crate::labels::node_title(node);
    let w = crate::labels::text_width(&title) * 16. / 15. + 16.;
    let h = crate::labels::text_height(&title);
    Some(Rect::new(r.x, r.top() - h / 2. - 6., w.min(r.w), h))
}
pub(crate) fn top_extra(node: &Node) -> f64 {
    if node.shape == "sql_table" {
        crate::labels::text_height(&crate::labels::node_title(node)) + 12.
    } else {
        0.
    }
}
pub(crate) fn with_top_extra(node: &Node, r: Rect) -> Rect {
    let extra = top_extra(node);
    Rect::new(r.x, r.y - extra / 2., r.w, r.h + extra)
}
pub(crate) fn title_width(node: &Node) -> f64 {
    if is_compact_pseudostate(node) {
        return 36.;
    }
    if let Some(code) = crate::highlight::measure(&node.label, &node.shape) {
        return code.total_w;
    }
    crate::labels::text_width(&crate::labels::node_title(node)) * 16. / 15.
        + 32.
        + crate::shapes::title_gutter(&node.shape)
}
#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
pub struct Point {
    pub x: f64,
    pub y: f64,
}
impl Point {
    pub fn new(x: f64, y: f64) -> Self {
        Self { x, y }
    }
    /// Euclidean distance in drawing units.
    pub fn distance(self, b: Self) -> f64 {
        (self.x - b.x).hypot(self.y - b.y)
    }
    /// L1 distance, used by the orthogonal router's admissible heuristic.
    pub fn manhattan_distance(self, b: Self) -> f64 {
        (self.x - b.x).abs() + (self.y - b.y).abs()
    }
    pub fn offset(self, x: f64, y: f64) -> Self {
        Self::new(self.x + x, self.y + y)
    }
}
#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
pub struct Rect {
    pub x: f64,
    pub y: f64,
    pub w: f64,
    pub h: f64,
}
impl Rect {
    pub fn new(x: f64, y: f64, w: f64, h: f64) -> Self {
        Self { x, y, w, h }
    }
    pub fn left(self) -> f64 {
        self.x - self.w / 2.
    }
    pub fn right(self) -> f64 {
        self.x + self.w / 2.
    }
    pub fn top(self) -> f64 {
        self.y - self.h / 2.
    }
    pub fn bottom(self) -> f64 {
        self.y + self.h / 2.
    }
    pub fn center(self) -> Point {
        Point::new(self.x, self.y)
    }
    pub fn inflate(self, p: f64) -> Self {
        Self {
            w: self.w + 2. * p,
            h: self.h + 2. * p,
            ..self
        }
    }
    pub fn intersects(self, b: Self) -> bool {
        self.left() < b.right() - 1e-6
            && b.left() < self.right() - 1e-6
            && self.top() < b.bottom() - 1e-6
            && b.top() < self.bottom() - 1e-6
    }
    pub fn contains(self, p: Point) -> bool {
        p.x > self.left() + 1e-6
            && p.x < self.right() - 1e-6
            && p.y > self.top() + 1e-6
            && p.y < self.bottom() - 1e-6
    }
    pub fn encloses(self, b: Self) -> bool {
        self.left() <= b.left() + 1e-6
            && self.right() >= b.right() - 1e-6
            && self.top() <= b.top() + 1e-6
            && self.bottom() >= b.bottom() - 1e-6
    }
    pub fn union(self, b: Self) -> Self {
        let l = self.left().min(b.left());
        let r = self.right().max(b.right());
        let t = self.top().min(b.top());
        let d = self.bottom().max(b.bottom());
        Self::new((l + r) / 2., (t + d) / 2., r - l, d - t)
    }
    pub fn blocks(self, a: Point, b: Point) -> bool {
        if (a.y - b.y).abs() < 1e-6 {
            a.y > self.top() + 1e-6
                && a.y < self.bottom() - 1e-6
                && a.x.min(b.x) < self.right() - 1e-6
                && a.x.max(b.x) > self.left() + 1e-6
        } else if (a.x - b.x).abs() < 1e-6 {
            a.x > self.left() + 1e-6
                && a.x < self.right() - 1e-6
                && a.y.min(b.y) < self.bottom() - 1e-6
                && a.y.max(b.y) > self.top() + 1e-6
        } else {
            let mut lo: f64 = 0.;
            let mut hi: f64 = 1.;
            for (start, delta, min, max) in [
                (a.x, b.x - a.x, self.left() + 1e-6, self.right() - 1e-6),
                (a.y, b.y - a.y, self.top() + 1e-6, self.bottom() - 1e-6),
            ] {
                if min >= max {
                    return false;
                }
                let u = (min - start) / delta;
                let v = (max - start) / delta;
                lo = lo.max(u.min(v));
                hi = hi.min(u.max(v));
            }
            lo <= hi
        }
    }
}
fn default_explore_candidates() -> bool {
    true
}
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct LayoutOptions {
    pub grid: f64,
    pub margin: f64,
    pub stub: f64,
    pub port_spacing: f64,
    pub corner: f64,
    pub lane_spacing: f64,
    pub container_padding: f64,
    pub weights: Weights,
    pub variant: Option<String>,
    pub polish_steps: usize,
    pub shape_budget: usize,
    pub max_layer_width: usize,
    /// Preferred shape for unconstrained exports. An explicit viewport
    /// supplies its own aspect and available size, in CSS pixels.
    pub target_aspect_ratio: f64,
    #[serde(default = "default_explore_candidates")]
    pub explore_candidates: bool,
    /// Available content area, excluding the viewer's tools and insets.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub viewport: Option<Viewport>,
}
impl LayoutOptions {
    // Express both dimensions in equivalent reference-page heights.
    // This keeps existing search thresholds valid at any pixel size.
    fn page_axes(&self, frame: Rect) -> (f64, f64) {
        if let Some(v) = self.viewport {
            let (w, h) = v.extents(frame);
            (PAGE_HEIGHT * w, PAGE_HEIGHT * h)
        } else {
            (frame.w / self.target_aspect_ratio, frame.h)
        }
    }

    pub(crate) fn page_extent(&self, frame: Rect) -> f64 {
        let (w, h) = self.page_axes(frame);
        w.max(h)
    }

    fn width_limited(&self, frame: Rect) -> bool {
        let (w, h) = self.page_axes(frame);
        w > h
    }

    fn page_scale(&self, frame: Rect) -> f64 {
        (PAGE_HEIGHT / self.page_extent(frame)).min(1.)
    }

    /// Shortest run between two turns that reads as a deliberate step.
    pub(crate) fn minimum_jog(&self) -> f64 {
        (self.stub * 0.75).min(self.lane_spacing * 1.5)
    }
}

// Only buy extra bends when the original fits at a third of its
// natural scale or less and the long dimension shrinks substantially.
fn large_fit_gain(before: f64, after: f64) -> bool {
    before >= 3. * PAGE_HEIGHT && after <= 0.7 * before
}

impl Default for LayoutOptions {
    fn default() -> Self {
        Self {
            grid: GRID,
            margin: 8.,
            stub: 16.,
            port_spacing: 16.,
            corner: 12.,
            lane_spacing: 8.,
            container_padding: 32.,
            weights: Weights::default(),
            variant: None,
            polish_steps: 20,
            shape_budget: 4096,
            max_layer_width: 0,
            target_aspect_ratio: PAGE_ASPECT,
            explore_candidates: true,
            viewport: None,
        }
    }
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PortPlacement {
    pub point: Point,
    pub stub: Point,
    pub side: Side,
    pub key: String,
}
impl PortPlacement {
    /// The painted tip may be inset on a curved or diagonal face. The
    /// clearance stub always starts at the rectangular envelope.
    pub(crate) fn at(
        node: &Node,
        r: Rect,
        side: Side,
        t: f64,
        key: &str,
        o: &LayoutOptions,
    ) -> Self {
        let wall = match side {
            Side::N => Point::new(r.left() + t, r.top()),
            Side::E => Point::new(r.right(), r.top() + t),
            Side::S => Point::new(r.left() + t, r.bottom()),
            Side::W => Point::new(r.left(), r.top() + t),
        };
        let shape = if node.container && !is_record_shape(&node.shape) {
            "container"
        } else {
            &node.shape
        };
        let (nx, ny) = side.normal();
        Self {
            point: crate::shapes::attachment(shape, r, side, t),
            stub: wall.offset(nx * o.stub, ny * o.stub),
            side,
            key: key.to_owned(),
        }
    }
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Route {
    pub edge: EdgeId,
    pub points: Vec<Point>,
}
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct StabilityMetrics {
    pub translation: Point,
    pub squared_drift: f64,
    pub order_flips: usize,
    pub proximity_distortion: f64,
}
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Layout {
    pub nodes: OrderedMap<NodeId, Rect>,
    pub ports: OrderedMap<String, PortPlacement>,
    pub routes: OrderedMap<EdgeId, Route>,
    pub labels: Vec<crate::labels::LabelPlacement>,
    #[serde(default, skip_serializing_if = "Typography::is_default")]
    pub typography: Typography,
    pub zones: OrderedMap<String, Vec<Point>>,
    pub stability: StabilityMetrics,
    pub diagnostics: Vec<String>,
    pub reused_routes: usize,
    pub solved_nodes: usize,
    pub shape_search_states: usize,
    #[serde(skip)]
    pub cache_key: String,
    #[serde(skip)]
    pub entity_keys: OrderedMap<String, String>,
    #[serde(skip)]
    pub cache_config: String,
}
#[derive(Clone)]
struct PortRequest {
    key: String,
    node: usize,
    side: Side,
    spec: PortConstraint,
    target: f64,
}

#[derive(Debug, Clone, Copy)]
enum AxisVar {
    Leaf(usize),
    Walls { lo: usize, hi: usize },
}

impl AxisVar {
    fn center_terms(self) -> Vec<(usize, f64)> {
        match self {
            Self::Leaf(v) => vec![(v, 1.)],
            Self::Walls { lo, hi } => vec![(lo, 0.5), (hi, 0.5)],
        }
    }

    fn min_edge_terms(self, half: f64) -> (Vec<(usize, f64)>, f64) {
        match self {
            Self::Leaf(v) => (vec![(v, 1.)], -half),
            Self::Walls { lo, .. } => (vec![(lo, 1.)], 0.),
        }
    }

    fn max_edge_terms(self, half: f64) -> (Vec<(usize, f64)>, f64) {
        match self {
            Self::Leaf(v) => (vec![(v, 1.)], half),
            Self::Walls { hi, .. } => (vec![(hi, 1.)], 0.),
        }
    }

    fn anchor_terms(self, part: AnchorPart, half: f64) -> (Vec<(usize, f64)>, f64) {
        match part {
            AnchorPart::Center => (self.center_terms(), 0.),
            AnchorPart::MinWall => self.min_edge_terms(half),
            AnchorPart::MaxWall => self.max_edge_terms(half),
        }
    }
}

fn linear_ge_constraint(
    lhs_terms: &[(usize, f64)],
    lhs_const: f64,
    rhs_terms: &[(usize, f64)],
    rhs_const: f64,
    equality: bool,
) -> Option<Constraint> {
    let mut coeffs: Vec<(usize, f64)> = Vec::with_capacity(lhs_terms.len() + rhs_terms.len());
    for &(idx, c) in lhs_terms {
        if let Some(entry) = coeffs.iter_mut().find(|e| e.0 == idx) {
            entry.1 += c;
        } else {
            coeffs.push((idx, c));
        }
    }
    for &(idx, c) in rhs_terms {
        if let Some(entry) = coeffs.iter_mut().find(|e| e.0 == idx) {
            entry.1 -= c;
        } else {
            coeffs.push((idx, -c));
        }
    }
    coeffs.retain(|(_, c)| c.abs() > 1e-12);
    if coeffs.is_empty() {
        return None;
    }
    Some(Constraint {
        coefficients: coeffs,
        rhs: rhs_const - lhs_const,
        equality,
    })
}

struct PinLockInfo {
    w_locked: Vec<bool>,
    h_locked: Vec<bool>,
    locked_sizes: Vec<(Option<f64>, Option<f64>)>,
    has_pos_pin: bool,
}

fn parse_pin_locks(
    annotations: &[Vec<Annotation>],
    o: &LayoutOptions,
) -> Result<PinLockInfo, Error> {
    let n = annotations.len();
    let mut w_locked = vec![false; n];
    let mut h_locked = vec![false; n];
    let mut locked_sizes = vec![(None, None); n];
    let mut has_pos_pin = false;
    for (i, list) in annotations.iter().enumerate() {
        for a in list.iter().filter(|a| a.name == "pin") {
            if a.attrs.is_empty()
                || a.attrs
                    .keys()
                    .any(|k| !matches!(k.as_str(), "grid" | "x" | "y" | "lock"))
                || a.attrs.contains_key("grid")
                    && (a.attrs.contains_key("x") || a.attrs.contains_key("y"))
            {
                return Err(Error::Layout(
                    "use @pin with grid, individual axes, or a size lock".into(),
                ));
            }
            if a.attrs.contains_key("grid")
                || a.attrs.contains_key("x")
                || a.attrs.contains_key("y")
            {
                has_pos_pin = true;
            }
            if let Some(v) = a.attrs.get("lock") {
                let invalid = || Error::Layout("expected size lock [w: …, h: …]".into());
                let parts = v
                    .text
                    .trim()
                    .strip_prefix('[')
                    .and_then(|s| s.strip_suffix(']'))
                    .ok_or_else(invalid)?;
                for part in parts.trim_end().trim_end_matches(',').split(',') {
                    let (key, raw) = part.split_once(':').ok_or_else(invalid)?;
                    let size = number(raw).ok_or_else(invalid)? * o.grid;
                    if !size.is_finite() || size <= 0. {
                        return Err(Error::Layout(
                            "size locks must be finite and positive".into(),
                        ));
                    }
                    match key.trim() {
                        "w" if !w_locked[i] => {
                            w_locked[i] = true;
                            locked_sizes[i].0 = Some(size);
                        }
                        "h" if !h_locked[i] => {
                            h_locked[i] = true;
                            locked_sizes[i].1 = Some(size);
                        }
                        _ => return Err(invalid()),
                    }
                }
            }
        }
    }
    Ok(PinLockInfo {
        w_locked,
        h_locked,
        locked_sizes,
        has_pos_pin,
    })
}

/// A circular marker has just one diameter. Preserve an explicit lock on
/// either axis, and reject geometry that cannot satisfy both constraints.
fn circle_diameter(
    node: &Node,
    w: f64,
    h: f64,
    w_locked: bool,
    h_locked: bool,
) -> Result<f64, Error> {
    let d = match (w_locked, h_locked) {
        (true, _) => w,
        (false, true) => h,
        _ => w.max(h),
    };
    if (w_locked && h_locked && (w - h).abs() > 1e-6)
        || (!w_locked && w > d + 1e-6)
        || (!h_locked && h > d + 1e-6)
    {
        return Err(Error::Layout(format!(
            "incompatible diameter lock on {}",
            node.id
        )));
    }
    Ok(d)
}

fn compute_base_sizes(
    scene: &SceneGraph,
    locks: &PinLockInfo,
    o: &LayoutOptions,
) -> Result<Vec<Point>, Error> {
    measure_nodes(scene, locks, o, false)
}
fn measure_nodes(
    scene: &SceneGraph,
    locks: &PinLockInfo,
    o: &LayoutOptions,
    room_for_names: bool,
) -> Result<Vec<Point>, Error> {
    let n = scene.nodes.len();
    let mut sizes = Vec::with_capacity(n);
    // Named ports are measured once from the node declaration. Anonymous
    // side constraints belong to their individual endpoints, including
    // both ends of a self-loop. Index these once for all four faces.
    let mut anonymous = vec![Vec::new(); n];
    for e in &scene.edges {
        for ep in [&e.source, &e.target] {
            if ep.port.is_none()
                && ep.constraint.side().is_some()
                && let Some(i) = scene.index(&ep.node)
            {
                anonymous[i].push(ep);
            }
        }
    }
    for (i, node) in scene.nodes.iter().enumerate() {
        let (extra_fields, extra_methods) = class_extra_rows(node);
        let stereo_w = if is_class_shape(&node.shape) {
            node.attrs
                .get("stereotype")
                .map(|v| crate::model::unquote(v.text.trim()))
                .filter(|s| !s.trim().is_empty())
                .map_or(0., |s| {
                    crate::labels::text_width(&format!("«{}»", s.trim())) * 12. / 15. + 28.
                })
        } else {
            0.
        };
        let port_w = node
            .ports
            .values()
            .map(|p| {
                if is_record_shape(&node.shape) {
                    record_row_width(&p.label)
                } else {
                    crate::labels::text_width(&p.label) + 32.
                }
            })
            .reduce(f64::max)
            .unwrap_or(0.);
        let extra_w = extra_fields
            .iter()
            .chain(extra_methods.iter())
            .map(|row| record_row_width(row))
            .reduce(f64::max)
            .unwrap_or(0.);
        let is_pseudostate = is_compact_pseudostate(node);
        let mut w = if is_pseudostate {
            36.
        } else {
            title_width(node)
                .max(112.)
                .max(stereo_w)
                .max(port_w)
                .max(extra_w)
        };
        let has_fixed_rows = is_record_shape(&node.shape)
            && node
                .ports
                .values()
                .any(|p| matches!(p.constraint, PortConstraint::FixedPos { .. }));
        let mut h = if is_pseudostate {
            36.
        } else if is_record_shape(&node.shape)
            && (has_fixed_rows || !extra_fields.is_empty() || !extra_methods.is_empty())
        {
            class_header_height(node).max(36.)
        } else if node.ports.is_empty() {
            48.
        } else {
            (node.ports.len() as f64 + 2.) * o.grid
        };
        let title = crate::labels::node_title(node);
        if let Some(code) = crate::highlight::measure(&node.label, &node.shape) {
            h = h.max(code.total_h);
        } else if !is_pseudostate && !title.is_empty() {
            h = h.max(title.split('\n').count() as f64 * 20. + 28.);
        }
        if is_class_shape(&node.shape) {
            h = h.max(class_header_height(node));
        }
        if node.container && !is_record_shape(&node.shape) {
            h = h.max(header_height(node) + 24.);
        }
        if is_record_shape(&node.shape) {
            let mut slot_bottom = 0f64;
            for port in node.ports.values() {
                if let PortConstraint::FixedPos { offset_grid, .. } = port.constraint {
                    slot_bottom = slot_bottom.max(
                        record_slot_offset(node, offset_grid, o.grid)
                            + 16.
                            + (port.label.split('\n').count() - 1) as f64 * 18.,
                    );
                }
            }
            h = h.max(slot_bottom);
            if !extra_fields.is_empty() || !extra_methods.is_empty() {
                let mut extra_y = if slot_bottom > 0. {
                    slot_bottom - 4.
                } else {
                    class_header_height(node) + 6.
                };
                extra_y += extra_fields.len() as f64 * 18.;
                if !extra_methods.is_empty() && (slot_bottom > 0. || !extra_fields.is_empty()) {
                    extra_y += 8.;
                }
                extra_y += extra_methods.len() as f64 * 18.;
                h = h.max(extra_y + 8.);
            }
        }
        // Sloping sides must contain the entire text rectangle, not just its
        // center line. Keep room for ascenders/descenders at both title ends.
        if matches!(node.shape.as_str(), "diamond" | "decision") {
            let multiline = title.contains('\n');
            w *= if multiline { 1.8 } else { 1.5 };
            h = h.max(80.).max(crate::labels::text_height(&title) * 3.);
        }
        // Simulation nodes reserve a readable occupancy strip. An explicit
        // size lock below still wins; the viewer only paints status ink that fits.
        h = if !is_record_shape(&node.shape) && node.annotations.iter().any(|a| a.name == "sim") {
            h.max(title.lines().count() as f64 * 20. + 56.).max(
                if matches!(node.shape.as_str(), "diamond" | "decision") {
                    96.
                } else {
                    80.
                },
            )
        } else {
            h
        };
        // Only apply explicitly declared fixed-side port sizing before placement;
        // Free-side port growth runs after Stage 1A positions settle.
        for side in [Side::N, Side::E, Side::S, Side::W] {
            let horiz = matches!(side, Side::N | Side::S);
            if (horiz && locks.w_locked[i]) || (!horiz && locks.h_locked[i]) {
                continue;
            }
            let mut min = 0f64;
            let mut named_ratios: Vec<(f64, f64)> = Vec::new();
            let mut fixed_count = 0usize;
            let mut pitch = 0_f64;
            let mut spare_count = 0_usize;
            for p in node.ports.values() {
                let spare = room_for_names
                    && p.explicit
                    && !p.label.is_empty()
                    && p.constraint.side().unwrap_or(Side::E) == side
                    && !matches!(
                        p.constraint,
                        PortConstraint::FixedRatio { .. } | PortConstraint::FixedPos { .. }
                    )
                    && !scene.edges.iter().any(|e| uses_port(e, &node.id, &p.id));
                if spare || p.constraint.side() == Some(side) {
                    if !(is_record_shape(&node.shape)
                        && matches!(p.constraint, PortConstraint::FixedPos { .. }))
                    {
                        fixed_count += 1;
                    }
                    if spare {
                        let span = if horiz {
                            crate::labels::text_width(&p.label)
                        } else {
                            crate::labels::text_height(&p.label)
                        };
                        spare_count += 1;
                        pitch = pitch.max(span + 6.);
                    }
                    match p.constraint {
                        PortConstraint::FixedPos { offset_grid, .. } => {
                            let pos = if !horiz && is_record_shape(&node.shape) {
                                record_slot_offset(node, offset_grid, o.grid)
                            } else {
                                offset_grid * o.grid
                            };
                            let trail = if !horiz && is_record_shape(&node.shape) {
                                16.
                            } else {
                                o.corner
                            };
                            min = min.max(pos + trail);
                        }
                        PortConstraint::FixedRatio { ratio, .. } => {
                            if ratio <= 0. || ratio >= 1. {
                                return Err(Error::Layout(
                                    "ratio ports must lie strictly inside a side".into(),
                                ));
                            }
                            min = min.max(o.corner / ratio.min(1. - ratio));
                            if !p.label.trim().is_empty() {
                                let span = if horiz {
                                    crate::labels::text_width(&p.label) + 20.
                                } else {
                                    crate::labels::text_height(&p.label) + 20.
                                };
                                named_ratios.push((ratio, span));
                            }
                        }
                        _ => {}
                    }
                }
            }
            for ep in &anonymous[i] {
                if ep.constraint.side() == Some(side) {
                    fixed_count += 1;
                    match ep.constraint {
                        PortConstraint::FixedPos { offset_grid, .. } => {
                            let pos = if !horiz && is_record_shape(&node.shape) {
                                record_slot_offset(node, offset_grid, o.grid)
                            } else {
                                offset_grid * o.grid
                            };
                            min = min.max(pos + o.corner);
                        }
                        PortConstraint::FixedRatio { ratio, .. } => {
                            if ratio <= 0. || ratio >= 1. {
                                return Err(Error::Layout(
                                    "ratio ports must lie strictly inside a side".into(),
                                ));
                            }
                            min = min.max(o.corner / ratio.min(1. - ratio));
                        }
                        _ => {}
                    }
                }
            }
            if fixed_count > 0 {
                min = min
                    .max((fixed_count.saturating_sub(1)) as f64 * o.port_spacing + 2. * o.corner);
            }
            if named_ratios.len() >= 3 {
                named_ratios.stable_sort_by(|a, b| a.0.total_cmp(&b.0));
                for pair in named_ratios.windows(2) {
                    let diff = pair[1].0 - pair[0].0;
                    if diff > 1e-6 {
                        min = min.max(pair[0].1.max(pair[1].1) / diff);
                    }
                }
            }
            if spare_count != 0 && fixed_count > 1 {
                // Only the unconnected ports need a full caption pitch.
                // Preserve the usual spacing for the rest of a large fan.
                let named = spare_count.min(fixed_count - 1);
                min = min
                    .max(named as f64 * pitch + (fixed_count + 1 - named) as f64 * o.port_spacing);
            }
            if horiz {
                w = w.max(min);
            } else {
                h = h.max(min);
            }
        }
        if let Some(lw) = locks.locked_sizes[i].0 {
            w = lw;
        }
        if let Some(lh) = locks.locked_sizes[i].1 {
            h = lh;
        }
        if crate::shapes::circular(&node.shape) {
            // With a single dimension locked the second dimension follows it.
            if locks.w_locked[i] && !locks.h_locked[i] {
                h = w;
            } else if locks.h_locked[i] && !locks.w_locked[i] {
                w = h;
            }
            w = circle_diameter(node, w, h, locks.w_locked[i], locks.h_locked[i])?;
            h = w;
        }
        if !w.is_finite() || !h.is_finite() {
            return Err(Error::Layout("non-finite port perimeter dimensions".into()));
        }
        sizes.push(Point::new(w, h));
    }
    Ok(sizes)
}

fn candidate_compatible_with_relations(scene: &SceneGraph, plan: &TopologyPlan) -> bool {
    for rel in &scene.relations {
        let ids: Vec<usize> = rel
            .members
            .iter()
            .filter_map(|id| scene.index(id))
            .collect();
        if ids.len() < 2 {
            continue;
        }
        let first_fold = plan.fold_row[ids[0]];
        if ids.iter().any(|&id| plan.fold_row[id] != first_fold) {
            return false;
        }
        if plan.axis == FlowAxis::QuadrantCross {
            return false;
        }
        if rel.distribute {
            let first_rank = plan.ranks[ids[0]];
            let same_rank = ids.iter().all(|&id| plan.ranks[id] == first_rank);
            if rel.axis == Axis::Row && plan.axis == FlowAxis::TopToBottom && !same_rank {
                return false;
            }
            if rel.axis == Axis::Col && plan.axis == FlowAxis::LeftToRight && !same_rank {
                return false;
            }
        } else {
            let first_rank = plan.ranks[ids[0]];
            let same_rank = ids.iter().all(|&id| plan.ranks[id] == first_rank);
            let mut distinct_ranks: Vec<i32> = ids.iter().map(|&id| plan.ranks[id]).collect();
            distinct_ranks.stable_sort_by(Ord::cmp);
            distinct_ranks.dedup();
            let all_distinct = distinct_ranks.len() == ids.len();
            match (rel.axis, plan.axis) {
                (Axis::Row, FlowAxis::TopToBottom) if !same_rank => return false,
                (Axis::Row, FlowAxis::LeftToRight) if !all_distinct => return false,
                (Axis::Col, FlowAxis::LeftToRight) if !same_rank => return false,
                (Axis::Col, FlowAxis::TopToBottom) if !all_distinct => return false,
                _ => {}
            }
        }
    }
    true
}

fn effective_ep_side(scene: &SceneGraph, ep: &Endpoint, node_idx: usize) -> Option<Side> {
    ep.constraint.side().or_else(|| {
        ep.port
            .as_deref()
            .and_then(|p| scene.nodes[node_idx].ports.get(p))
            .and_then(|p| p.constraint.side())
    })
}

pub(crate) fn is_wrong_way_side(self_r: Rect, peer_r: Rect, side: Side) -> bool {
    match side {
        Side::E => peer_r.right() < self_r.left() - 8.0,
        Side::W => peer_r.left() > self_r.right() + 8.0,
        Side::S => peer_r.bottom() < self_r.top() - 8.0,
        Side::N => peer_r.top() > self_r.bottom() + 8.0,
    }
}

fn guide_corridor_gaps(plan: &TopologyPlan, members: &[usize], step: f64) -> Vec<f64> {
    let mut gaps = vec![0.; members.len().saturating_sub(1)];
    if plan.edge_guides.is_empty() || members.len() < 2 {
        return gaps;
    }
    for k in 1..members.len() {
        let (u, v) = (members[k - 1], members[k]);
        let rank = plan.ranks[u];
        if plan.ranks[v] != rank {
            continue;
        }
        let lo = plan.order[u].min(plan.order[v]) as f64;
        let hi = plan.order[u].max(plan.order[v]) as f64;
        // Each long edge leaves one guide per intermediate rank. Query
        // the open interval instead of rescanning all paths at each gap.
        let first = plan
            .edge_guides
            .partition_point(|g| g.rank < rank || (g.rank == rank && g.position <= lo + 1e-6));
        let end = plan
            .edge_guides
            .partition_point(|g| g.rank < rank || (g.rank == rank && g.position < hi - 1e-6));
        gaps[k - 1] = end.saturating_sub(first) as f64 * step;
    }
    gaps
}

#[allow(clippy::needless_range_loop)]
fn build_plan_rects(
    scene: &SceneGraph,
    corridors: &Corridors,
    base_sizes: &[Point],
    plan: &TopologyPlan,
    o: &LayoutOptions,
    spacing: f64,
) -> Vec<Rect> {
    let n = scene.nodes.len();
    let mut rects: Vec<Rect> = base_sizes
        .iter()
        .map(|s| Rect::new(0., 0., s.x, s.y))
        .collect();
    if n == 0 {
        return rects;
    }
    let min_gap = (2. * o.stub + 2. * o.margin).max(56.) * spacing;
    let cross_gap = 48. * spacing;
    match plan.axis {
        FlowAxis::QuadrantCross => {
            let mut cols: Vec<i32> = plan.ranks.clone();
            cols.stable_sort_by(Ord::cmp);
            cols.dedup();
            let mut rows: Vec<i32> = plan.order.clone();
            rows.stable_sort_by(Ord::cmp);
            rows.dedup();
            let mut col_w = vec![0f64; cols.len()];
            let mut row_h = vec![0f64; rows.len()];
            for i in 0..n {
                let ci = cols.binary_search(&plan.ranks[i]).unwrap();
                let ri = rows.binary_search(&plan.order[i]).unwrap();
                col_w[ci] = col_w[ci].max(rects[i].w);
                row_h[ri] = row_h[ri].max(rects[i].h + top_extra(&scene.nodes[i]));
            }
            let gap = min_gap.max(72. * spacing);
            let mut col_x = vec![0f64; cols.len()];
            let mut cur_x = 0.;
            for c in 0..cols.len() {
                col_x[c] = cur_x + col_w[c] * 0.5;
                cur_x += col_w[c] + gap;
            }
            let mid_x = if let (Some(&f), Some(&l)) = (col_x.first(), col_x.last()) {
                (f + l) * 0.5
            } else {
                0.
            };
            for x in &mut col_x {
                *x -= mid_x;
            }
            let mut row_y = vec![0f64; rows.len()];
            let mut cur_y = 0.;
            for r in 0..rows.len() {
                row_y[r] = cur_y + row_h[r] * 0.5;
                cur_y += row_h[r] + gap;
            }
            let mid_y = if let (Some(&f), Some(&l)) = (row_y.first(), row_y.last()) {
                (f + l) * 0.5
            } else {
                0.
            };
            for y in &mut row_y {
                *y -= mid_y;
            }
            let mut cell_counts: OrderedMap<(usize, usize), usize> = OrderedMap::new();
            for i in 0..n {
                let ci = cols.binary_search(&plan.ranks[i]).unwrap();
                let ri = rows.binary_search(&plan.order[i]).unwrap();
                let slot = cell_counts.entry((ci, ri)).or_insert(0);
                rects[i].x = col_x[ci];
                rects[i].y = row_y[ri] + *slot as f64 * (rects[i].h + cross_gap);
                *slot += 1;
            }
        }
        FlowAxis::LeftToRight => {
            // Gather rows once, preserving explicit fold numbers even
            // when they are sparse. Equal ranks share a visual column.
            let mut ordered: Vec<usize> = (0..n).collect();
            ordered.stable_sort_by_key(|&i| (plan.fold_row[i], plan.ranks[i]));
            let mut folds: Vec<_> = ordered
                .chunk_by_mut(|&a, &b| plan.fold_row[a] == plan.fold_row[b])
                .collect();
            let single_fold = folds.len() <= 1;
            let overlap = single_fold
                || folds
                    .windows(2)
                    .any(|r| plan.ranks[r[1][0]] <= plan.ranks[*r[0].last().unwrap()]);
            let mut row = vec![0; n];
            let mut col_idx = plan.ranks.clone();
            for (ri, group) in folds.iter_mut().enumerate() {
                if !overlap && plan.fold_row[group[0]] % 2 == 1 {
                    group.reverse();
                }
                let mut column = 0;
                for (j, &i) in group.iter().enumerate() {
                    row[i] = ri;
                    if !overlap {
                        if j > 0 && plan.ranks[i] != plan.ranks[group[j - 1]] {
                            column += 1;
                        }
                        col_idx[i] = column;
                    }
                }
            }
            let mut cols: Vec<i32> = col_idx.clone();
            cols.stable_sort_by(Ord::cmp);
            cols.dedup();
            let mut col_w = vec![0f64; cols.len()];
            for i in 0..n {
                let ci = cols.binary_search(&col_idx[i]).unwrap();
                col_w[ci] = col_w[ci].max(rects[i].w);
            }
            let row_cross_gap = if single_fold {
                cross_gap.max(56. * spacing)
            } else {
                cross_gap
            };
            let named_port_corridors = corridors.has_named;
            let has_labeled_parallel = corridors.has_parallel;
            let column: Vec<_> = col_idx
                .iter()
                .map(|c| cols.binary_search(c).unwrap())
                .collect();
            // Count also the long links spanning multiple gutters. Every
            // adjacent hop is already included in this prefix sum.
            let mut loads = vec![0_isize; cols.len()];
            for link in &corridors.links {
                let (a, b) = (link.a, link.b);
                if row[a] == row[b] {
                    let (ca, cb) = (column[a], column[b]);
                    loads[ca.min(cb)] += 1;
                    loads[ca.max(cb)] -= 1;
                }
            }
            for i in 1..loads.len() {
                loads[i] += loads[i - 1];
            }
            let has_dense_corridor = loads.iter().any(|&count| count >= 6);
            // A one-row flow needs a clear run on both sides of every numbered
            // badge. A fixed center pitch can put it flush against a wide node.
            let flow_row = single_fold && n == cols.len() && !scene.flows.is_empty();
            let is_default_lr = single_fold
                && !flow_row
                && plan.search_states == 0
                && plan.side_hints.is_empty()
                && plan.edge_guides.is_empty()
                && !named_port_corridors
                && !has_labeled_parallel
                && !has_dense_corridor;
            if is_default_lr {
                let mut rows = OrderedMap::new();
                for i in 0..n {
                    let row = rows.entry(plan.ranks[i]).or_insert(0);
                    rects[i].x = plan.ranks[i] as f64 * 240. * spacing;
                    rects[i].y = *row as f64 * 112. * spacing;
                    *row += 1;
                }
                return rects;
            }
            let mut gap_after = vec![min_gap.max(72. * spacing); cols.len().saturating_sub(1)];
            if !single_fold
                || flow_row
                || spacing > 1.
                || named_port_corridors
                || has_labeled_parallel
                || has_dense_corridor
            {
                for (c, g) in gap_after.iter_mut().enumerate() {
                    if loads[c] >= 6 {
                        *g = g.max(
                            ((loads[c] + 2) as f64 * o.lane_spacing.max(13.)).min(240.) * spacing,
                        );
                    }
                }
                for link in &corridors.links {
                    let (a, b) = (link.a, link.b);
                    let (ca, cb) = (column[a], column[b]);
                    if row[a] != row[b] || ca == cb {
                        continue;
                    }
                    let (lo, hi) = (ca.min(cb), ca.max(cb));
                    let span = (hi - lo) as f64;
                    if link.labeled {
                        let diamond =
                            matches!(scene.nodes[a].shape.as_str(), "diamond" | "decision")
                                || matches!(scene.nodes[b].shape.as_str(), "diamond" | "decision");
                        let extra = if diamond { 32. } else { 0. };
                        let lw = link.size.x + 2. * o.stub + 2. * o.margin + extra;
                        let narrow = diamond && !corridors.parallel(a, b);
                        for c in lo..hi {
                            let cap = if narrow && loads[c] <= 2 { 144. } else { 180. };
                            let width = if flow_row { lw } else { lw.min(cap) };
                            gap_after[c] = gap_after[c].max((width / span).max(min_gap) * spacing);
                        }
                    }
                    if corridors.named_pair(a, b) {
                        let lanes = loads[lo..hi].iter().copied().max().unwrap_or(1) as usize;
                        let corridor_w = link.named_width(lanes, o) / span;
                        for g in &mut gap_after[lo..hi] {
                            *g = g.max(corridor_w * spacing);
                        }
                    }
                    if hi == lo + 1 {
                        let (left, right) = if ca < cb { (a, b) } else { (b, a) };
                        if let Some(width) = corridors.slot_width(a, b) {
                            gap_after[lo] = gap_after[lo].max(width * spacing);
                        }
                        if link.bundle_start
                            && let Some(width) =
                                corridors.parallel_width(scene, &rects, left, right, o)
                        {
                            gap_after[lo] = gap_after[lo].max(width.max(min_gap) * spacing);
                        }
                    }
                }
            }
            let mut col_x = vec![0f64; cols.len()];
            for c in 1..cols.len() {
                let min_step = (col_w[c - 1] + col_w[c]) * 0.5 + gap_after[c - 1];
                let step = if single_fold {
                    (240. * spacing).max(min_step)
                } else {
                    min_step
                };
                col_x[c] = col_x[c - 1] + step;
            }
            // Reserve clearance for transitions between neighboring
            // folds. Each destination only needs to inspect its own
            // incoming spans when advancing the row skyline.
            let mut spans = vec![Vec::new(); n];
            let mut parallel = vec![false; folds.len()];
            let mut caption = vec![false; folds.len()];
            let mut pairs = OrderedSet::new();
            if !single_fold {
                for link in &corridors.links {
                    let (a, b) = (link.a, link.b);
                    if row[a].abs_diff(row[b]) != 1 {
                        continue;
                    }
                    let lower = if row[a] > row[b] { a } else { b };
                    let fi = row[lower];
                    parallel[fi] |= !pairs.insert((a.min(b), a.max(b)));
                    caption[fi] |= link.labeled;
                    let (ca, cb) = (column[a], column[b]);
                    spans[lower].push((ca.min(cb), ca.max(cb)));
                }
            }
            // Each one-elbow branch uses space in two columns. Reserve
            // its horizontal run in the column of the split or merge too,
            // even when the following row has only one node.
            let mut wings = vec![Vec::new(); n];
            for (e, hint) in scene.edges.iter().zip(&plan.side_hints) {
                let (anchor, arm) = match hint {
                    Some((Side::S, Side::W | Side::E)) => (&e.source, &e.target),
                    Some((Side::E | Side::W, Side::S)) => (&e.target, &e.source),
                    _ => continue,
                };
                if let (Some(a), Some(b)) = (scene.index(&anchor.node), scene.index(&arm.node))
                    && plan.fold_row[a] == plan.fold_row[b]
                {
                    wings[b].push(column[a]);
                }
            }
            let mut fold_cursor_y = 0f64;
            let mut prev_fold_center_y = 0f64;
            let mut col_bottom = vec![f64::NEG_INFINITY; cols.len()];
            for (fi, fold) in folds.into_iter().enumerate() {
                let mut col_max_half_up = 0f64;
                let mut col_max_half_down = 0f64;
                let mut fold_rel_y = Vec::new();
                // Within this fold, visit each occupied cell in visual
                // order and its members in the same stable stacking order.
                fold.stable_sort_by_key(|&i| (col_idx[i], plan.order[i], i));
                let cells = || fold.chunk_by(|&i, &j| col_idx[i] == col_idx[j]);
                let max_single_half_h = cells()
                    .filter(|m| m.len() == 1)
                    .map(|m| (rects[m[0]].h + top_extra(&scene.nodes[m[0]])) * 0.5)
                    .reduce(f64::max);
                for members in cells() {
                    let extra_gaps = guide_corridor_gaps(plan, members, 24. * spacing);
                    if let Some(max_single_half_h) = max_single_half_h
                        && members.len() == 2
                        && !wings[members[1]].is_empty()
                    {
                        let i0 = members[0];
                        let i1 = members[1];
                        let extra0 = top_extra(&scene.nodes[i0]);
                        let extra1 = top_extra(&scene.nodes[i1]);
                        let h0_half = rects[i0].h * 0.5;
                        let h1_half = rects[i1].h * 0.5;
                        let y0 = 0.0;
                        let guide_pad = extra_gaps.first().copied().unwrap_or(0.);
                        let wing_y = max_single_half_h + o.stub + h0_half.max(h1_half) + 20.;
                        let stack_y = y0 + h0_half + row_cross_gap + guide_pad + extra1 + h1_half;
                        let y1 = wing_y.max(stack_y);
                        col_max_half_up = col_max_half_up.max(-(y0 - extra0 - h0_half));
                        col_max_half_down = col_max_half_down.max(y1 + h1_half);
                        fold_rel_y.push((i0, y0));
                        fold_rel_y.push((i1, y1));
                    } else {
                        let total: f64 = members
                            .iter()
                            .map(|&i| top_extra(&scene.nodes[i]) + rects[i].h)
                            .sum::<f64>()
                            + (members.len().saturating_sub(1)) as f64 * row_cross_gap
                            + extra_gaps.iter().sum::<f64>();
                        let mut cursor = -total * 0.5;
                        for (idx, &i) in members.iter().enumerate() {
                            let extra = top_extra(&scene.nodes[i]);
                            let y = cursor + extra + rects[i].h * 0.5;
                            col_max_half_up = col_max_half_up.max(-(y - extra - rects[i].h * 0.5));
                            col_max_half_down = col_max_half_down.max(y + rects[i].h * 0.5);
                            fold_rel_y.push((i, y));
                            let guide_pad = extra_gaps.get(idx).copied().unwrap_or(0.);
                            cursor += extra + rects[i].h + row_cross_gap + guide_pad;
                        }
                    }
                }
                let mut row_center_y = 0f64;
                if fi > 0 {
                    let has_cross_fold_caption = caption[fi];
                    let has_cross_fold_parallel = parallel[fi];
                    let fold_gap = if has_cross_fold_parallel {
                        let extra_caption_gap = if has_cross_fold_caption { 28. } else { 0. };
                        (2. * o.stub + 2. * o.margin + 48.).max(96.) + extra_caption_gap
                    } else if has_cross_fold_caption {
                        2. * o.stub + 2. * o.margin + 24.
                    } else {
                        2. * o.stub + 2. * o.margin + 8.
                    };
                    if has_cross_fold_parallel {
                        row_center_y = fold_cursor_y + col_max_half_up + fold_gap * spacing;
                    } else {
                        let mut skyline_y = f64::NEG_INFINITY;
                        for &(i, ry) in &fold_rel_y {
                            let ci = cols.binary_search(&col_idx[i]).unwrap();
                            let rel_top = ry - top_extra(&scene.nodes[i]) - rects[i].h * 0.5;
                            if col_bottom[ci].is_finite() {
                                skyline_y =
                                    skyline_y.max(col_bottom[ci] + fold_gap * spacing - rel_top);
                            }
                            for &(c_lo, c_hi) in &spans[i] {
                                for &cb in &col_bottom[c_lo..=c_hi] {
                                    if cb.is_finite() {
                                        skyline_y =
                                            skyline_y.max(cb + fold_gap * spacing - rel_top);
                                    }
                                }
                            }
                        }
                        row_center_y = if skyline_y.is_finite() {
                            skyline_y.max(prev_fold_center_y + o.stub)
                        } else {
                            fold_cursor_y + col_max_half_up + fold_gap * spacing
                        };
                    }
                }
                for (i, ry) in fold_rel_y {
                    let ci = cols.binary_search(&col_idx[i]).unwrap();
                    rects[i].x = col_x[ci];
                    rects[i].y = row_center_y + ry;
                    col_bottom[ci] = col_bottom[ci].max(rects[i].bottom());
                    for &col in &wings[i] {
                        // The next row adds clearance for two stubs, but
                        // there is no terminal at the return elbow itself.
                        col_bottom[col] = col_bottom[col].max(rects[i].y - 2. * o.stub * spacing);
                    }
                }
                prev_fold_center_y = row_center_y;
                fold_cursor_y = fold_cursor_y.max(row_center_y + col_max_half_down);
            }
        }
        FlowAxis::TopToBottom => {
            let mut rows: Vec<i32> = plan.ranks.clone();
            rows.stable_sort_by(Ord::cmp);
            rows.dedup();
            let mut row_h = vec![0f64; rows.len()];
            for i in 0..n {
                let ri = rows.binary_search(&plan.ranks[i]).unwrap();
                row_h[ri] = row_h[ri].max(rects[i].h + top_extra(&scene.nodes[i]));
            }
            let mut gap_after = vec![min_gap.max(64. * spacing); rows.len().saturating_sub(1)];
            for link in &corridors.links {
                let (a, b) = (link.a, link.b);
                if plan.ranks[a] == plan.ranks[b] {
                    continue;
                }
                let ra = rows.binary_search(&plan.ranks[a]).unwrap();
                let rb = rows.binary_search(&plan.ranks[b]).unwrap();
                let (lo, hi) = (ra.min(rb), ra.max(rb));
                if link.labeled {
                    let lh =
                        (link.size.y + 2. * o.stub - 4.).max(2. * o.stub + 2. * o.margin + 24.);
                    let per_hop = lh.max(min_gap) * spacing;
                    for g in &mut gap_after[lo..hi] {
                        *g = g.max(per_hop);
                    }
                }
            }
            let mut row_y = vec![0f64; rows.len()];
            let mut cur_y = 0.;
            for r in 0..rows.len() {
                row_y[r] = cur_y + row_h[r] * 0.5;
                if r < gap_after.len() {
                    cur_y += row_h[r] + gap_after[r];
                }
            }
            let mut by_row = vec![Vec::new(); rows.len()];
            for i in 0..n {
                let ri = rows.binary_search(&plan.ranks[i]).unwrap();
                by_row[ri].push(i);
            }
            for (ri, mut members) in by_row.into_iter().enumerate() {
                members.stable_sort_by_key(|&i| (plan.order[i], i));
                let x_gap = 48. * spacing;
                let extra_gaps = guide_corridor_gaps(plan, &members, 24. * spacing);
                let total: f64 = members.iter().map(|&i| rects[i].w).sum::<f64>()
                    + (members.len().saturating_sub(1)) as f64 * x_gap
                    + extra_gaps.iter().sum::<f64>();
                let mut cursor = -total * 0.5;
                for (idx, i) in members.into_iter().enumerate() {
                    rects[i].x = cursor + rects[i].w * 0.5;
                    rects[i].y = row_y[ri] + top_extra(&scene.nodes[i]) * 0.5;
                    let guide_pad = extra_gaps.get(idx).copied().unwrap_or(0.);
                    cursor += rects[i].w + x_gap + guide_pad;
                }
            }
        }
    }
    rects
}

#[allow(clippy::too_many_arguments)]
fn seg_query_range(
    seg: &[f64],
    cap: usize,
    node: usize,
    nl: usize,
    nr: usize,
    ql: usize,
    qr: usize,
    min_right: f64,
    out: &mut Vec<usize>,
) {
    if ql >= nr || qr <= nl || seg[node] < min_right - 1e-6 {
        return;
    }
    if node >= cap {
        let idx = node - cap;
        if idx >= ql && idx < qr {
            out.push(idx);
        }
        return;
    }
    let mid = (nl + nr) / 2;
    seg_query_range(seg, cap, 2 * node, nl, mid, ql, qr, min_right, out);
    seg_query_range(seg, cap, 2 * node + 1, mid, nr, ql, qr, min_right, out);
}

fn seg_update(seg: &mut [f64], cap: usize, pos: usize, val: f64) {
    let mut i = cap + pos;
    seg[i] = val;
    while i > 1 {
        i >>= 1;
        seg[i] = seg[2 * i].max(seg[2 * i + 1]);
    }
}

fn scanline_overlapping_pairs(rects: &[Rect], nodes: &[usize]) -> Vec<(usize, usize)> {
    let m = nodes.len();
    if m < 2 {
        return Vec::new();
    }
    let mut x_order: Vec<usize> = nodes.to_vec();
    x_order.stable_sort_by(|&a, &b| rects[a].left().total_cmp(&rects[b].left()).then(a.cmp(&b)));
    let eff_left: Vec<f64> = x_order.iter().map(|&i| rects[i].left()).collect();
    let eff_right: Vec<f64> = x_order.iter().map(|&i| rects[i].right()).collect();
    #[derive(Clone, Copy)]
    struct SweepEvent {
        y: f64,
        is_open: bool,
        rank: usize,
    }
    let mut events = Vec::with_capacity(2 * m);
    for (rank, &i) in x_order.iter().enumerate() {
        events.push(SweepEvent {
            y: rects[i].top(),
            is_open: true,
            rank,
        });
        events.push(SweepEvent {
            y: rects[i].bottom(),
            is_open: false,
            rank,
        });
    }
    events.stable_sort_by(|a, b| {
        a.y.total_cmp(&b.y)
            .then_with(|| a.is_open.cmp(&b.is_open))
            .then_with(|| a.rank.cmp(&b.rank))
    });
    let cap = m.next_power_of_two();
    let mut seg = vec![f64::NEG_INFINITY; 2 * cap];
    let mut hits = Vec::new();
    let mut pairs = Vec::new();
    for ev in events {
        if ev.is_open {
            hits.clear();
            let l = eff_left[ev.rank];
            let r = eff_right[ev.rank];
            if ev.rank > 0 {
                seg_query_range(&seg, cap, 1, 0, cap, 0, ev.rank, l, &mut hits);
            }
            let end_rank = eff_left.partition_point(|&v| v < r - 1e-6);
            if ev.rank + 1 < end_rank {
                seg_query_range(&seg, cap, 1, 0, cap, ev.rank + 1, end_rank, l, &mut hits);
            }
            let a = x_order[ev.rank];
            for &other_rank in &hits {
                let b = x_order[other_rank];
                if rects[a].intersects(rects[b]) {
                    pairs.push((a.min(b), a.max(b)));
                }
            }
            seg_update(&mut seg, cap, ev.rank, r);
        } else {
            seg_update(&mut seg, cap, ev.rank, f64::NEG_INFINITY);
        }
    }
    pairs.stable_sort_by(Ord::cmp);
    pairs.dedup();
    pairs
}

struct Stage1bEnv<'a> {
    corridors: &'a Corridors<'a>,
    scene: &'a SceneGraph,
    o: &'a LayoutOptions,
    spacing: f64,
    requests: &'a [PortRequest],
    plan_hints: &'a [Option<(Side, Side)>],
    pins: &'a [(Option<f64>, Option<f64>)],
    relatives: &'a [(Option<RelativePin>, Option<RelativePin>)],
    w_locked: &'a [bool],
    h_locked: &'a [bool],
    previous: Option<&'a Layout>,
    stub_sides: &'a [[bool; 4]],
    ancestry: &'a [OrderedSet<String>],
    postorder: &'a [usize],
}

fn endpoint_axis_expr(
    env: &Stage1bEnv,
    node_idx: usize,
    side: Side,
    spec: &PortConstraint,
    var: AxisVar,
    rects: &[Rect],
    is_x: bool,
) -> (Vec<(usize, f64)>, f64) {
    let r = rects[node_idx];
    let dim = if is_x { r.w } else { r.h };
    let primary =
        (is_x && matches!(side, Side::E | Side::W)) || (!is_x && matches!(side, Side::N | Side::S));
    if primary {
        let is_max = (is_x && side == Side::E) || (!is_x && side == Side::S);
        return if is_max {
            var.max_edge_terms(dim * 0.5)
        } else {
            var.min_edge_terms(dim * 0.5)
        };
    }
    match *spec {
        PortConstraint::FixedPos {
            side: cs,
            offset_grid,
        } if cs == side => {
            // The row index on an east or west face starts below the
            // class header. Project the same point that assign_ports paints.
            let offset = if is_x {
                offset_grid * env.o.grid
            } else {
                record_slot_offset(&env.scene.nodes[node_idx], offset_grid, env.o.grid)
            };
            match var {
                AxisVar::Leaf(v) => (vec![(v, 1.)], -dim * 0.5 + offset),
                AxisVar::Walls { lo, .. } => (vec![(lo, 1.)], offset),
            }
        }
        PortConstraint::FixedRatio { side: cs, ratio } if cs == side => match var {
            AxisVar::Leaf(v) => (vec![(v, 1.)], (ratio - 0.5) * dim),
            AxisVar::Walls { lo, hi } => (vec![(lo, 1. - ratio), (hi, ratio)], 0.),
        },
        _ => (var.center_terms(), 0.),
    }
}

#[allow(clippy::needless_range_loop)]
fn solve_stage1b(
    env: &Stage1bEnv,
    rects: &mut [Rect],
    min_spans: &[(f64, f64)],
    free_gap: f64,
) -> Result<(), Error> {
    let n = env.scene.nodes.len();
    if n == 0 {
        return Ok(());
    }
    let mut x_vars = Vec::with_capacity(n);
    let mut y_vars = Vec::with_capacity(n);
    let mut nx = 0usize;
    let mut ny = 0usize;
    for i in 0..n {
        if env.scene.nodes[i].container {
            x_vars.push(AxisVar::Walls { lo: nx, hi: nx + 1 });
            y_vars.push(AxisVar::Walls { lo: ny, hi: ny + 1 });
            nx += 2;
            ny += 2;
        } else {
            x_vars.push(AxisVar::Leaf(nx));
            y_vars.push(AxisVar::Leaf(ny));
            nx += 1;
            ny += 1;
        }
    }

    let mut desired_x = vec![0.; nx];
    let mut desired_y = vec![0.; ny];
    let mut weights_x = vec![0.; nx];
    let mut weights_y = vec![0.; ny];
    let mut linear_x = vec![0.; nx];
    let mut linear_y = vec![0.; ny];
    let mut prev_x = vec![None; nx];
    let mut prev_y = vec![None; ny];
    let mut elastic_x = vec![false; nx];
    let mut elastic_y = vec![false; ny];

    let lambda_wall = env.o.weights.length.max(1.5);
    let mut base_w = vec![0.; n];
    for i in 0..n {
        let deg = env
            .scene
            .edges
            .iter()
            .filter(|e| {
                e.source.node == env.scene.nodes[i].id || e.target.node == env.scene.nodes[i].id
            })
            .count() as f64;
        base_w[i] = if env
            .previous
            .is_some_and(|p| p.nodes.contains_key(&env.scene.nodes[i].id))
        {
            deg.max(1.) * 20.
        } else {
            env.o.weights.source_order.max(0.01)
        };
    }

    for i in 0..n {
        let prior_r = env
            .previous
            .and_then(|p| p.nodes.get(&env.scene.nodes[i].id));
        let abs_px = env.pins[i].0.is_some() && env.relatives[i].0.is_none();
        let abs_py = env.pins[i].1.is_some() && env.relatives[i].1.is_none();
        match x_vars[i] {
            AxisVar::Leaf(vx) => {
                desired_x[vx] = if abs_px {
                    env.pins[i].0.unwrap()
                } else if let Some(old) = prior_r {
                    old.x
                } else {
                    rects[i].x
                };
                weights_x[vx] = if abs_px { env.o.weights.pin } else { base_w[i] };
                prev_x[vx] = prior_r.map(|r| r.x);
            }
            AxisVar::Walls { lo, hi } => {
                let (cx, cw) = if let Some(old) = prior_r {
                    (
                        env.pins[i].0.unwrap_or(old.x),
                        if env.w_locked[i] { rects[i].w } else { old.w },
                    )
                } else {
                    (env.pins[i].0.unwrap_or(rects[i].x), rects[i].w)
                };
                desired_x[lo] = cx - cw * 0.5;
                desired_x[hi] = cx + cw * 0.5;
                prev_x[lo] = prior_r.map(|r| r.left());
                prev_x[hi] = prior_r.map(|r| r.right());
                if env.w_locked[i] && abs_px {
                    weights_x[lo] = env.o.weights.pin;
                    weights_x[hi] = env.o.weights.pin;
                } else if env.w_locked[i] {
                    weights_x[lo] = base_w[i] * 0.5;
                    weights_x[hi] = base_w[i] * 0.5;
                } else {
                    elastic_x[lo] = true;
                    elastic_x[hi] = true;
                    if env.previous.is_some() {
                        weights_x[lo] = 0.5;
                        weights_x[hi] = 0.5;
                    } else {
                        weights_x[lo] = 0.05;
                        weights_x[hi] = 0.05;
                        linear_x[lo] = -lambda_wall;
                        linear_x[hi] = lambda_wall;
                    }
                }
            }
        }
        match y_vars[i] {
            AxisVar::Leaf(vy) => {
                desired_y[vy] = if abs_py {
                    env.pins[i].1.unwrap()
                } else if let Some(old) = prior_r {
                    old.y
                } else {
                    rects[i].y
                };
                weights_y[vy] = if abs_py { env.o.weights.pin } else { base_w[i] };
                prev_y[vy] = prior_r.map(|r| r.y);
            }
            AxisVar::Walls { lo, hi } => {
                let (cy, ch) = if let Some(old) = prior_r {
                    (
                        env.pins[i].1.unwrap_or(old.y),
                        if env.h_locked[i] { rects[i].h } else { old.h },
                    )
                } else {
                    (env.pins[i].1.unwrap_or(rects[i].y), rects[i].h)
                };
                desired_y[lo] = cy - ch * 0.5;
                desired_y[hi] = cy + ch * 0.5;
                prev_y[lo] = prior_r.map(|r| r.top());
                prev_y[hi] = prior_r.map(|r| r.bottom());
                if env.h_locked[i] && abs_py {
                    weights_y[lo] = env.o.weights.pin;
                    weights_y[hi] = env.o.weights.pin;
                } else if env.h_locked[i] {
                    weights_y[lo] = base_w[i] * 0.5;
                    weights_y[hi] = base_w[i] * 0.5;
                } else {
                    elastic_y[lo] = true;
                    elastic_y[hi] = true;
                    if env.previous.is_some() {
                        weights_y[lo] = 0.5;
                        weights_y[hi] = 0.5;
                    } else {
                        weights_y[lo] = 0.05;
                        weights_y[hi] = 0.05;
                        linear_y[lo] = -lambda_wall;
                        linear_y[hi] = lambda_wall;
                    }
                }
            }
        }
    }

    if let Some(prior) = env.previous {
        let mut comp_parent: Vec<usize> = (0..n).collect();
        fn find_c(p: &mut [usize], mut x: usize) -> usize {
            while p[x] != x {
                p[x] = p[p[x]];
                x = p[x];
            }
            x
        }
        fn unite_c(p: &mut [usize], a: usize, b: usize) {
            let ra = find_c(p, a);
            let rb = find_c(p, b);
            if ra != rb {
                p[rb] = ra;
            }
        }
        for e in &env.scene.edges {
            if let (Some(a), Some(b)) = (
                env.scene.index(&e.source.node),
                env.scene.index(&e.target.node),
            ) {
                unite_c(&mut comp_parent, a, b);
            }
        }
        for (i, node) in env.scene.nodes.iter().enumerate() {
            if let Some(p) = node.parent.as_deref().and_then(|id| env.scene.index(id)) {
                unite_c(&mut comp_parent, i, p);
            }
        }
        for rel in &env.scene.relations {
            let ids: Vec<usize> = rel
                .members
                .iter()
                .filter_map(|id| env.scene.index(id))
                .collect();
            for pair in ids.windows(2) {
                unite_c(&mut comp_parent, pair[0], pair[1]);
            }
        }
        for i in 0..n {
            if let Some(rx) = env.relatives[i].0 {
                unite_c(&mut comp_parent, i, rx.target);
            }
            if let Some(ry) = env.relatives[i].1 {
                unite_c(&mut comp_parent, i, ry.target);
            }
        }
        for (a, b) in delaunay_edges(env.scene, prior) {
            if find_c(&mut comp_parent, a) != find_c(&mut comp_parent, b) {
                continue;
            }
            let pa = prior.nodes[&env.scene.nodes[a].id];
            let pb = prior.nodes[&env.scene.nodes[b].id];
            if env.pins[a].0.is_none()
                && env.relatives[a].0.is_none()
                && let AxisVar::Leaf(vx) = x_vars[a]
            {
                desired_x[vx] += (rects[b].x + (pa.x - pb.x) - desired_x[vx]) * 0.05;
            }
            if env.pins[a].1.is_none()
                && env.relatives[a].1.is_none()
                && let AxisVar::Leaf(vy) = y_vars[a]
            {
                desired_y[vy] += (rects[b].y + (pa.y - pb.y) - desired_y[vy]) * 0.05;
            }
        }
    }

    let mut base_cx = Vec::new();
    let mut base_cy = Vec::new();
    for i in 0..n {
        if let AxisVar::Walls { lo, hi } = x_vars[i] {
            if env.w_locked[i] {
                base_cx.push(Constraint {
                    coefficients: vec![(lo, -1.), (hi, 1.)],
                    rhs: rects[i].w,
                    equality: true,
                });
            } else {
                base_cx.push(Constraint::separation(lo, hi, min_spans[i].0));
            }
        }
        if let AxisVar::Walls { lo, hi } = y_vars[i] {
            if env.h_locked[i] {
                base_cy.push(Constraint {
                    coefficients: vec![(lo, -1.), (hi, 1.)],
                    rhs: rects[i].h,
                    equality: true,
                });
            } else {
                base_cy.push(Constraint::separation(lo, hi, min_spans[i].1));
            }
        }
    }

    for i in 0..n {
        if let Some(rel) = env.relatives[i].0 {
            let lhs = x_vars[i].center_terms();
            let (rhs, rhs_c) = x_vars[rel.target].anchor_terms(rel.part, rects[rel.target].w * 0.5);
            if let Some(c) = linear_ge_constraint(&lhs, 0., &rhs, rhs_c + rel.delta, true) {
                base_cx.push(c);
            }
        } else if let Some(x) = env.pins[i].0 {
            match x_vars[i] {
                AxisVar::Leaf(vx) => base_cx.push(Constraint::fixed(vx, x)),
                AxisVar::Walls { lo, hi } => {
                    if env.w_locked[i] {
                        base_cx.push(Constraint::fixed(lo, x - rects[i].w * 0.5));
                        base_cx.push(Constraint::fixed(hi, x + rects[i].w * 0.5));
                    } else {
                        base_cx.push(Constraint {
                            coefficients: vec![(lo, 0.5), (hi, 0.5)],
                            rhs: x,
                            equality: true,
                        });
                    }
                }
            }
        }

        if let Some(rel) = env.relatives[i].1 {
            let lhs = y_vars[i].center_terms();
            let (rhs, rhs_c) = y_vars[rel.target].anchor_terms(rel.part, rects[rel.target].h * 0.5);
            if let Some(c) = linear_ge_constraint(&lhs, 0., &rhs, rhs_c + rel.delta, true) {
                base_cy.push(c);
            }
        } else if let Some(y) = env.pins[i].1 {
            match y_vars[i] {
                AxisVar::Leaf(vy) => base_cy.push(Constraint::fixed(vy, y)),
                AxisVar::Walls { lo, hi } => {
                    if env.h_locked[i] {
                        base_cy.push(Constraint::fixed(lo, y - rects[i].h * 0.5));
                        base_cy.push(Constraint::fixed(hi, y + rects[i].h * 0.5));
                    } else {
                        base_cy.push(Constraint {
                            coefficients: vec![(lo, 0.5), (hi, 0.5)],
                            rhs: y,
                            equality: true,
                        });
                    }
                }
            }
        }
    }

    for rel in &env.scene.relations {
        let ids: Vec<_> = rel
            .members
            .iter()
            .filter_map(|id| env.scene.index(id))
            .collect();
        if rel.distribute {
            let (cs, vars, is_x) = if rel.axis == Axis::Row {
                (&mut base_cx, &x_vars, true)
            } else {
                (&mut base_cy, &y_vars, false)
            };
            if let Some(gap) = rel.gap_grid {
                for pair in ids.windows(2) {
                    let (a, b) = (pair[0], pair[1]);
                    let ha = if is_x {
                        rects[a].w * 0.5
                    } else {
                        rects[a].h * 0.5
                    };
                    let hb = if is_x {
                        rects[b].w * 0.5
                    } else {
                        rects[b].h * 0.5
                    };
                    let (lhs, lc) = vars[b].min_edge_terms(hb);
                    let (rhs, rc) = vars[a].max_edge_terms(ha);
                    if let Some(c) =
                        linear_ge_constraint(&lhs, lc, &rhs, rc + gap * env.o.grid, true)
                    {
                        cs.push(c);
                    }
                }
            } else {
                for p in ids.windows(3) {
                    let mut coeffs: Vec<(usize, f64)> = Vec::new();
                    for (t, w) in [
                        (vars[p[0]].center_terms(), 1.),
                        (vars[p[1]].center_terms(), -2.),
                        (vars[p[2]].center_terms(), 1.),
                    ] {
                        for (idx, a) in t {
                            if let Some(entry) = coeffs.iter_mut().find(|e| e.0 == idx) {
                                entry.1 += w * a;
                            } else {
                                coeffs.push((idx, w * a));
                            }
                        }
                    }
                    coeffs.retain(|(_, c)| c.abs() > 1e-12);
                    if !coeffs.is_empty() {
                        cs.push(Constraint {
                            coefficients: coeffs,
                            rhs: 0.,
                            equality: true,
                        });
                    }
                }
            }
        } else {
            let (cs, vars) = if rel.axis == Axis::Row {
                (&mut base_cy, &y_vars)
            } else {
                (&mut base_cx, &x_vars)
            };
            for pair in ids.windows(2) {
                let lhs = vars[pair[0]].center_terms();
                let rhs = vars[pair[1]].center_terms();
                if let Some(c) = linear_ge_constraint(&lhs, 0., &rhs, 0., true) {
                    cs.push(c);
                }
            }
        }
    }

    // Containment inequalities for direct children inside container 4-wall variables.
    for i in 0..n {
        if let Some(p) = env.scene.nodes[i]
            .parent
            .as_deref()
            .and_then(|p| env.scene.index(p))
        {
            let pad = env.o.container_padding;
            let extra = if env.h_locked[p] {
                0.
            } else {
                top_extra(&env.scene.nodes[i])
            };
            let hdr_pad = pad + header_height(&env.scene.nodes[p]) + extra;
            let (lx_c, lx_cc) = x_vars[i].min_edge_terms(rects[i].w * 0.5);
            let (lx_p, lx_pc) = x_vars[p].min_edge_terms(rects[p].w * 0.5);
            if let Some(c) = linear_ge_constraint(&lx_c, lx_cc, &lx_p, lx_pc + pad, false) {
                base_cx.push(c);
            }
            let (rx_p, rx_pc) = x_vars[p].max_edge_terms(rects[p].w * 0.5);
            let (rx_c, rx_cc) = x_vars[i].max_edge_terms(rects[i].w * 0.5);
            if let Some(c) = linear_ge_constraint(&rx_p, rx_pc, &rx_c, rx_cc + pad, false) {
                base_cx.push(c);
            }
            let (ty_c, ty_cc) = y_vars[i].min_edge_terms(rects[i].h * 0.5);
            let (ty_p, ty_pc) = y_vars[p].min_edge_terms(rects[p].h * 0.5);
            if let Some(c) = linear_ge_constraint(&ty_c, ty_cc, &ty_p, ty_pc + hdr_pad, false) {
                base_cy.push(c);
            }
            let (by_p, by_pc) = y_vars[p].max_edge_terms(rects[p].h * 0.5);
            let (by_c, by_cc) = y_vars[i].max_edge_terms(rects[i].h * 0.5);
            if let Some(c) = linear_ge_constraint(&by_p, by_pc, &by_c, by_cc + pad, false) {
                base_cy.push(c);
            }
        }
    }

    if env.previous.is_none() && env.corridors.has_parallel {
        let has_locked_w_ancestor = |mut idx: usize| -> bool {
            while let Some(parent_id) = env.scene.nodes[idx].parent.as_deref() {
                let Some(pi) = env.scene.index(parent_id) else {
                    break;
                };
                if env.w_locked[pi] {
                    return true;
                }
                idx = pi;
            }
            false
        };
        let mut x_locked_pairs: OrderedSet<(usize, usize)> = OrderedSet::new();
        for rel in &env.scene.relations {
            if rel.distribute && rel.axis == Axis::Row && rel.gap_grid.is_some() {
                let ids: Vec<usize> = rel
                    .members
                    .iter()
                    .filter_map(|m| env.scene.index(m))
                    .collect();
                for i in 0..ids.len() {
                    for j in i + 1..ids.len() {
                        let (u, v) = (ids[i], ids[j]);
                        x_locked_pairs.insert((u.min(v), u.max(v)));
                    }
                }
            }
        }
        for link in &env.corridors.links {
            let (a, b) = (link.a, link.b);
            if !link.bundle_start || x_locked_pairs.contains(&(a.min(b), a.max(b))) {
                continue;
            }
            let same_row = (rects[a].y - rects[b].y).abs() <= (rects[a].h + rects[b].h) * 0.5 + 32.;
            if !same_row || (rects[a].x - rects[b].x).abs() <= 1e-6 {
                continue;
            }
            if env.pins[a].0.is_some()
                || env.pins[b].0.is_some()
                || env.relatives[a].0.is_some()
                || env.relatives[b].0.is_some()
                || has_locked_w_ancestor(a)
                || has_locked_w_ancestor(b)
            {
                continue;
            }
            let (left, right) = if rects[a].x < rects[b].x {
                (a, b)
            } else {
                (b, a)
            };
            if let Some(req_gap) = env
                .corridors
                .parallel_width(env.scene, rects, left, right, env.o)
            {
                let scaled_gap = req_gap * env.spacing;
                let (rx, rc) = x_vars[right].min_edge_terms(rects[right].w * 0.5);
                let (lx, lc) = x_vars[left].max_edge_terms(rects[left].w * 0.5);
                if let Some(c) = linear_ge_constraint(&rx, rc, &lx, lc + scaled_gap, false) {
                    base_cx.push(c);
                }
            }
        }
    }

    // Build gentle L1 transverse alignment terms for unpinned/slot-anchored fresh layouts,
    // without collapsing rank spacing or multi-neighbor hubs.
    let pin_fixed_x: Vec<bool> = (0..n)
        .map(|i| {
            env.pins[i].0.is_some()
                && env.relatives[i].0.is_none()
                && (!env.scene.nodes[i].container || env.w_locked[i])
        })
        .collect();
    let pin_fixed_y: Vec<bool> = (0..n)
        .map(|i| {
            env.pins[i].1.is_some()
                && env.relatives[i].1.is_none()
                && (!env.scene.nodes[i].container || env.h_locked[i])
        })
        .collect();
    let mut l1_x = Vec::new();
    let mut l1_y = Vec::new();
    // Node indices are dense and every node has four faces. Direct indexing
    // also keeps the N, E, S, W iteration order when two faces share a hub.
    let mut face_peers: Vec<Vec<usize>> = Vec::new();
    let mut aligned_bundles: OrderedSet<(usize, usize)> = OrderedSet::new();
    if env.previous.is_none() {
        // Resolve shared named ports once. Bundle multiplicities include both
        // directions, while one-to-one alignment uses directed degrees.
        let by_key = port_indices(env.requests);
        let mut endpoints = Vec::with_capacity(env.scene.edges.len());
        let mut incoming = vec![0usize; n];
        let mut outgoing = vec![0usize; n];
        let mut degree = vec![0usize; n];
        let mut anchored = vec![[0_usize; 4]; n];
        for e in &env.scene.edges {
            let src = &env.requests[by_key[port_key(e, true).as_str()]];
            let dst = &env.requests[by_key[port_key(e, false).as_str()]];
            let (a, b) = (src.node, dst.node);
            endpoints.push((a, b, src.side, dst.side));
            outgoing[a] += 1;
            incoming[b] += 1;
            if a != b {
                degree[a] += 1;
                degree[b] += 1;
                for (p, ep) in [(src, &e.source), (dst, &e.target)] {
                    if matches!(
                        ep.constraint,
                        PortConstraint::FixedPos { .. } | PortConstraint::FixedRatio { .. }
                    ) {
                        anchored[p.node][side_index(p.side)] += 1;
                    }
                }
            }
        }
        face_peers.resize_with(4 * n, Vec::new);
        let mut side_counts = vec![[0_usize; 4]; n];
        for req in env.requests {
            side_counts[req.node][side_index(req.side)] += 1;
        }
        let push_diff = |out: &mut Vec<L1Term>,
                         ta: &[(usize, f64)],
                         ca: f64,
                         tb: &[(usize, f64)],
                         cb: f64,
                         gap: f64,
                         weight: f64| {
            let mut coeffs: Vec<(usize, f64)> = Vec::new();
            for &(idx, c) in tb {
                if let Some(entry) = coeffs.iter_mut().find(|e| e.0 == idx) {
                    entry.1 += c;
                } else {
                    coeffs.push((idx, c));
                }
            }
            for &(idx, c) in ta {
                if let Some(entry) = coeffs.iter_mut().find(|e| e.0 == idx) {
                    entry.1 -= c;
                } else {
                    coeffs.push((idx, -c));
                }
            }
            coeffs.retain(|(_, c)| c.abs() > 1e-12);
            if !coeffs.is_empty() && weight > 0. {
                out.push(L1Term::new(coeffs, gap + ca - cb, weight));
            }
        };

        for (edge_idx, e) in env.scene.edges.iter().enumerate() {
            let (a, b, sa, sb) = endpoints[edge_idx];
            if a == b {
                continue;
            }
            // A return on two equal faces folds back beside its peers.
            // Centering the hub on their median would place it directly
            // on the middle peer when there are an odd number of them.
            if sa != sb {
                face_peers[4 * a + side_index(sa)].push(b);
                face_peers[4 * b + side_index(sb)].push(a);
            }

            let src_anchor = matches!(
                e.source.constraint,
                PortConstraint::FixedPos { .. } | PortConstraint::FixedRatio { .. }
            );
            let dst_anchor = matches!(
                e.target.constraint,
                PortConstraint::FixedPos { .. } | PortConstraint::FixedRatio { .. }
            );
            let has_anchor = src_anchor || dst_anchor;
            let dense_anchored_face = (src_anchor && anchored[a][side_index(sa)] > 2)
                || (dst_anchor && anchored[b][side_index(sb)] > 2);
            let hinted_facing = matches!(
                env.plan_hints.get(edge_idx).and_then(|h| *h),
                Some((h_sa, h_sb))
                    if h_sa == sa
                        && h_sb == sb
                        && matches!(
                            (h_sa, h_sb),
                            (Side::N, Side::S)
                                | (Side::S, Side::N)
                                | (Side::E, Side::W)
                                | (Side::W, Side::E)
                        )
                        && side_counts[a][side_index(sa)] == 1
                        && side_counts[b][side_index(sb)] == 1
            );
            let ortho_w = if has_anchor && !dense_anchored_face {
                env.o.weights.length.max(1.5) * 4.0
            } else if hinted_facing && !dense_anchored_face {
                env.o.weights.length.max(1.5) * 2.0
            } else if !has_anchor && degree[a] <= 2 && degree[b] <= 2 && n <= 10 {
                0.02
            } else {
                0.
            };
            if ortho_w <= 0. {
                continue;
            }

            let (ax, ax_c) =
                endpoint_axis_expr(env, a, sa, &e.source.constraint, x_vars[a], rects, true);
            let (bx, bx_c) =
                endpoint_axis_expr(env, b, sb, &e.target.constraint, x_vars[b], rects, true);
            let (ay, ay_c) =
                endpoint_axis_expr(env, a, sa, &e.source.constraint, y_vars[a], rects, false);
            let (by, by_c) =
                endpoint_axis_expr(env, b, sb, &e.target.constraint, y_vars[b], rects, false);

            match (sa, sb) {
                (Side::E, Side::W)
                    if !(pin_fixed_y[a] && pin_fixed_y[b])
                        && rects[b].left() >= rects[a].right() + 2. * env.o.stub - 1e-6 =>
                {
                    push_diff(&mut l1_y, &ay, ay_c, &by, by_c, 0., ortho_w);
                }
                (Side::W, Side::E)
                    if !(pin_fixed_y[a] && pin_fixed_y[b])
                        && rects[a].left() >= rects[b].right() + 2. * env.o.stub - 1e-6 =>
                {
                    push_diff(&mut l1_y, &ay, ay_c, &by, by_c, 0., ortho_w);
                }
                (Side::S, Side::N)
                    if !(pin_fixed_x[a] && pin_fixed_x[b])
                        && rects[b].top() >= rects[a].bottom() + 2. * env.o.stub - 1e-6 =>
                {
                    push_diff(&mut l1_x, &ax, ax_c, &bx, bx_c, 0., ortho_w);
                }
                (Side::N, Side::S)
                    if !(pin_fixed_x[a] && pin_fixed_x[b])
                        && rects[a].top() >= rects[b].bottom() + 2. * env.o.stub - 1e-6 =>
                {
                    push_diff(&mut l1_x, &ax, ax_c, &bx, bx_c, 0., ortho_w);
                }
                _ => {}
            }
        }

        // Preserve tangential straightening on 1-to-1 / parallel bundles,
        // and center 1-to-many (deg >= 3) fan hubs on the median of their leaves.
        for (e, (a, b, sa, sb)) in env.scene.edges.iter().zip(endpoints) {
            let pair_bundle = a != b
                && matches!(
                    e.source.constraint,
                    PortConstraint::Free | PortConstraint::FixedSide { .. }
                )
                && matches!(
                    e.target.constraint,
                    PortConstraint::Free | PortConstraint::FixedSide { .. }
                )
                && env.corridors.parallel(a, b);
            if !pair_bundle && (outgoing[a] != 1 || incoming[b] != 1) {
                continue;
            }
            let same_row = (rects[a].y - rects[b].y).abs() <= (rects[a].h + rects[b].h) * 0.5 + 32.;
            let same_col = (rects[a].x - rects[b].x).abs() <= (rects[a].w + rects[b].w) * 0.5 + 32.;
            if same_row && matches!((sa, sb), (Side::E, Side::W) | (Side::W, Side::E)) {
                if env.pins[a].1.is_none()
                    && env.pins[b].1.is_none()
                    && let (AxisVar::Leaf(va), AxisVar::Leaf(vb)) = (y_vars[a], y_vars[b])
                {
                    let y = (desired_y[va] * weights_y[va] + desired_y[vb] * weights_y[vb])
                        / (weights_y[va] + weights_y[vb]);
                    desired_y[va] = y;
                    desired_y[vb] = y;
                }
                if pair_bundle
                    && !(pin_fixed_y[a] && pin_fixed_y[b])
                    && aligned_bundles.insert((a.min(b), a.max(b)))
                {
                    let ay = y_vars[a].center_terms();
                    let by = y_vars[b].center_terms();
                    push_diff(
                        &mut l1_y,
                        &ay,
                        0.,
                        &by,
                        0.,
                        0.,
                        env.o.weights.length.max(1.5) * 4.0,
                    );
                }
            }
            if same_col && matches!((sa, sb), (Side::N, Side::S) | (Side::S, Side::N)) {
                if env.pins[a].0.is_none()
                    && env.pins[b].0.is_none()
                    && let (AxisVar::Leaf(va), AxisVar::Leaf(vb)) = (x_vars[a], x_vars[b])
                {
                    let x = (desired_x[va] * weights_x[va] + desired_x[vb] * weights_x[vb])
                        / (weights_x[va] + weights_x[vb]);
                    desired_x[va] = x;
                    desired_x[vb] = x;
                }
                if pair_bundle
                    && !(pin_fixed_x[a] && pin_fixed_x[b])
                    && aligned_bundles.insert((a.min(b), a.max(b)))
                {
                    let ax = x_vars[a].center_terms();
                    let bx = x_vars[b].center_terms();
                    push_diff(
                        &mut l1_x,
                        &ax,
                        0.,
                        &bx,
                        0.,
                        0.,
                        env.o.weights.length.max(1.5) * 4.0,
                    );
                }
            }
        }
    }

    // Keep both faces of a hub on a common axis. For even fan-outs
    // every point between the middle two centers minimizes total L1
    // distance. Prefer the middle of the visible gap, even when one
    // neighbor is a tall decision. Collect peers only once per solve.
    let mut fans = Vec::new();
    for (face, mut peers) in face_peers.into_iter().enumerate() {
        if peers.len() < 3 {
            continue;
        }
        peers.stable_sort_by(Ord::cmp);
        peers.dedup();
        let hub = face / 4;
        if peers.len() >= 3 && !aligned_bundles.iter().any(|&(a, b)| a == hub || b == hub) {
            let trunk = env.stub_sides[hub][(face + 2) % 4];
            fans.push((hub, face % 2 == 1, peers, trunk));
        }
    }
    let recenter = |rects: &[Rect], desired_x: &mut [f64], desired_y: &mut [f64]| {
        for &(hub, ew, ref peers, trunk) in &fans {
            let (var, pin, desired) = if ew {
                (y_vars[hub], env.pins[hub].1, &mut *desired_y)
            } else {
                (x_vars[hub], env.pins[hub].0, &mut *desired_x)
            };
            let (AxisVar::Leaf(v), None) = (var, pin) else {
                continue;
            };
            let span = peers
                .iter()
                .map(|&p| if ew { rects[p].x } else { rects[p].y })
                .fold((f64::INFINITY, f64::NEG_INFINITY), |(lo, hi), x| {
                    (lo.min(x), hi.max(x))
                });
            if span.1 - span.0 > 64. {
                continue;
            }
            let mut centers: Vec<_> = peers
                .iter()
                .map(|&p| {
                    let r = rects[p];
                    if ew { (r.y, r.h) } else { (r.x, r.w) }
                })
                .collect();
            centers.stable_sort_by(|a, b| a.0.total_cmp(&b.0));
            let k = centers.len() / 2;
            desired[v] = if centers.len().is_multiple_of(2) {
                let (lo, a) = centers[k - 1];
                let (hi, b) = centers[k];
                // The exact midpoint can also be the centerline of
                // a straight link on the opposite face. Sliding the
                // hub over a few pixels would kink that link.
                let mid = (lo + hi) * 0.5;
                if trunk && (mid - desired[v]).abs() < 1e-6 {
                    continue;
                }
                (mid + (a - b) * 0.25).clamp(lo, hi)
            } else {
                centers[k].0
            };
        }
    };
    recenter(rects, &mut desired_x, &mut desired_y);

    // Pre-group siblings for O(n log n) scanline visibility separation.
    // Keep declaration order within a parent and reuse the same
    // contiguous sibling slices on every separation pass.
    let parent = |&i: &usize| env.scene.nodes[i].parent.as_deref();
    let mut by_parent: Vec<_> = (0..n).collect();
    by_parent.stable_sort_by_key(parent);
    let sibling_groups: Vec<_> = by_parent
        .chunk_by(|a, b| parent(a) == parent(b))
        .filter(|siblings| siblings.len() > 1)
        .collect();
    let exact_flag: Vec<bool> = (0..n)
        .map(|i| {
            env.pins[i].0.is_some()
                && env.pins[i].1.is_some()
                && env.relatives[i].0.is_none()
                && env.relatives[i].1.is_none()
        })
        .collect();

    let exact_nodes: Vec<_> = (0..n).filter(|&i| exact_flag[i]).collect();
    let mut sep_cx: Vec<Constraint> = Vec::new();
    let mut sep_cy: Vec<Constraint> = Vec::new();
    let mut l1_active = env.previous.is_some() || (l1_x.is_empty() && l1_y.is_empty());
    let mut post_l1_iters = 0usize;
    for _ in 0..n * 2 + 8 {
        let mut all_cx = base_cx.clone();
        all_cx.extend(sep_cx.iter().cloned());
        let mut all_cy = base_cy.clone();
        all_cy.extend(sep_cy.iter().cloned());

        let solve_fresh = |desired: &[f64],
                           weights: &[f64],
                           cs: &[Constraint],
                           linear: &[f64],
                           l1: &[L1Term],
                           use_l1: bool|
         -> Result<Vec<f64>, Error> {
            if !use_l1 || (l1.is_empty() && linear.iter().all(|v| v.abs() < 1e-12)) {
                solver::project(desired, weights, cs)
            } else {
                solver::project_compacted(desired, weights, cs, linear, l1)
            }
        };

        let (xs, ys) = if env.previous.is_some() {
            (
                solver::project_incremental(
                    &desired_x,
                    &weights_x,
                    &all_cx,
                    &prev_x,
                    &elastic_x,
                    env.o.weights.flip,
                )?,
                solver::project_incremental(
                    &desired_y,
                    &weights_y,
                    &all_cy,
                    &prev_y,
                    &elastic_y,
                    env.o.weights.flip,
                )?,
            )
        } else {
            (
                solve_fresh(&desired_x, &weights_x, &all_cx, &linear_x, &l1_x, l1_active)?,
                solve_fresh(&desired_y, &weights_y, &all_cy, &linear_y, &l1_y, l1_active)?,
            )
        };

        for i in 0..n {
            match x_vars[i] {
                AxisVar::Leaf(vx) => rects[i].x = xs[vx],
                AxisVar::Walls { lo, hi } => {
                    rects[i].w = (xs[hi] - xs[lo]).max(min_spans[i].0);
                    rects[i].x = 0.5 * (xs[lo] + xs[hi]);
                }
            }
            match y_vars[i] {
                AxisVar::Leaf(vy) => rects[i].y = ys[vy],
                AxisVar::Walls { lo, hi } => {
                    rects[i].h = (ys[hi] - ys[lo]).max(min_spans[i].1);
                    rects[i].y = 0.5 * (ys[lo] + ys[hi]);
                }
            }
        }

        recenter(rects, &mut desired_x, &mut desired_y);

        if exact_nodes.len() >= 2 {
            let exact_inflated: Vec<Rect> =
                rects.iter().map(|r| r.inflate(env.o.margin / 2.)).collect();
            for (a, b) in scanline_overlapping_pairs(&exact_inflated, &exact_nodes) {
                if !env.ancestry[a].contains(&env.scene.nodes[b].id)
                    && !env.ancestry[b].contains(&env.scene.nodes[a].id)
                {
                    return Err(Error::Layout(format!(
                        "{} and {} overlap or leave less than {} px body clearance",
                        env.scene.nodes[a].id, env.scene.nodes[b].id, env.o.margin
                    )));
                }
            }
        }

        let body_r = |i: usize| {
            if exact_flag[i] {
                rects[i]
            } else {
                with_top_extra(&env.scene.nodes[i], rects[i])
            }
        };
        let env_r = |i: usize| {
            if exact_flag[i] {
                rects[i]
            } else {
                with_top_extra(
                    &env.scene.nodes[i],
                    stub_envelope(rects[i], env.stub_sides[i], env.o.stub),
                )
            }
        };
        let broad_rects: Vec<Rect> = (0..n)
            .map(|i| env_r(i).inflate(env.o.margin / 2.))
            .collect();

        let mut added = false;
        for &group in &sibling_groups {
            for (a, b) in scanline_overlapping_pairs(&broad_rects, group) {
                let exact = exact_flag[a] && exact_flag[b];
                if exact {
                    return Err(Error::Layout(format!(
                        "{} and {} overlap or leave less than {} px body clearance",
                        env.scene.nodes[a].id, env.scene.nodes[b].id, env.o.margin
                    )));
                }
                let fresh_unpinned = env.previous.is_none()
                    && env.pins[a] == (None, None)
                    && env.pins[b] == (None, None);
                if !env_r(a)
                    .inflate(env.o.margin / 2.)
                    .intersects(body_r(b).inflate(env.o.margin / 2.))
                    && !env_r(b)
                        .inflate(env.o.margin / 2.)
                        .intersects(body_r(a).inflate(env.o.margin / 2.))
                    && !(fresh_unpinned
                        && env_r(a)
                            .inflate(env.o.margin / 2.)
                            .intersects(env_r(b).inflate(env.o.margin / 2.)))
                {
                    continue;
                }
                let dx = (rects[a].x - rects[b].x).abs();
                let dy = (rects[a].y - rects[b].y).abs();
                let x_stubs = if exact {
                    0
                } else if rects[a].x <= rects[b].x {
                    usize::from(env.stub_sides[a][1])
                        + usize::from(fresh_unpinned && env.stub_sides[b][3])
                        + usize::from(
                            !fresh_unpinned && !env.stub_sides[a][1] && env.stub_sides[b][3],
                        )
                } else {
                    usize::from(env.stub_sides[a][3])
                        + usize::from(fresh_unpinned && env.stub_sides[b][1])
                        + usize::from(
                            !fresh_unpinned && !env.stub_sides[a][3] && env.stub_sides[b][1],
                        )
                };
                let x_extra = env.o.margin + free_gap.max(x_stubs as f64 * env.o.stub);
                let xgap = (rects[a].w + rects[b].w) * 0.5 + x_extra;
                let y_stubs = if exact {
                    0
                } else if rects[a].y <= rects[b].y {
                    usize::from(env.stub_sides[a][2])
                        + usize::from(fresh_unpinned && env.stub_sides[b][0])
                        + usize::from(
                            !fresh_unpinned && !env.stub_sides[a][2] && env.stub_sides[b][0],
                        )
                } else {
                    usize::from(env.stub_sides[a][0])
                        + usize::from(fresh_unpinned && env.stub_sides[b][2])
                        + usize::from(
                            !fresh_unpinned && !env.stub_sides[a][0] && env.stub_sides[b][2],
                        )
                };
                let title_extra = if exact {
                    0.
                } else if rects[a].y <= rects[b].y {
                    top_extra(&env.scene.nodes[b])
                } else {
                    top_extra(&env.scene.nodes[a])
                };
                let y_extra =
                    env.o.margin + title_extra + free_gap.max(y_stubs as f64 * env.o.stub);
                let ygap = (rects[a].h + rects[b].h) * 0.5 + y_extra;
                let row_align = env.scene.relations.iter().any(|r| {
                    !r.distribute
                        && r.axis == Axis::Row
                        && r.members.contains(&env.scene.nodes[a].id)
                        && r.members.contains(&env.scene.nodes[b].id)
                });
                let col_align = env.scene.relations.iter().any(|r| {
                    !r.distribute
                        && r.axis == Axis::Col
                        && r.members.contains(&env.scene.nodes[a].id)
                        && r.members.contains(&env.scene.nodes[b].id)
                });
                let hard_x_pair = env.pins[a].0.is_some()
                    && env.pins[b].0.is_some()
                    && env.relatives[a].0.is_none()
                    && env.relatives[b].0.is_none()
                    && (!env.scene.nodes[a].container || env.w_locked[a])
                    && (!env.scene.nodes[b].container || env.w_locked[b]);
                let hard_y_pair = env.pins[a].1.is_some()
                    && env.pins[b].1.is_some()
                    && env.relatives[a].1.is_none()
                    && env.relatives[b].1.is_none()
                    && (!env.scene.nodes[a].container || env.h_locked[a])
                    && (!env.scene.nodes[b].container || env.h_locked[b]);
                let use_x = if row_align || (hard_y_pair && !hard_x_pair) {
                    true
                } else if col_align || (hard_x_pair && !hard_y_pair) {
                    false
                } else {
                    xgap - dx < ygap - dy
                };
                let (left, right) = if use_x {
                    if rects[a].x <= rects[b].x {
                        (a, b)
                    } else {
                        (b, a)
                    }
                } else if rects[a].y <= rects[b].y {
                    (a, b)
                } else {
                    (b, a)
                };
                let c_opt = if use_x {
                    let (lhs, lc) = x_vars[right].min_edge_terms(rects[right].w * 0.5);
                    let (rhs, rc) = x_vars[left].max_edge_terms(rects[left].w * 0.5);
                    linear_ge_constraint(&lhs, lc, &rhs, rc + x_extra, false)
                } else {
                    let (lhs, lc) = y_vars[right].min_edge_terms(rects[right].h * 0.5);
                    let (rhs, rc) = y_vars[left].max_edge_terms(rects[left].h * 0.5);
                    linear_ge_constraint(&lhs, lc, &rhs, rc + y_extra, false)
                };
                if let Some(c) = c_opt {
                    let cs = if use_x { &mut sep_cx } else { &mut sep_cy };
                    if !cs.iter().any(|old| {
                        !old.equality
                            && old.coefficients == c.coefficients
                            && (old.rhs - c.rhs).abs() < 1e-6
                    }) {
                        cs.push(c);
                        added = true;
                    }
                }
            }
        }
        if !added {
            if !l1_active {
                l1_active = true;
                continue;
            }
            break;
        } else if l1_active {
            post_l1_iters += 1;
            if post_l1_iters >= 6 {
                break;
            }
        }
    }

    if env.previous.is_none() {
        for &i in env.postorder {
            let node = &env.scene.nodes[i];
            if !node.ports.is_empty()
                || env.pins[i].0.is_some()
                || env.pins[i].1.is_some()
                || env.w_locked[i]
                || env.h_locked[i]
                || env
                    .scene
                    .edges
                    .iter()
                    .any(|e| e.source.node == node.id || e.target.node == node.id)
                || env
                    .scene
                    .relations
                    .iter()
                    .any(|r| r.members.contains(&node.id))
            {
                continue;
            }
            if let Some(bounds) = env
                .scene
                .nodes
                .iter()
                .enumerate()
                .filter(|(_, c)| c.parent.as_deref() == Some(&node.id))
                .map(|(j, c)| with_top_extra(c, rects[j]))
                .reduce(Rect::union)
            {
                rects[i] = Rect::new(
                    bounds.x,
                    bounds.y - header_height(node) * 0.5,
                    (bounds.w + 2. * env.o.container_padding).max(min_spans[i].0),
                    (bounds.h + 2. * env.o.container_padding + header_height(node))
                        .max(min_spans[i].1),
                );
            }
        }
    }
    let anchor_coord = |r: Rect, part: AnchorPart, is_x: bool| -> f64 {
        match (is_x, part) {
            (true, AnchorPart::Center) => r.x,
            (true, AnchorPart::MinWall) => r.left(),
            (true, AnchorPart::MaxWall) => r.right(),
            (false, AnchorPart::Center) => r.y,
            (false, AnchorPart::MinWall) => r.top(),
            (false, AnchorPart::MaxWall) => r.bottom(),
        }
    };
    let is_descendant = |anc: usize, mut cur: usize| -> bool {
        let anc_id = &env.scene.nodes[anc].id;
        while let Some(pid) = env.scene.nodes[cur].parent.as_deref() {
            if pid == anc_id {
                return true;
            }
            let Some(p_idx) = env.scene.nodes.iter().position(|node| node.id == pid) else {
                break;
            };
            cur = p_idx;
        }
        false
    };
    let mut may_follow: Vec<bool> = env
        .scene
        .nodes
        .iter()
        .map(|node| {
            env.scene
                .nodes
                .iter()
                .any(|c| c.parent.as_deref() == Some(&node.id))
        })
        .collect();
    for _ in 0..n {
        let mut any_moved = false;
        for k in 0..n {
            let mut cand = rects[k];
            if !pin_fixed_x[k]
                && let Some(rp) = env.relatives[k].0
                && (may_follow[rp.target] || env.previous.is_none())
                && !is_descendant(rp.target, k)
            {
                cand.x = anchor_coord(rects[rp.target], rp.part, true) + rp.delta;
            }
            if !pin_fixed_y[k]
                && let Some(rp) = env.relatives[k].1
                && (may_follow[rp.target] || env.previous.is_none())
                && !is_descendant(rp.target, k)
            {
                cand.y = anchor_coord(rects[rp.target], rp.part, false) + rp.delta;
            }
            let dx = cand.x - rects[k].x;
            let dy = cand.y - rects[k].y;
            if dx.abs() <= 1e-6 && dy.abs() <= 1e-6 {
                continue;
            }
            let overlaps_sibling = (0..n).any(|j| {
                j != k
                    && env.scene.nodes[j].parent == env.scene.nodes[k].parent
                    && (cand.x - rects[j].x).abs() < (cand.w + rects[j].w) * 0.5 - 1e-3
                    && (cand.y - rects[j].y).abs() < (cand.h + rects[j].h) * 0.5 - 1e-3
            });
            if !overlaps_sibling {
                rects[k] = cand;
                may_follow[k] = true;
                for j in 0..n {
                    if j != k && is_descendant(k, j) {
                        rects[j].x += dx;
                        rects[j].y += dy;
                        may_follow[j] = true;
                    }
                }
                any_moved = true;
            }
        }
        if !any_moved {
            break;
        }
    }
    for i in 0..n {
        if pin_fixed_x[i]
            && let Some(px) = env.pins[i].0
            && (rects[i].x - px).abs() <= 1e-6
        {
            rects[i].x = px;
        }
        if pin_fixed_y[i]
            && let Some(py) = env.pins[i].1
            && (rects[i].y - py).abs() <= 1e-6
        {
            rects[i].y = py;
        }
    }
    Ok(())
}

fn candidate_is_flat_chain_or_star(scene: &SceneGraph, plan: &TopologyPlan) -> bool {
    if plan.fold_row.iter().any(|&r| r > 0) || scene.nodes.len() < 2 {
        return false;
    }
    let n = scene.nodes.len();
    let mut out_deg = vec![0usize; n];
    let mut in_deg = vec![0usize; n];
    for e in &scene.edges {
        if let (Some(a), Some(b)) = (scene.index(&e.source.node), scene.index(&e.target.node))
            && a != b
        {
            out_deg[a] += 1;
            in_deg[b] += 1;
        }
    }
    let is_chain =
        scene.edges.len() <= n && out_deg.iter().all(|&d| d <= 1) && in_deg.iter().all(|&d| d <= 1);
    let is_one_hop_star = (0..n).any(|h| {
        scene.edges.iter().all(|e| {
            let a = scene.index(&e.source.node);
            let b = scene.index(&e.target.node);
            (a == Some(h) && in_deg[b.unwrap()] == 1 && out_deg[b.unwrap()] == 0)
                || (b == Some(h) && out_deg[a.unwrap()] == 1 && in_deg[a.unwrap()] == 0)
        })
    });
    is_chain || is_one_hop_star
}

fn score_candidate_preview(
    scene: &SceneGraph,
    o: &LayoutOptions,
    plan: &TopologyPlan,
    layout: &Layout,
) -> f64 {
    let axis_tiebreak =
        if plan.axis == FlowAxis::LeftToRight && candidate_is_flat_chain_or_star(scene, plan) {
            -35.
        } else {
            0.
        };

    let port_axis_mismatches = scene
        .edges
        .iter()
        .filter(|e| {
            let (Some(a), Some(b)) = (scene.index(&e.source.node), scene.index(&e.target.node))
            else {
                return false;
            };
            if a == b || plan.fold_row[a] != plan.fold_row[b] || plan.ranks[a] == plan.ranks[b] {
                return false;
            }
            let (Some(sa), Some(sb)) = (e.source.constraint.side(), e.target.constraint.side())
            else {
                return false;
            };
            match plan.axis {
                FlowAxis::TopToBottom => {
                    matches!(sa, Side::E | Side::W) && matches!(sb, Side::E | Side::W)
                }
                FlowAxis::LeftToRight => {
                    matches!(sa, Side::N | Side::S) && matches!(sb, Side::N | Side::S)
                }
                FlowAxis::QuadrantCross => false,
            }
        })
        .count();

    routing_cost(scene, o, layout) + 1600. * port_axis_mismatches as f64 + axis_tiebreak
}

pub fn layout(
    scene: &SceneGraph,
    options: &LayoutOptions,
    previous: Option<&Layout>,
) -> Result<Layout, Error> {
    layout_with_cache(
        scene,
        options,
        previous,
        &mut viewport::Candidates::default(),
    )
}

pub(crate) fn layout_with_cache(
    scene: &SceneGraph,
    options: &LayoutOptions,
    previous: Option<&Layout>,
    choices: &mut viewport::Candidates,
) -> Result<Layout, Error> {
    // Replacing an entire source has no mental map to preserve. Treat it as a
    // fresh layout so topology presentation also works in a running editor.
    let previous =
        previous.filter(|prior| scene.nodes.iter().any(|n| prior.nodes.contains_key(&n.id)));
    if options.viewport.is_some() {
        validate_model(scene, options)?;
        // A stateless caller can also pass the last layout while resizing.
        // Changed or pinned content continues through the incremental solver.
        if previous.is_none_or(|prior| {
            prior.cache_config != query_config(scene, options)
                && viewport::eligible(scene, options)
                && prior.entity_keys
                    == query_keys(
                        prior.typography.reflow(scene).as_ref().unwrap_or(scene),
                        options,
                    )
                    .0
        }) {
            return choices.solve(scene, options);
        }
    }
    solve(scene, options, previous)
}

fn solve(
    scene: &SceneGraph,
    options: &LayoutOptions,
    previous: Option<&Layout>,
) -> Result<Layout, Error> {
    let room = scene.strata.is_empty()
        && scene
            .nodes
            .iter()
            .any(|n| n.ports.values().any(|p| p.explicit));
    if room {
        // Space for names is optional. With tight pins, keep the original
        // box sizes and let the caption solver stagger the text.
        if let Ok(layout) =
            layout_pass(scene, options, previous, 1., Packing::Normal, Sizing::Roomy)
        {
            return Ok(layout);
        }
    }
    typography::layout_with_fit(scene, options, previous)
}

/// Project only the edges internal to a stratum. Its terminal dimensions
/// still include the ports on connections to the other strata.
pub(crate) fn layout_plane(
    scene: &SceneGraph,
    options: &LayoutOptions,
    sizes: &[Point],
) -> Result<Layout, Error> {
    layout_pass(
        scene,
        options,
        None,
        1.,
        Packing::Normal,
        Sizing::Plane(sizes),
    )
}
#[derive(Clone, Copy)]
enum Sizing<'a> {
    Roomy,
    Minimum,
    Automatic,
    // Preserve a coherent branch direction while comparing new line
    // breaks. A disqualified finalist should not displace a usable one.
    Reflow { direction_limit: f64 },
    Plane(&'a [Point]),
}
struct CandidateInput<'a> {
    corridors: &'a Corridors<'a>,
    scene: &'a SceneGraph,
    options: &'a LayoutOptions,
    annotations: &'a [Vec<Annotation>],
    locks: &'a PinLockInfo,
    base_sizes: &'a [Point],
    plan: Option<&'a TopologyPlan>,
    previous: Option<&'a Layout>,
    spacing: f64,
    packing: Packing,
}

fn compact_unlabeled_fan_column(scene: &SceneGraph, rects: &mut [Rect], o: &LayoutOptions) {
    let n = scene.nodes.len();
    if n < 4 || scene.edges.is_empty() {
        return;
    }
    let mut deg = vec![0usize; n];
    for e in &scene.edges {
        if let (Some(a), Some(b)) = (scene.index(&e.source.node), scene.index(&e.target.node))
            && a != b
        {
            deg[a] += 1;
            deg[b] += 1;
        }
    }
    let Some((hub, _)) = deg
        .iter()
        .enumerate()
        .max_by_key(|&(i, &d)| (d, std::cmp::Reverse(i)))
        .filter(|&(_, &d)| d >= 3)
    else {
        return;
    };
    let is_star = scene.edges.iter().all(|e| {
        let (Some(a), Some(b)) = (scene.index(&e.source.node), scene.index(&e.target.node)) else {
            return false;
        };
        (a == hub && b != hub && deg[b] == 1) || (b == hub && a != hub && deg[a] == 1)
    });
    if !is_star {
        return;
    }
    let mut leaves: Vec<usize> = (0..n).filter(|&i| i != hub && deg[i] == 1).collect();
    if leaves.len() < 3 {
        return;
    }
    let x0 = rects[leaves[0]].x;
    if !leaves.iter().all(|&i| (rects[i].x - x0).abs() < 1.0) {
        return;
    }
    leaves.stable_sort_by(|&a, &b| rects[a].y.total_cmp(&rects[b].y).then(a.cmp(&b)));
    let max_h = leaves.iter().map(|&i| rects[i].h).fold(0.0f64, f64::max);
    let step = max_h + o.margin * 2.;
    let mid_y = rects[hub].y;
    let top = mid_y - ((leaves.len() - 1) as f64 * step) * 0.5;
    for (k, &leaf) in leaves.iter().enumerate() {
        rects[leaf].y = top + k as f64 * step;
    }
}

fn solve_candidate_layout(input: &CandidateInput<'_>) -> Result<(Layout, bool, bool), Error> {
    let scene = input.scene;
    let o = input.options;
    let annotations = input.annotations;
    let locks = input.locks;
    let base_sizes = input.base_sizes;
    let plan = input.plan;
    let previous = input.previous;
    let spacing = input.spacing;
    let n = scene.nodes.len();

    let layer_width = if o.max_layer_width == 0 {
        ((n as f64 * 240. / (112. * o.aspect())).sqrt().ceil() as usize).max(2)
    } else {
        o.max_layer_width
    };
    let cg_ranks = std::cell::LazyCell::new(|| crate::topology::coffman_graham(scene, layer_width));

    let mut rects = if let Some(p) = plan {
        build_plan_rects(scene, input.corridors, base_sizes, p, o, spacing)
    } else {
        let mut rows = OrderedMap::new();
        let mut out_rects = Vec::with_capacity(n);
        for (i, node) in scene.nodes.iter().enumerate() {
            let row = rows.entry(cg_ranks[i]).or_insert(0);
            let mut r = Rect::new(
                cg_ranks[i] as f64 * 240.,
                *row as f64 * 112.,
                base_sizes[i].x,
                base_sizes[i].y,
            );
            *row += 1;
            if let Some(p) = previous.and_then(|p| p.nodes.get(&node.id)) {
                r.x = p.x;
                r.y = p.y;
                if node.container {
                    if !locks.w_locked[i] {
                        r.w = p.w.max(r.w);
                    }
                    if !locks.h_locked[i] {
                        r.h = p.h.max(r.h);
                    }
                }
            }
            out_rects.push(r);
        }
        out_rects
    };

    let PositionPins {
        mut pins,
        relatives,
    } = position_pins(scene, annotations, o)?;
    resolve_pins(&mut rects, &mut pins, &relatives)?;

    let has_containers = scene.nodes.iter().any(|nd| nd.container);
    let plan_hints: &[Option<(Side, Side)>] = plan.map(|p| p.side_hints.as_slice()).unwrap_or(&[]);
    let init_requests = choose_port_sides(scene, &rects, plan_hints, o, previous, None);
    let fixed_init: Vec<PortRequest>;
    let pre_pack_requests = if previous.is_none() && !locks.has_pos_pin && has_containers {
        fixed_init = init_requests
            .iter()
            .filter(|p| !matches!(p.spec, PortConstraint::Free))
            .cloned()
            .collect();
        &fixed_init[..]
    } else {
        &init_requests[..]
    };
    grow_port_perimeters(
        scene,
        pre_pack_requests,
        &mut rects,
        &locks.w_locked,
        &locks.h_locked,
        o,
    )?;
    let has_custom_corridor = input.corridors.has_named || input.corridors.has_parallel;
    let has_custom_plan = plan.is_some_and(|p| {
        p.axis != FlowAxis::LeftToRight
            || p.fold_row.iter().any(|&f| f > 0)
            || !p.side_hints.is_empty()
            || !p.edge_guides.is_empty()
            || p.search_states > 0
            || has_custom_corridor
    });
    if previous.is_none()
        && !locks.has_pos_pin
        && has_custom_plan
        && let Some(p) = plan
    {
        let grown_sizes: Vec<Point> = rects.iter().map(|r| Point::new(r.w, r.h)).collect();
        rects = build_plan_rects(scene, input.corridors, &grown_sizes, p, o, spacing);
    }

    let is_lr_unfolded =
        plan.is_none_or(|p| p.axis == FlowAxis::LeftToRight && p.fold_row.iter().all(|&f| f == 0));
    let mut shape_stats = crate::topology::ShapeStats::default();
    let mut concept_sides = None;

    if previous.is_none() && is_lr_unfolded {
        if o.shape_budget > 0
            && !locks.has_pos_pin
            && scene.relations.is_empty()
            && scene
                .nodes
                .iter()
                .all(|nd| !nd.container && nd.parent.is_none())
        {
            let flat_ranks: Vec<usize> = if let Some(p) = plan {
                let min_r = p.ranks.iter().copied().min().unwrap_or(0);
                p.ranks.iter().map(|&r| (r - min_r) as usize).collect()
            } else {
                cg_ranks.clone()
            };
            order_flat_ranks(scene, &flat_ranks, &mut rects, o, spacing);
        }
        if !locks.has_pos_pin && !plan.is_some_and(|p| p.side_hints.iter().any(Option::is_some)) {
            shape_stats = crate::topology::optimize_scaled(scene, &mut rects, o, spacing);
        }
        concept_sides = crate::topology::readable_concept(scene, &mut rects, o, true);
        if concept_sides.is_some()
            && !locks.has_pos_pin
            && !has_containers
            && scene
                .edges
                .iter()
                .all(|e| crate::labels::connection_text(scene, e).trim().is_empty())
        {
            compact_unlabeled_fan_column(scene, &mut rects, o);
        }
        if !locks.has_pos_pin && !has_containers {
            input.corridors.widen(scene, &mut rects, o, spacing);
        }
        if !has_custom_plan && spacing > 1. && (plan.is_none() || concept_sides.is_some()) {
            for r in &mut rects {
                r.x *= spacing;
                r.y *= spacing;
            }
        }
        if !locks.has_pos_pin {
            crate::ownership::pack(scene, &mut rects, o, spacing, input.packing);
        }
    } else if previous.is_none() && !has_custom_plan && spacing > 1. {
        for r in &mut rects {
            r.x *= spacing;
            r.y *= spacing;
        }
    }

    let postorder = crate::ownership::containers_postorder(scene);
    // Resolve overlaps among freshly placed siblings or newly added incremental nodes
    // without disturbing already placed prior siblings.
    for &i in &postorder {
        let child_ids: Vec<_> = scene
            .nodes
            .iter()
            .enumerate()
            .filter(|(_, c)| c.parent.as_deref() == Some(&scene.nodes[i].id))
            .map(|(j, _)| j)
            .collect();
        let mut placed: Vec<usize> = Vec::new();
        for &j in &child_ids {
            let is_existing =
                previous.is_some_and(|prior| prior.nodes.contains_key(&scene.nodes[j].id));
            if !is_existing && pins[j] == (None, None) {
                for &k in &placed {
                    if with_top_extra(&scene.nodes[j], rects[j])
                        .inflate(16.)
                        .intersects(with_top_extra(&scene.nodes[k], rects[k]).inflate(16.))
                    {
                        let delta =
                            rects[k].bottom() + 48. + top_extra(&scene.nodes[j]) - rects[j].top();
                        let id = scene.nodes[j].id.clone();
                        for (t, rect) in rects.iter_mut().enumerate() {
                            if t == j || has_ancestor(scene, &scene.nodes[t].id, &id) {
                                rect.y += delta;
                            }
                        }
                    }
                }
            }
            placed.push(j);
        }
        if previous.is_none() {
            let children: Vec<_> = scene
                .nodes
                .iter()
                .enumerate()
                .filter(|(_, c)| c.parent.as_deref() == Some(&scene.nodes[i].id))
                .map(|(j, c)| with_top_extra(c, rects[j]))
                .collect();
            if let Some(bounds) = children.into_iter().reduce(Rect::union) {
                let b = bounds.inflate(o.container_padding);
                let header = header_height(&scene.nodes[i]);
                if pins[i].0.is_none() {
                    rects[i].x = b.x;
                }
                if pins[i].1.is_none() {
                    rects[i].y = b.y - header * 0.5;
                }
                if !locks.w_locked[i] {
                    rects[i].w = rects[i].w.max(b.w);
                }
                if !locks.h_locked[i] {
                    rects[i].h = rects[i].h.max(b.h + header);
                }
            }
        }
    }

    if previous.is_none()
        && pins.iter().any(|p| p.0.is_some() || p.1.is_some())
        && scene.nodes.iter().any(|nd| nd.container)
    {
        let rel_nodes: OrderedSet<&str> = scene
            .relations
            .iter()
            .flat_map(|r| r.members.iter().map(String::as_str))
            .collect();
        let members = scene
            .nodes
            .iter()
            .enumerate()
            .filter_map(|(i, nd)| {
                (!nd.container && pins[i] == (None, None) && !rel_nodes.contains(nd.id.as_str()))
                    .then_some(i)
            })
            .collect();
        let columns = crate::ownership::column_groups(members, |i| {
            (scene.nodes[i].parent.as_deref(), cg_ranks[i])
        });
        let mut peers = vec![Vec::new(); n];
        for e in &scene.edges {
            let a = scene.index(&e.source.node).unwrap();
            let b = scene.index(&e.target.node).unwrap();
            peers[a].push(b);
            if a != b {
                peers[b].push(a);
            }
        }
        crate::ownership::sweep_columns(scene, rects.as_mut_slice(), columns, 32., &|i, rects| {
            let (mut sum, mut wsum) = (0., 0.);
            for &j in &peers[i] {
                let w = if pins[j].1.is_some() { 2. } else { 1. };
                sum += w * rects[j].y;
                wsum += w;
            }
            if wsum > 0. { sum / wsum } else { rects[i].y }
        });
    }

    let mut branches = false;
    if o.explore_candidates
        && o.shape_budget > 0
        && pins.iter().all(|(x, y)| x.is_some() && y.is_some())
        && let Some(graph) = crate::presentation::eligible(scene, base_sizes, o, spacing, true)
        && let Some(present) = graph.nearby(scene, &rects)
    {
        branches = present.branches;
        concept_sides = present.sides;
    }
    if concept_sides.is_none() {
        concept_sides = crate::topology::readable_concept(scene, &mut rects, o, false);
    }

    finish_candidate(
        input,
        crate::presentation::Placement {
            rects,
            sides: concept_sides,
            search_states: plan.map_or(0, |p| p.search_states) + shape_stats.searched_states,
            branches,
            comparison: crate::presentation::Comparison::None,
        },
        &pins,
        &relatives,
        &postorder,
    )
}

/// All placement strategies share port growth, hard projection and routing.
fn finish_candidate(
    input: &CandidateInput<'_>,
    placement: crate::presentation::Placement,
    pins: &[(Option<f64>, Option<f64>)],
    relatives: &[(Option<RelativePin>, Option<RelativePin>)],
    postorder: &[usize],
) -> Result<(Layout, bool, bool), Error> {
    // If growing perimeters collapse a gap, leave room for two facing
    // stubs during projection. Enlarging one channel can block another, so
    // retry the original placement with the hard clearance alone.
    let attempt = |seed, gap| project_candidate(input, seed, pins, relatives, postorder, gap);
    if input.previous.is_none()
        && input.options.explore_candidates
        && input.options.shape_budget > 0
        && placement.rects.len() <= 64
        && input.scene.relations.is_empty()
        && postorder.is_empty()
        && pins.iter().all(|p| *p == (None, None))
        && relatives.iter().all(|p| p.0.is_none() && p.1.is_none())
        && let Ok(result) = attempt(placement.clone(), 2. * input.options.stub)
    {
        return Ok(result);
    }
    attempt(placement, 0.)
}

fn project_candidate(
    input: &CandidateInput<'_>,
    placement: crate::presentation::Placement,
    pins: &[(Option<f64>, Option<f64>)],
    relatives: &[(Option<RelativePin>, Option<RelativePin>)],
    postorder: &[usize],
    free_gap: f64,
) -> Result<(Layout, bool, bool), Error> {
    let crate::presentation::Placement {
        mut rects,
        sides: concept_sides,
        search_states: total_states,
        branches,
        ..
    } = placement;
    let scene = input.scene;
    let o = input.options;
    let locks = input.locks;
    let base_sizes = input.base_sizes;
    let previous = input.previous;
    let spacing = input.spacing;
    let n = scene.nodes.len();
    let plan_hints = input.plan.map_or(&[][..], |p| p.side_hints.as_slice());

    let sync_requests = |rects: &[Rect], prior: Option<&Layout>| {
        choose_port_sides(
            scene,
            rects,
            plan_hints,
            o,
            prior,
            concept_sides.as_ref().map(|sides| (sides, branches)),
        )
    };

    let mut min_spans: Vec<(f64, f64)> = base_sizes.iter().map(|s| (s.x, s.y)).collect();
    let mut requests = sync_requests(&rects, previous);
    for (i, r) in rects.iter_mut().enumerate() {
        if !scene.nodes[i].container {
            if !locks.w_locked[i] {
                r.w = base_sizes[i].x;
            }
            if !locks.h_locked[i] {
                r.h = base_sizes[i].y;
            }
        }
    }
    grow_port_perimeters(
        scene,
        &requests,
        &mut rects,
        &locks.w_locked,
        &locks.h_locked,
        o,
    )?;
    for (i, ms) in min_spans.iter_mut().enumerate() {
        ms.0 = base_sizes[i].x.max(rects[i].w);
        ms.1 = base_sizes[i].y.max(rects[i].h);
    }

    let ancestry: Vec<_> = scene
        .nodes
        .iter()
        .map(|nd| ancestors(scene, &nd.id))
        .collect();
    let build_stub_sides = |reqs: &[PortRequest]| {
        let mut s = vec![[false; 4]; n];
        for p in reqs {
            s[p.node][side_index(p.side)] = true;
        }
        s
    };
    let mut stub_sides = build_stub_sides(&requests);
    {
        let env = Stage1bEnv {
            corridors: input.corridors,
            scene,
            o,
            spacing,
            requests: &requests,
            plan_hints,
            pins,
            relatives,
            w_locked: &locks.w_locked,
            h_locked: &locks.h_locked,
            previous,
            stub_sides: &stub_sides,
            ancestry: &ancestry,
            postorder,
        };
        solve_stage1b(&env, &mut rects, &min_spans, free_gap)?;
    }

    if previous.is_none() {
        let requests2 = sync_requests(&rects, None);
        let side_changed = requests
            .iter()
            .zip(requests2.iter())
            .any(|(a, b)| a.key != b.key || a.side != b.side);
        if side_changed {
            let prev_dims: Vec<(f64, f64)> = rects.iter().map(|r| (r.w, r.h)).collect();
            for (i, r) in rects.iter_mut().enumerate() {
                if !scene.nodes[i].container {
                    if !locks.w_locked[i] {
                        r.w = base_sizes[i].x;
                    }
                    if !locks.h_locked[i] {
                        r.h = base_sizes[i].y;
                    }
                }
            }
            grow_port_perimeters(
                scene,
                &requests2,
                &mut rects,
                &locks.w_locked,
                &locks.h_locked,
                o,
            )?;
            let mut grew = false;
            for (i, (ow, oh)) in prev_dims.into_iter().enumerate() {
                if (rects[i].w - ow).abs() > 1e-6 || (rects[i].h - oh).abs() > 1e-6 {
                    grew = true;
                    if !scene.nodes[i].container {
                        min_spans[i] = (
                            base_sizes[i].x.max(rects[i].w),
                            base_sizes[i].y.max(rects[i].h),
                        );
                    } else {
                        min_spans[i].0 = min_spans[i].0.max(rects[i].w);
                        min_spans[i].1 = min_spans[i].1.max(rects[i].h);
                    }
                }
            }
            requests = requests2;
            if grew {
                stub_sides = build_stub_sides(&requests);
                let env2 = Stage1bEnv {
                    corridors: input.corridors,
                    scene,
                    o,
                    spacing,
                    requests: &requests,
                    plan_hints,
                    pins,
                    relatives,
                    w_locked: &locks.w_locked,
                    h_locked: &locks.h_locked,
                    previous: None,
                    stub_sides: &stub_sides,
                    ancestry: &ancestry,
                    postorder,
                };
                solve_stage1b(&env2, &mut rects, &min_spans, free_gap)?;
            }
        } else if branches && scene.edges.len() >= n {
            // Fitting a second lane can reorder adjacent leaves
            // without changing sides. Follow the projected rows so
            // the nested turns stay disjoint.
            requests = requests2;
        }
    }

    let mut out = Layout {
        solved_nodes: n,
        shape_search_states: if o.shape_budget > 0 {
            total_states.min(o.shape_budget)
        } else {
            0
        },
        ..Default::default()
    };
    for (i, node) in scene.nodes.iter().enumerate() {
        out.nodes.insert(node.id.clone(), rects[i]);
    }
    let is_star_fan = n > 2 && scene.edges.len() + 1 == n && fans::hub(scene).is_some();
    let bundle = concept_sides.is_some() && (is_star_fan || branches);
    // Independent facing-port snaps can pull the center pair of an
    // even fan off its row. Allocate the whole bundle together.
    assign_ports(
        scene,
        o,
        &requests,
        &rects,
        pins,
        if bundle {
            PortAlignment::Bundle
        } else if previous.is_none() {
            PortAlignment::Facing
        } else {
            PortAlignment::Retained
        },
        &mut out,
    )?;
    let coordinated_fan = bundle && crate::routing::coordinate_fan(scene, o, &mut out);
    if !coordinated_fan {
        crate::routing::route_all(scene, o, previous, &mut out)?;
        crate::routing::nudge_channels(scene, o, &mut out);
    }

    let has_route_ann = scene.edges.iter().any(|e| {
        effective_annotations(scene, &e.id, &e.annotations, o.variant.as_deref())
            .iter()
            .any(|a| a.name == "route")
    });
    let has_nn_return = scene.edges.iter().enumerate().any(|(i, e)| {
        out.ports
            .get(&port_key(e, true))
            .is_some_and(|pa| pa.side == Side::N)
            && out
                .ports
                .get(&port_key(e, false))
                .is_some_and(|pb| pb.side == Side::N)
            && scene.edges[..i].iter().any(|other| {
                other.source.node == e.target.node && other.target.node == e.source.node
            })
    });
    let coordinated_loops = (concept_sides.is_some() || (has_nn_return && !has_route_ann))
        && crate::routing::coordinate_outer_routes(scene, o, &mut out);

    Ok((out, coordinated_fan, coordinated_loops))
}

/// Size required by the text, explicit ports and authored constraints,
/// before the router asks for additional attachment slots.
pub(crate) fn intrinsic_sizes(scene: &SceneGraph, o: &LayoutOptions) -> Result<Vec<Point>, Error> {
    let annotations: Vec<_> = scene
        .nodes
        .iter()
        .map(|n| effective_annotations(scene, &n.id, &n.annotations, o.variant.as_deref()))
        .collect();
    compute_base_sizes(scene, &parse_pin_locks(&annotations, o)?, o)
}

fn drawing_defects(scene: &SceneGraph, o: &LayoutOptions, l: &Layout) -> [usize; 6] {
    let (crossings, overlaps, _, _) = crate::routing::route_crossings_and_overlaps(scene, l);
    let [interrupted, leaders, detached] = crate::labels::caption_defects(l);
    [
        crossings,
        overlaps,
        interrupted,
        leaders,
        detached,
        micro_jogs(o, l),
    ]
}

fn micro_jogs(o: &LayoutOptions, l: &Layout) -> usize {
    let minimum = o.minimum_jog() - 1e-6;
    l.routes
        .values()
        .map(|r| crate::labels::interior_micro_jog_count(&r.points, minimum))
        .sum()
}

fn layout_pass(
    scene: &SceneGraph,
    options: &LayoutOptions,
    previous: Option<&Layout>,
    spacing: f64,
    packing: Packing,
    sizing: Sizing<'_>,
) -> Result<Layout, Error> {
    let o = options;
    validate_model(scene, o)?;
    // Build each semantic entity key once. Previously the global key serialized
    // all entities again, making a small container edit pay twice for the graph.
    let (entity_keys, cache_config) = query_keys(scene, options);
    let cache_key = "entity-geometry-v1".to_string();
    if let Some(prior) = previous.filter(|p| {
        p.cache_key == cache_key && p.cache_config == cache_config && p.entity_keys == entity_keys
    }) {
        let mut cached = prior.clone();
        cached.reused_routes = cached.routes.len();
        cached.solved_nodes = 0;
        cached.stability = StabilityMetrics::default();
        refresh_labels(scene, &mut cached);
        if validate(scene, &cached, o).is_ok() {
            return Ok(cached);
        }
        // The semantic key matched but the cached geometry was damaged.
        // Do not feed that same layout back into the incremental solver.
        return layout_pass(scene, options, None, spacing, packing, sizing);
    }
    if let Some(prior) = previous.filter(|p| p.cache_config == cache_config)
        && let Some(mut local) = local_query(scene, options, prior, &entity_keys)
    {
        local.cache_key = cache_key;
        local.cache_config = cache_config;
        local.entity_keys = entity_keys;
        return Ok(local);
    }
    let n = scene.nodes.len();
    if n == 0 {
        return Ok(Layout::default());
    }

    let annotations: Vec<Vec<Annotation>> = scene
        .nodes
        .iter()
        .map(|node| effective_annotations(scene, &node.id, &node.annotations, o.variant.as_deref()))
        .collect();
    let locks = parse_pin_locks(&annotations, o)?;
    let base_sizes = match sizing {
        Sizing::Plane(sizes) => sizes.to_vec(),
        _ => measure_nodes(scene, &locks, o, matches!(sizing, Sizing::Roomy))?,
    };

    let input = CandidateInput {
        corridors: &Corridors::new(scene, o),
        scene,
        options: o,
        annotations: &annotations,
        locks: &locks,
        base_sizes: &base_sizes,
        plan: None,
        previous,
        spacing,
        packing,
    };
    let fresh = previous.is_none() && !locks.has_pos_pin;
    if locks.has_pos_pin
        && previous.is_none()
        && o.explore_candidates
        && o.shape_budget > 0
        && matches!(sizing, Sizing::Minimum)
        && let Some(mut fan) = fans::pinned(scene, &annotations, o)
    {
        fan.cache_key = cache_key;
        fan.cache_config = cache_config;
        return Ok(fan);
    }
    let can_arrange = fresh && o.explore_candidates && o.shape_budget != 0;
    let graph = if can_arrange {
        crate::presentation::eligible(scene, &base_sizes, o, spacing, false)
    } else {
        None
    };
    let project = |seed| {
        let result = finish_candidate(
            &input,
            seed,
            &vec![(None, None); n],
            &vec![(None, None); n],
            &[],
        )
        .ok()?;
        validate_geometry(scene, &result.0, o).ok()?;
        Some(result)
    };
    use crate::presentation::Comparison;
    let mut comparison = Comparison::None;
    let structured = graph
        .as_ref()
        .and_then(|g| g.arrange(scene))
        .or_else(|| {
            if can_arrange && o.max_layer_width == 0 {
                crate::presentation::port_fan(scene, &base_sizes, o, spacing, None)
            } else {
                None
            }
        })
        .and_then(|mut seed| {
            let choice = std::mem::take(&mut seed.comparison);
            let result = project(seed)?;
            if n <= 16
                && scene.edges.len() <= 3 * n
                && scene.relations.is_empty()
                && !matches!(sizing, Sizing::Plane(_))
                && let Some(g) = &graph
            {
                comparison = if g.coupled_branches() {
                    Comparison::CoupledBranches
                } else {
                    choice
                };
            }
            Some(result)
        });
    let compact = graph.as_ref().filter(|_| {
        structured.is_none()
            && scene.relations.is_empty()
            && (5..=24).contains(&n)
            && (n..=3 * n).contains(&scene.edges.len())
    });
    let mut second_plan = None;
    let mut other_states = 0;
    let (mut out, mut coordinated_fan, mut coordinated_loops) = if let Some(result) = structured {
        result
    } else if fresh {
        // A single cyclic component can otherwise exhaust the budget on
        // permutations of its own nodes before we compare whole drawings.
        let local;
        let options = if compact.is_some() && o.shape_budget >= 4 * n * n {
            local = LayoutOptions {
                shape_budget: o.shape_budget / 4,
                ..o.clone()
            };
            &local
        } else {
            o
        };
        let input = CandidateInput { options, ..input };
        let all_plans = crate::topology::candidates(scene, &base_sizes, options);
        let mut plans: Vec<_> = all_plans
            .iter()
            .filter(|p| candidate_compatible_with_relations(scene, p))
            .collect();
        if plans.is_empty() {
            plans.extend(all_plans.first());
        }
        if spacing > 1.0 {
            plans.truncate(1);
        }
        if plans.len() <= 1 {
            solve_candidate_layout(&CandidateInput {
                plan: plans.first().copied(),
                ..input
            })?
        } else {
            let mut best: Option<(f64, (Layout, bool, bool))> = None;
            let mut first_err = None;
            let mut explored = 0;
            for plan in plans {
                let trial = solve_candidate_layout(&CandidateInput {
                    plan: Some(plan),
                    ..input
                })
                .and_then(|result| {
                    validate_geometry(scene, &result.0, o)?;
                    Ok(result)
                });
                match trial {
                    Ok(result) => {
                        // Plans can share a topology search. Retain its high
                        // water mark even if a cheaper plan wins the preview.
                        explored = explored.max(result.0.shape_search_states);
                        let score = score_candidate_preview(scene, o, plan, &result.0);
                        // A preview only estimates caption space. Preserve the
                        // first plan under a sub-grid difference.
                        if best
                            .as_ref()
                            .is_none_or(|(prev, _)| score < *prev - o.weights.length.max(1e-6))
                        {
                            second_plan = best.replace((score, result));
                        } else if second_plan.as_ref().is_none_or(|(prev, _)| score < *prev) {
                            second_plan = Some((score, result));
                        }
                    }
                    Err(e) => {
                        first_err.get_or_insert(e);
                    }
                }
            }
            let (score, mut result) = best.ok_or_else(|| {
                first_err.unwrap_or_else(|| Error::Layout("no feasible candidate layout".into()))
            })?;
            // A single label can reverse the order of two close previews.
            second_plan = second_plan.filter(|(cost, _)| *cost <= score + o.weights.pill);
            other_states = explored - result.0.shape_search_states;
            result.0.shape_search_states = explored;
            result
        }
    } else {
        solve_candidate_layout(&input)?
    };

    let score = |layout: &mut Layout, incumbent: f64, crossings: usize| {
        let Ok(labels) = crate::labels::place(scene, o, layout) else {
            return f64::INFINITY;
        };
        layout.labels = labels;
        let cost = routing_cost(scene, o, layout);
        // Opening a crowded lane can remove both the obstruction and
        // the leader it forced. Credit both when deciding whether the
        // trial is close enough to warrant reflow.
        let mut recoverable = 0.;
        let mut leaders = 0.;
        for p in &layout.labels {
            if crate::labels::interrupted(layout, p) {
                recoverable += energy::interruption_cost(o);
                leaders += leader_cost(o, p);
            }
        }
        if crossings > 0
            && leaders > 0.
            && crate::routing::route_crossings_and_overlaps(scene, layout).0 < crossings
        {
            recoverable += leaders;
        }
        if fresh && recoverable > 0. && cost - recoverable < incumbent {
            fit_short_captions(scene, o, layout, true);
            routing_cost(scene, o, layout)
        } else {
            cost
        }
    };
    let align = |drawing: &mut Layout, cost| {
        if let Some(mut trial) = crate::routing::separate_facing_turns(scene, o, drawing)
            && validate_geometry(scene, &trial, o).is_ok()
            && score(&mut trial, cost, 0) < routing_cost(scene, o, drawing) - 1e-6
            && trial.labels.iter().filter(|lb| lb.callout).count()
                <= drawing.labels.iter().filter(|lb| lb.callout).count()
            && crate::labels::placements_clear(scene, &trial)
        {
            *drawing = trial;
        }
    };
    let defects = |l: &Layout| drawing_defects(scene, o, l);
    let finish = |drawing: &mut Layout, cost: f64| {
        crate::routing::improve_attachments(scene, o, drawing, Some(cost));
        fit_short_captions(scene, o, drawing, true);
        align(drawing, cost);
    };
    if let Some(g) = compact {
        let (crossings, overlaps, _, _) = crate::routing::route_crossings_and_overlaps(scene, &out);
        let mut bends = 0;
        let mut detour = false;
        for e in &scene.edges {
            if e.source.node == e.target.node {
                continue;
            }
            let p = crate::routing::coalesced(&out.routes[&e.id].points);
            if let (Some(a), Some(b)) = (p.first(), p.last()) {
                bends += p.len().saturating_sub(2);
                let length = p.windows(2).map(|w| w[0].distance(w[1])).sum::<f64>();
                detour |= length > 2. * a.manhattan_distance(*b).max(2. * o.stub);
            }
        }
        let mut best = score(&mut out, f64::INFINITY, 0);
        let mut alternate = second_plan.map(|(_, (mut trial, fan, loops))| {
            let cost = score(&mut trial, best, 0);
            (cost, trial, fan, loops)
        });
        let frame = crate::render::bounds(scene, &out);
        // Even a crossing-free candidate can collapse into a strip with
        // unreadable captions when fit to the requested viewport.
        let (w, h) = o.page_axes(frame);
        let strip = w.max(h) > PAGE_HEIGHT && w.max(h) > 1.6 * w.min(h);
        let needs_search = crossings > 0
            || overlaps > 0
            || bends > 2 * scene.edges.len()
            || strip
            || detour
            || !best.is_finite()
            || out.labels.iter().any(|l| {
                l.callout || crate::labels::interrupted(&out, l) || crate::labels::detached(&out, l)
            });
        if needs_search {
            use crate::presentation::SearchRound::{Shuffle, Walk};
            // Keep the original share for each descent. Reserve provably
            // dominated swaps for a separate round on the finished layout.
            let mut saved = 0;
            for round in [Walk, Shuffle] {
                let repair = round == Shuffle;
                if repair
                    && best.is_finite()
                    && matches!(
                        crate::routing::route_crossings_and_overlaps(scene, &out),
                        (0, 0, _, _)
                    )
                {
                    break;
                }
                let prior_states = out.shape_search_states;
                let (alternatives, pruned) = g.compact(
                    o.shape_budget.saturating_sub(prior_states + saved),
                    round,
                    if round == Walk { other_states } else { 0 },
                );
                saved += pruned;
                let examined = alternatives.first().map_or(0, |a| a.search_states);
                for (index, seed) in alternatives.into_iter().enumerate() {
                    if best.is_finite()
                        && (repair
                            || (index >= 3 && best < o.weights.bend * scene.edges.len() as f64))
                        && !out
                            .labels
                            .iter()
                            .any(|l| l.callout || crate::labels::interrupted(&out, l))
                        && matches!(
                            crate::routing::route_crossings_and_overlaps(scene, &out),
                            (0, 0, _, _)
                        )
                    {
                        break;
                    }
                    if let Some((mut trial, fan, loops)) = project(seed) {
                        let cost = score(&mut trial, best, 0);
                        // Keep one close alternative. A different port can
                        // remove a dogleg during attachment refinement.
                        let candidate = (cost, trial, fan, loops);
                        let runner_up = if cost < best - 1e-6 {
                            let old = (best, out, coordinated_fan, coordinated_loops);
                            (best, out, coordinated_fan, coordinated_loops) = candidate;
                            old
                        } else {
                            candidate
                        };
                        if runner_up.0.is_finite()
                            && runner_up.0 <= best + 2. * o.weights.bend
                            && runner_up.1.nodes != out.nodes
                            && alternate.as_ref().is_none_or(|p| runner_up.0 < p.0 - 1e-6)
                        {
                            alternate = Some(runner_up);
                        }
                    }
                }
                out.shape_search_states = prior_states + examined;
            }
        }
        // A free port move can already remove the last crossing. Compare
        // fully attached drawings before changing a successful order.
        if best.is_finite() {
            let initial = best;
            finish(&mut out, best);
            best = routing_cost(scene, o, &out);
            if let Some((cost, mut trial, fan, loops)) = alternate
                && cost <= initial + 2. * o.weights.bend
            {
                finish(&mut trial, cost);
                // Give both finalists the chance to clear a cramped
                // crossing before deciding which order to discard.
                if crate::routing::route_crossings_and_overlaps(scene, &trial).0 > 0 {
                    crate::routing::space_crossings(scene, o, &mut trial);
                    crate::routing::space_crossings(scene, o, &mut out);
                    best = routing_cost(scene, o, &out);
                }
                let energy = routing_cost(scene, o, &trial);
                if energy < best - 1e-6
                    && defects(&trial)
                        .into_iter()
                        .zip(defects(&out))
                        .all(|(a, b)| a <= b)
                    && crate::labels::placements_clear(scene, &trial)
                    && validate_geometry(scene, &trial, o).is_ok()
                {
                    trial.shape_search_states = out.shape_search_states;
                    (out, coordinated_fan, coordinated_loops) = (trial, fan, loops);
                    best = energy;
                }
            }
        }
        let mut current = defects(&out);
        let turns = |l: &Layout| {
            l.routes
                .values()
                .map(|r| crate::routing::coalesced(&r.points).len().saturating_sub(2))
                .sum::<usize>()
        };
        use crate::presentation::SearchRound;
        // A circuitous drawing can be free of crossings. Spend leftover
        // states on simpler alternatives while the average connector
        // still turns at least once.
        let settled = |drawing: &Layout| turns(drawing) < scene.edges.len();
        let mut tried_repair = false;
        let mut shuffled = 0;
        for round in [
            SearchRound::Refine,
            SearchRound::Restart,
            SearchRound::Shuffle,
            SearchRound::Banks,
            SearchRound::Walk,
        ] {
            // Repeated arrivals can leave every branch in one tall column.
            // Only spend spare states on another order if the column is
            // still taller than two pages and has room to grow sideways.
            // Near the target aspect ratio, keep the states for reflow.
            let reorder = matches!(round, SearchRound::Shuffle | SearchRound::Banks);
            let min_scale = if reorder {
                if !matches!(sizing, Sizing::Automatic) || fans::hub(scene).is_none() {
                    continue;
                }
                let b = crate::render::bounds(scene, &out);
                let (w, h) = o.page_axes(b);
                if h <= 2. * PAGE_HEIGHT || h <= 1.25 * w {
                    continue;
                }
                // A third column can remove many bends at the expense
                // of already small type. Give every proposal the same
                // page-fit threshold, even if an early one beats it.
                o.page_scale(b)
            } else {
                0.
            };
            // Where attachment alone left an expensive drawing, try
            // the unused walk only after the ordinary refinement.
            if round == SearchRound::Walk {
                if needs_search
                    || best < o.weights.bend * scene.edges.len() as f64
                    || 2 * turns(&out) < scene.edges.len()
                {
                    break;
                }
            } else if best.is_finite() && current == [0; 6] && settled(&out) {
                continue;
            }
            let prior = out.shape_search_states;
            // Preserve the planned cooling schedule just as in the first
            // walk. The descent still has to pay for every unpruned swap
            // from the remaining budget. Restarts use only actual savings.
            let reserve = match round {
                SearchRound::Refine => other_states,
                SearchRound::Banks => shuffled,
                _ => 0,
            };
            let (extra, _) = g.compact(o.shape_budget.saturating_sub(prior), round, reserve);
            let examined = extra.first().map_or(0, |a| a.search_states);
            if round == SearchRound::Shuffle {
                shuffled = examined;
            }
            for mut seed in extra {
                if round == SearchRound::Banks {
                    // On a three-column plan incoming stems can occupy
                    // both sides of a vertical pair. Open up the rows
                    // before projecting ports and placing their captions.
                    for r in &mut seed.rects {
                        r.y *= 4. / 3.;
                    }
                }
                let Some((mut trial, fan, loops)) = project(seed) else {
                    continue;
                };
                let cost = score(&mut trial, best, current[0]);
                let close = cost >= best - 1e-6;
                if close {
                    // A candidate with one residual crossing can still win
                    // after attachment repair. Allow for a dogleg and
                    // a crossing with half the desired clearance.
                    if tried_repair
                        || current[0] == 0
                        || !cost.is_finite()
                        || cost > best + 2. * o.weights.bend + 0.25 * o.weights.crossing
                        || defects(&trial)[0] > 1
                    {
                        continue;
                    }
                    tried_repair = true;
                }
                finish(&mut trial, cost);
                if close {
                    crate::routing::space_crossings(scene, o, &mut trial);
                    crate::routing::reduce_crossings(scene, o, &mut trial);
                }
                let cost = routing_cost(scene, o, &trial);
                let after = defects(&trial);
                // Extra rounds are for resolving visible problems. A
                // narrower frame alone need not justify extra corners.
                if !reorder
                    && round != SearchRound::Refine
                    && after == current
                    && best.is_finite()
                    && turns(&trial) >= turns(&out)
                {
                    continue;
                }
                // Reflow can repair a crowded label once there are two
                // banks. Require a large gain and simpler routes. If a
                // caption is obstructed, leave at most one leader to
                // repair before carrying the plan into that pass.
                let reflow = round == SearchRound::Shuffle
                    && cost < best * 0.75
                    && after[..2] == [0, 0]
                    && (after[2] == 0 || after[3] <= 1)
                    && after[5] <= current[5]
                    && turns(&trial) < turns(&out);
                if cost < best - 1e-6
                    && (!reorder || o.page_scale(crate::render::bounds(scene, &trial)) >= min_scale)
                    && (!best.is_finite()
                        || reflow
                        || after.iter().zip(current).all(|(&a, b)| a <= b))
                {
                    (out, coordinated_fan, coordinated_loops) = (trial, fan, loops);
                    current = after;
                    best = cost;
                    if current == [0; 6] && settled(&out) {
                        break;
                    }
                }
            }
            out.shape_search_states = prior + examined;
        }
    }
    if compact.is_some() || matches!(comparison, Comparison::CoupledBranches) {
        let current = defects(&out);
        if current[5] > 0 {
            let mut best = routing_cost(scene, o, &out);
            // Both port faces can be full. Try either endpoint of the
            // first short dogleg, starting each move on the same drawing.
            for e in &scene.edges {
                let p = crate::routing::coalesced(&out.routes[&e.id].points);
                if e.source.node == e.target.node
                    || p.len() != 4
                    || p[1].distance(p[2]) >= o.minimum_jog() - 1e-6
                {
                    continue;
                }
                let mut replacement = None;
                let dx = p[2].x - p[1].x;
                let dy = p[2].y - p[1].y;
                for (id, x, y) in [(&e.source.node, dx, dy), (&e.target.node, -dx, -dy)] {
                    let Some(mut trial) = crate::routing::shift_endpoint(scene, o, &out, id, x, y)
                    else {
                        continue;
                    };
                    if validate_geometry(scene, &trial, o).is_err() {
                        continue;
                    }
                    let cost = score(&mut trial, best, 0);
                    if cost < best - 1e-6 && crate::labels::placements_clear(scene, &trial) {
                        let after = defects(&trial);
                        if after[5] < current[5] && after.iter().zip(current).all(|(&a, b)| a <= b)
                        {
                            replacement = Some(trial);
                            best = cost;
                        }
                    }
                }
                if let Some(trial) = replacement {
                    out = trial;
                }
                break;
            }
        }
    }
    let mut edge_annotations = false;
    let routed = scene.edges.iter().any(|e| {
        let rules = effective_annotations(scene, &e.id, &e.annotations, o.variant.as_deref());
        edge_annotations |= !rules.is_empty();
        rules.iter().any(|a| a.name == "route")
    });
    let has_hard_geometry = routed
        || annotations.iter().flatten().any(|a| a.name == "pin")
        || scene.relations.iter().any(|r| r.gap_grid.is_some());
    if out.labels.is_empty() {
        out.labels = match crate::labels::place(scene, o, &out) {
            Ok(labels) => labels,
            Err(Error::Layout(message)) if message.starts_with("no feasible label position") => {
                if previous.is_none() && spacing < 2.25 && !has_hard_geometry {
                    // Caption space is part of fresh layout feasibility. Retry with
                    // more whitespace rather than rejecting an unconstrained graph.
                    return layout_pass(scene, options, None, spacing * 1.5, packing, sizing);
                }
                crate::labels::place_with_fallback(scene, o, &out)?
            }
            Err(error) => return Err(error),
        };
    }
    let adjust = compact.is_none()
        && previous.is_none()
        && o.explore_candidates
        && o.shape_budget != 0
        && !edge_annotations;
    if adjust
        && n <= 64
        && scene
            .nodes
            .iter()
            .all(|n| !n.container && n.parent.is_none() && n.ports.is_empty())
    {
        fit_short_captions(scene, o, &mut out, fresh && !has_hard_geometry);
        // A position pin locks the box. Unconstrained endpoints may
        // still meet on a common track if their centers remain fixed.
        if locks.has_pos_pin
            && scene.edges.iter().all(|e| {
                e.source.constraint == PortConstraint::Free
                    && e.target.constraint == PortConstraint::Free
            })
        {
            align(&mut out, f64::INFINITY);
        }
    }
    let grouped = adjust && fresh && !has_hard_geometry && scene.nodes.iter().any(|n| n.container);
    if grouped && n <= 64 {
        let mut trial = out.clone();
        let cost = routing_cost(scene, o, &out);
        crate::routing::improve_attachments(scene, o, &mut trial, Some(cost));
        fit_short_captions(scene, o, &mut trial, false);
        if crate::labels::caption_defects(&trial) <= crate::labels::caption_defects(&out)
            && routing_cost(scene, o, &trial) < cost - 1e-6
            && crate::labels::placements_clear(scene, &trial)
            && validate_geometry(scene, &trial, o).is_ok()
        {
            out = trial;
        }
    }
    if !coordinated_fan && !coordinated_loops {
        crate::labels::polish_channels(scene, o, &mut out);
    }
    // The continuous channel shifts can move a crossing back over the
    // arrowhead. Check the actual final channels before building zones.
    if compact.is_some() && crate::routing::route_crossings_and_overlaps(scene, &out).0 > 0 {
        crate::routing::space_crossings(scene, o, &mut out);
    }
    if compact.is_some() || (grouped && n <= 64) {
        crate::routing::reduce_crossings(scene, o, &mut out);
    }
    if grouped && n <= 128 {
        if n <= 64 {
            crate::routing::groups::shorten_pair(scene, o, &mut out);
        }
        crate::routing::groups::space_walls(scene, o, &mut out);
        if packing == Packing::Normal
            && n <= 32
            && o.shape_budget >= 3
            && scene.nodes.iter().all(|n| n.ports.is_empty())
        {
            let mut current = defects(&out);
            // Only revisit a constrained channel if the final routes still
            // have a visible defect. Compare complete, validated drawings.
            for candidate in [Packing::Open, Packing::Reverse] {
                if current == [0; 6] {
                    break;
                }
                let Ok(trial) = layout_pass(scene, o, None, spacing, candidate, sizing) else {
                    continue;
                };
                let after = defects(&trial);
                if after == current || after.iter().zip(current).any(|(&a, b)| a > b) {
                    continue;
                }
                let cost = energy::evaluate(scene, o, &out).total();
                // Give a clear drawing a little more room. The viewport
                // penalty rises sharply at small text sizes and can
                // otherwise prefer a label beside the wrong arrow.
                let allowance = if after == [0; 6] {
                    (cost * 0.15).min(o.weights.crossing * 0.5)
                } else {
                    0.
                };
                if energy::evaluate(scene, o, &trial).total() < cost + allowance {
                    current = after;
                    out = trial;
                }
            }
        }
    }
    if let Some(prior) = previous {
        out.stability = stability(scene, prior, &out);
    }
    // Compare finished drawings at the type scale the export will use.
    // A one-pixel increase can move a candidate over a fit threshold.
    let fit_type = |l: &mut Layout| {
        if matches!(sizing, Sizing::Automatic | Sizing::Reflow { .. }) {
            typography::fit(scene, o, l);
        }
    };
    fit_type(&mut out);
    // Keep authored geometry and the cache's clean components fixed.
    // Stacked planes reserve corridors for links that do not exist yet.
    if o.explore_candidates
        && o.shape_budget != 0
        && o.polish_steps != 0
        && (2..=64).contains(&n)
        && (1..=128).contains(&scene.edges.len())
        && !has_hard_geometry
        && !edge_annotations
        && !matches!(sizing, Sizing::Plane(_))
        && out.reused_routes == 0
        && previous.is_none_or(|_| out.stability.squared_drift > 1e-6)
    {
        energy::relax(scene, o, previous, &mut out);
        fit_type(&mut out);
    }
    // Price fully routed alternatives, including their actual caption and
    // port positions. Protect page fit when shortening a tree or a bundle.
    // Compare type against the same starting layout for every proposal.
    // An intermediate winner may switch between normal and enlarged type.
    let fitted = |l: &Layout| l.reading_size() * o.page_scale(crate::render::bounds(scene, l));
    let initial_size = fitted(&out);
    let consider = |out: &mut Layout, mut trial: Layout| {
        let current = routing_cost(scene, o, out);
        let cost = score(&mut trial, current, 0);
        // Try attachment repair within one crossing of the incumbent.
        if cost >= current + o.weights.crossing {
            return;
        }
        finish(&mut trial, cost);
        // A side caption on the short vertical part of a dogleg can look
        // closer to a neighboring shaft. Try space for one line of text
        // before discarding an otherwise cleaner drawing.
        if let Some(mut opened) = open_vertical_caption(scene, &trial)
            && validate_geometry(scene, &opened, o).is_ok()
            && score(&mut opened, current, 0) < routing_cost(scene, o, &trial) - 1e-6
        {
            let [interruptions, leaders, detached] = crate::labels::caption_defects(&trial);
            let [i, l, d] = crate::labels::caption_defects(&opened);
            if i <= interruptions && l <= leaders && d < detached {
                trial = opened;
            }
        }
        fit_type(&mut trial);
        if o.polish_steps != 0 {
            energy::relax(scene, o, None, &mut trial);
            fit_type(&mut trial);
        }
        let best = energy::evaluate(scene, o, out);
        let work = energy::evaluate(scene, o, &trial);
        if let Sizing::Reflow { direction_limit } = sizing
            && work.direction > direction_limit
        {
            return;
        }
        if work.total() < best.total() - 1e-6
            && (matches!(comparison, Comparison::CoupledBranches)
                || work.frame <= best.frame + 1e-6
                || fitted(&trial) >= initial_size - 1e-6)
            && defects(&trial)
                .into_iter()
                .zip(defects(out))
                .all(|(a, b)| a <= b)
            && crate::labels::placements_clear(scene, &trial)
            && validate_geometry(scene, &trial, o).is_ok()
        {
            trial.shape_search_states = out.shape_search_states;
            *out = trial;
        }
    };
    let compare_ranked = match &comparison {
        // Centering a transfer node between splits can give every branch two turns.
        Comparison::CoupledBranches => true,
        Comparison::DeepTree => {
            // Preserve the hierarchy if it already fits the requested orientation.
            let b = crate::render::bounds(scene, &out);
            let (w, h) = o.page_axes(b);
            b.w < b.h && w < h
        }
        _ => false,
    };
    if compare_ranked && out.shape_search_states < o.shape_budget {
        let options = LayoutOptions {
            explore_candidates: false,
            shape_budget: o.shape_budget - out.shape_search_states,
            ..o.clone()
        };
        let plans = crate::topology::candidates(scene, &base_sizes, &options);
        if let Some(plan) = plans.first()
            && let Ok((trial, _, _)) = solve_candidate_layout(&CandidateInput {
                plan: Some(plan),
                options: &options,
                ..input
            })
        {
            out.shape_search_states += trial.shape_search_states;
            if validate_geometry(scene, &trial, o).is_ok() {
                consider(&mut out, trial);
            }
        }
        // Give a wider hierarchy the same chance as the vertical one.
        // Only spend the last bit of row spacing after choosing the plan.
        if fresh && matches!(comparison, Comparison::DeepTree) && o.polish_steps > 0 {
            energy::tighten_ranks(scene, o, &mut out);
            fit_type(&mut out);
        }
    } else if let (Comparison::Pipeline(pipeline), Some(g)) = (&comparison, &graph) {
        for balanced in [false, true] {
            if out.shape_search_states >= o.shape_budget {
                break;
            }
            if let Some(seed) = g.column_grid(pipeline, balanced) {
                out.shape_search_states += seed.search_states;
                if let Some((trial, _, _)) = project(seed) {
                    consider(&mut out, trial);
                }
            }
        }
    }
    let refine = scene.relations.is_empty() && !matches!(sizing, Sizing::Plane(_));
    if refine && can_arrange && coordinated_fan && (graph.is_some() || fans::fixed_face(scene)) {
        fans::straighten(scene, o, &mut out);
    }
    if refine && let Some(g) = &graph {
        fans::reach_leaves(scene, g, o, &mut out);
        // Keep one reading direction unless another arrangement buys
        // actual space at page fit. Compare the finished lettering too.
        if n <= 32
            && out.shape_search_states < o.shape_budget
            && let Some(seed) = g.grouped_arms(
                fans::direction_cost(scene, &out, o) > 0.
                    || (coordinated_fan && out.ports.values().any(|p| p.side == Side::N)),
                (coordinated_fan || scene.edges.len() >= n) && {
                    let b = crate::render::bounds(scene, &out);
                    let (w, h) = o.page_axes(b);
                    if scene.edges.len() >= n {
                        w > (1.6 * h).max(3. * PAGE_HEIGHT)
                    } else {
                        w > h.max(PAGE_HEIGHT)
                    }
                },
            )
        {
            out.shape_search_states += seed.search_states;
            if let Some((mut trial, true, _)) = project(seed)
                && score(&mut trial, f64::INFINITY, 0).is_finite()
            {
                trial.shape_search_states = out.shape_search_states;
                fit_short_captions(scene, o, &mut trial, true);
                fit_type(&mut trial);
                if o.polish_steps != 0 {
                    energy::relax(scene, o, None, &mut trial);
                }
                fans::straighten(scene, o, &mut trial);
                out.shape_search_states = trial.shape_search_states;
                if fans::prefer(scene, o, &out, &trial) {
                    out = trial;
                }
            }
        }
    }
    populate_zones(scene, &mut out, o.grid);
    out.cache_key = cache_key;
    out.cache_config = cache_config;
    out.entity_keys = entity_keys;
    validate_drawing(scene, &out, o)?;
    Ok(out)
}

fn open_vertical_caption(scene: &SceneGraph, l: &Layout) -> Option<Layout> {
    l.labels.iter().find_map(|label| {
        if label.horizontal || !crate::labels::detached(l, label) {
            return None;
        }
        let p = crate::routing::coalesced(&l.routes[&label.feature].points);
        if p.len() <= 2 {
            return None;
        }
        let run = p.windows(2).find(|s| {
            (s[0].x - s[1].x).abs() < 1e-6
                && crate::labels::box_to_point_dist(crate::spatial::span(s[0], s[1]), label.anchor)
                    < 1e-6
        })?;
        crate::routing::stretch_band(scene, l, false, (run[0].y + run[1].y) * 0.5, label.bounds.h)
    })
}

/// Projecting ports can leave a label across a neighboring lane. First try
/// moving those lanes together. For a short straight link we can also
/// stretch a column. Check constraints and the fitted score after reflow.
pub(crate) fn fit_short_captions(
    scene: &SceneGraph,
    o: &LayoutOptions,
    out: &mut Layout,
    can_stretch: bool,
) {
    let fit = |l: &Layout| o.page_extent(crate::render::bounds(scene, l));
    let needs_space = |l: &Layout, p: &crate::labels::LabelPlacement| {
        p.callout || crate::labels::interrupted(l, p) || crate::labels::detached(l, p)
    };
    let crowded: Vec<_> = out
        .labels
        .iter()
        .filter(|p| needs_space(out, p))
        .take(3)
        .map(|p| p.feature.clone())
        .collect();
    'caption: for feature in crowded {
        let Some(label) = out
            .labels
            .iter()
            .find(|p| p.feature == feature && needs_space(out, p))
        else {
            continue;
        };
        let Some(route) = out.routes.get(&label.feature) else {
            continue;
        };
        let p = crate::routing::coalesced(&route.points);
        let horizontal = !crate::labels::is_vertical_at_arc(&p, label.slide);
        let before = crate::labels::caption_defects(out);
        let acceptable = |trial: &mut Layout| {
            if validate_geometry(scene, trial, o).is_err() {
                return false;
            }
            let Ok(labels) = crate::labels::place(scene, o, trial) else {
                return false;
            };
            trial.labels = labels;
            let after = crate::labels::caption_defects(trial);
            after[0] <= before[0]
                && after[1] <= before[1]
                && after < before
                && crate::labels::placements_clear(scene, trial)
                && (fit(trial) <= 1.08 * fit(out)
                    || routing_cost(scene, o, trial) < routing_cost(scene, o, out) - 1e-6)
        };
        // A guard on one of two opposing transitions can be crowded
        // by a third wire. Try the other outside band without moving
        // either box or changing the underlying paths.
        let free = |e: &Edge| {
            e.source.node != e.target.node
                && [&e.source, &e.target]
                    .iter()
                    .all(|p| p.port.is_none() && p.constraint == PortConstraint::Free)
                && crate::routing::coalesced(&out.routes[&e.id].points).len() == 2
                && effective_annotations(scene, &e.id, &e.annotations, o.variant.as_deref())
                    .is_empty()
        };
        if let Some(a) = scene.edge(&feature).filter(|e| free(e))
            && let Some(b) = scene.edges.iter().find(|b| {
                b.source.node == a.target.node && b.target.node == a.source.node && free(b)
            })
        {
            let mut trial = out.clone();
            for (from, to) in [(a, b), (b, a)] {
                let mut points = out.routes[&from.id].points.clone();
                points.reverse();
                trial.routes.get_mut(&to.id).unwrap().points = points;
                for start in [true, false] {
                    let key = port_key(to, start);
                    let mut port = out.ports[&port_key(from, !start)].clone();
                    port.key.clone_from(&key);
                    trial.ports.insert(key, port);
                }
            }
            if acceptable(&mut trial) {
                *out = trial;
                continue;
            }
            // After a swap the shorter caption can still face the last
            // leg of a third arrow. Slide that elbow up to its stub and
            // try the same port assignment again.
            if !horizontal
                && let Some(e) = scene
                    .edges
                    .iter()
                    .find(|e| crate::labels::blocks_mark(&out.routes[&e.id], label))
                && let Some(mut shifted) = crate::routing::extend_return(scene, o, &trial, e, true)
                && acceptable(&mut shifted)
            {
                *out = shifted;
                continue;
            }
            // A neighboring label may fill the space on the far side.
            // Open a strip just inside one port so the two arrows have
            // space for both labels without splitting a nearby box.
            if can_stretch && !horizontal && label.callout {
                let dy = (p[1].y - p[0].y).signum() * o.margin * 0.5;
                for cut in [p[0].y + dy, p[1].y - dy] {
                    if let Some(mut wider) =
                        crate::routing::stretch_band(scene, &trial, false, cut, 2. * o.stub)
                        && acceptable(&mut wider)
                        && routing_cost(scene, o, &wider) < routing_cost(scene, o, out)
                    {
                        *out = wider;
                        continue 'caption;
                    }
                }
            }
        }
        // If a narrow gap clears the dot but leaves the stem obstructed,
        // still try moving the entire caption to the opposite side.
        use crate::routing::CaptionBand::{BehindMark, Inline, Opposite, Same};
        for band in [Same, BehindMark, Opposite] {
            if let Some(mut trial) =
                crate::routing::open_caption_band(scene, o, out, label, horizontal, band)
                && acceptable(&mut trial)
            {
                *out = trial;
                continue 'caption;
            }
        }
        // A return with two short stubs has a much longer middle run.
        // A small shift of the neighboring return can clear enough space
        // for a centered caption without moving either endpoint.
        if let [a, b, c, d] = p.as_slice()
            && horizontal
            && (b.x - c.x).abs() < 1e-6
            && (a.x - b.x) * (d.x - c.x) > 0.
            && b.distance(*c) >= label.bounds.h + 2. * o.stub
        {
            let band = Inline {
                at: Point::new(b.x, (b.y + c.y) / 2.),
                reverse: a.x > b.x,
            };
            if let Some(mut trial) =
                crate::routing::open_caption_band(scene, o, out, label, false, band)
                && acceptable(&mut trial)
                && routing_cost(scene, o, &trial) < routing_cost(scene, o, out)
            {
                *out = trial;
                continue 'caption;
            }
        }
        // A pinned drawing can move a free lane but its node and port
        // coordinates must remain untouched.
        if !can_stretch {
            continue;
        }
        let stretch = |x_axis: bool, cut: f64, extra: f64| {
            let mut trial = crate::routing::stretch_band(scene, out, x_axis, cut, extra)?;
            acceptable(&mut trial).then_some(trial)
        };

        if p.len() == 2 {
            // A crossing or elbow can divide a long segment into two short
            // runs. Keep the stubs attached and try room for one caption on
            // either end, even if the whole segment is already wide enough.
            let along = |p: Point| if horizontal { p.x } else { p.y };
            let size = if horizontal {
                label.bounds.w
            } else {
                label.bounds.h
            };
            let (a, b) = (along(p[0]), along(p[1]));
            let (lo, hi) = (a.min(b), a.max(b));
            let gap = size + 2. * o.margin;
            // A long run may be just a few pixels short of a clear
            // stretch on either side of an elbow. Try one smaller
            // expansion before inserting a whole caption of whitespace.
            let small = if label.callout {
                (2. * o.stub).min(gap)
            } else if crate::labels::detached(out, label) {
                gap * 0.4
            } else {
                0.
            };
            for (cut, extra) in [
                (
                    (lo + hi) * 0.5,
                    size + if crate::labels::detached(out, label) {
                        o.margin
                    } else {
                        2. * o.stub
                    } - (hi - lo),
                ),
                ((lo + hi) * 0.5, small),
                (lo + o.stub, small),
                (hi - o.stub - 1e-4, small),
                (lo + o.stub, gap),
                (hi - o.stub - 1e-4, gap),
            ] {
                if extra > 0.
                    && cut > lo
                    && cut < hi
                    && let Some(trial) = stretch(horizontal, cut, extra)
                {
                    *out = trial;
                    continue 'caption;
                }
            }
        }
        // The caption anchor can line up with a port on a wider
        // neighbor in a different row. The middle of the same run
        // may let us open the gap without splitting that node.
        if p.len() > 2 && horizontal {
            let a = label.anchor;
            let mid = p
                .windows(2)
                .find(|s| {
                    (a.y - s[0].y).abs() < 1e-6
                        && (a.y - s[1].y).abs() < 1e-6
                        && a.x >= s[0].x.min(s[1].x)
                        && a.x <= s[0].x.max(s[1].x)
                })
                .map(|s| (s[0].x + s[1].x) * 0.5)
                .filter(|x| (x - a.x).abs() > 1e-6);
            for fraction in [0.25, 0.5] {
                for cut in [Some(a.x), mid].into_iter().flatten() {
                    if let Some(trial) = stretch(true, cut, fraction * label.bounds.w + o.margin) {
                        *out = trial;
                        continue 'caption;
                    }
                }
            }
        }
        // On a vertical bundle an adjacent column may be the only obstacle
        // to a flush caption. Open up to half its width on either side.
        if !horizontal {
            let half = label.bounds.w * 0.5 + o.margin;
            for cut in [label.anchor.x - half, label.anchor.x + half] {
                if let Some(trial) = stretch(true, cut, half) {
                    *out = trial;
                    break;
                }
            }
        }
    }
}

pub fn effective_annotations(
    scene: &SceneGraph,
    id: &str,
    inline: &[Annotation],
    variant: Option<&str>,
) -> Vec<Annotation> {
    let mut out = inline.to_vec();
    // Defaults override inline rules. A selected variant always takes precedence
    // over defaults, independent of where its block appears in the file.
    for layer in std::iter::once(None).chain(variant.map(Some)) {
        for rule in scene
            .layout_rules
            .iter()
            .filter(|r| r.target == id && r.variant.as_deref() == layer)
        {
            for ann in &rule.annotations {
                if let Some(i) = out.iter().position(|a| a.name == ann.name) {
                    out[i] = ann.clone();
                } else {
                    out.push(ann.clone());
                }
            }
        }
    }
    out
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum AnchorPart {
    Center,
    MinWall,
    MaxWall,
}

#[derive(Debug, Clone, Copy, PartialEq)]
struct RelativePin {
    target: usize,
    part: AnchorPart,
    delta: f64,
}

fn relative_constraint(
    expr: &str,
    scene: &SceneGraph,
    x: bool,
    grid: f64,
    scope: Option<&str>,
) -> Result<RelativePin, Error> {
    let e: String = expr.split_whitespace().collect();
    let (base, delta) = match e.find(['+', '-']) {
        Some(i) => (
            &e[..i],
            number(&e[i..]).ok_or_else(|| Error::Layout(format!("invalid coordinate {expr}")))?
                * grid,
        ),
        None => (e.as_str(), 0.),
    };
    let (id, anchor) = base
        .rsplit_once('.')
        .filter(|(_, a)| matches!(*a, "N" | "E" | "S" | "W" | "x" | "y"))
        .unwrap_or((base, if x { "x" } else { "y" }));
    if x && matches!(anchor, "N" | "S" | "y") || !x && matches!(anchor, "E" | "W" | "x") {
        return Err(Error::Layout(
            "a relative pin must reference the same coordinate axis".into(),
        ));
    }
    let target = resolve_scoped_index(scene, scope, id)
        .ok_or_else(|| Error::Layout(format!("unknown coordinate anchor {id}")))?;
    let part = match anchor {
        "W" | "N" => AnchorPart::MinWall,
        "E" | "S" => AnchorPart::MaxWall,
        _ => AnchorPart::Center,
    };
    Ok(RelativePin {
        target,
        part,
        delta,
    })
}

struct PositionPins {
    pins: Vec<(Option<f64>, Option<f64>)>,
    relatives: Vec<(Option<RelativePin>, Option<RelativePin>)>,
}
fn position_pins(
    scene: &SceneGraph,
    annotations: &[Vec<Annotation>],
    o: &LayoutOptions,
) -> Result<PositionPins, Error> {
    let n = scene.nodes.len();
    let mut pins = vec![(None, None); n];
    let mut relatives = vec![(None, None); n];
    for (i, list) in annotations.iter().enumerate() {
        for a in list.iter().filter(|a| a.name == "pin") {
            if let Some(v) = a.attrs.get("grid") {
                let (x, y) = grid_pair(&v.text)
                    .ok_or_else(|| Error::Layout("@pin(grid:) requires two numbers".into()))?;
                pins[i] = (Some(x * o.grid), Some(y * o.grid));
                relatives[i] = (None, None);
            }
            for (key, x) in [("x", true), ("y", false)] {
                let Some(v) = a.attrs.get(key) else { continue };
                let (absolute, relative) = if x {
                    (&mut pins[i].0, &mut relatives[i].0)
                } else {
                    (&mut pins[i].1, &mut relatives[i].1)
                };
                *absolute = number(&v.text).map(|value| value * o.grid);
                *relative = if absolute.is_some() {
                    None
                } else {
                    Some(relative_constraint(
                        &v.text,
                        scene,
                        x,
                        o.grid,
                        scene.nodes[i].parent.as_deref(),
                    )?)
                };
            }
        }
    }
    Ok(PositionPins { pins, relatives })
}

/// Seed each axis in dependency order. The quadratic projection below keeps
/// the original wall/center equations as hard constraints after resizing.
fn resolve_pins(
    rects: &mut [Rect],
    pins: &mut [(Option<f64>, Option<f64>)],
    relatives: &[(Option<RelativePin>, Option<RelativePin>)],
) -> Result<(), Error> {
    let n = rects.len();
    for x in [true, false] {
        let mut dependents = vec![Vec::new(); n];
        let mut ready = Vec::new();
        for (i, &(rx, ry)) in relatives.iter().enumerate() {
            if let Some(pin) = if x { rx } else { ry } {
                dependents[pin.target].push((i, pin));
            } else {
                ready.push(i);
            }
        }
        let mut count = 0;
        while let Some(i) = ready.pop() {
            count += 1;
            if let Some(value) = if x { pins[i].0 } else { pins[i].1 } {
                if !value.is_finite() {
                    return Err(Error::Layout("pin coordinates must be finite".into()));
                }
                if x {
                    rects[i].x = value
                } else {
                    rects[i].y = value
                }
            }
            let r = rects[i];
            let (center, extent) = if x { (r.x, r.w) } else { (r.y, r.h) };
            for &(j, pin) in &dependents[i] {
                let value = match pin.part {
                    AnchorPart::Center => center,
                    AnchorPart::MinWall => center - extent * 0.5,
                    AnchorPart::MaxWall => center + extent * 0.5,
                } + pin.delta;
                if x {
                    pins[j].0 = Some(value)
                } else {
                    pins[j].1 = Some(value)
                }
                ready.push(j);
            }
        }
        if count != n {
            return Err(Error::Layout("cyclic relative pin anchors".into()));
        }
    }
    Ok(())
}
/// Height of an east or west attachment, shared by the initial rank
/// ordering, owner alignment and corridor bias.
fn wall_row(node: &Node, r: Rect, spec: &PortConstraint, grid: f64) -> Option<f64> {
    match *spec {
        PortConstraint::FixedPos {
            side: Side::E | Side::W,
            offset_grid,
        } => Some(r.top() + record_slot_offset(node, offset_grid, grid)),
        PortConstraint::FixedRatio {
            side: Side::E | Side::W,
            ratio,
        } => Some(r.top() + ratio * r.h),
        _ => None,
    }
}

pub(crate) fn peer_row(node: &Node, r: Rect, ep: &Endpoint, grid: f64) -> f64 {
    ep.port
        .as_deref()
        .and_then(|id| node.ports.get(id))
        .and_then(|port| wall_row(node, r, &port.constraint, grid))
        .unwrap_or(r.y)
}

fn fixed_port_y(
    scene: &SceneGraph,
    rects: &[Rect],
    ep: &Endpoint,
    node_idx: usize,
    expected_side: Side,
    o: &LayoutOptions,
) -> Option<f64> {
    let node = &scene.nodes[node_idx];
    let named = ep
        .port
        .as_deref()
        .and_then(|p| node.ports.get(p))
        .map(|p| &p.constraint);
    std::iter::once(&ep.constraint)
        .chain(named)
        .filter(|c| c.side() == Some(expected_side))
        .find_map(|c| wall_row(node, rects[node_idx], c, o.grid))
}

fn corridor_straddle_bias(
    scene: &SceneGraph,
    rects: &[Rect],
    u: usize,
    ep_u: &Endpoint,
    v: usize,
    ep_v: &Endpoint,
    o: &LayoutOptions,
) -> [f64; 4] {
    let mut bias = [0f64; 4];
    if effective_ep_side(scene, ep_u, u).is_some() {
        return bias;
    }
    let ru = rects[u];
    let rv = rects[v];
    let (v_side, inner_side) = if ru.right() + 2. * o.stub <= rv.left() {
        (Side::W, Side::E)
    } else if rv.right() + 2. * o.stub <= ru.left() {
        (Side::E, Side::W)
    } else {
        return bias;
    };
    // At a turn around the outside of an owner, measure from the
    // free-standing node's center. Otherwise the wide face of a bridge
    // can buy more than one bend of distance and turn both connections
    // back onto the same side, even with a clear one-elbow route.
    if scene.nodes[u].parent.is_none()
        && !scene.nodes[u].container
        && let Some(owner) = scene.nodes[v]
            .parent
            .as_deref()
            .and_then(|p| scene.index(p))
        && (ru.y - rects[owner].y).abs() > rects[owner].h * 0.5
        && (ru.x - rects[owner].x).abs() > (rects[owner].w + ru.w) * 0.5
    {
        bias[side_index(inner_side)] += 0.5 * (ru.w - ru.h).max(0.);
    }
    if effective_ep_side(scene, ep_v, v) != Some(v_side) {
        return bias;
    }
    let Some(y_pe) = fixed_port_y(scene, rects, ep_v, v, v_side, o) else {
        return bias;
    };
    let mut u_others = Vec::new();
    let mut sibling_ys = Vec::new();
    for other in &scene.edges {
        let (Some(oa), Some(ob)) = (
            scene.index(&other.source.node),
            scene.index(&other.target.node),
        ) else {
            continue;
        };
        let (peer, peer_ep_v) = if oa == v && ob != v {
            (ob, &other.source)
        } else if ob == v && oa != v {
            (oa, &other.target)
        } else {
            continue;
        };
        let Some(y_p) = fixed_port_y(scene, rects, peer_ep_v, v, v_side, o) else {
            continue;
        };
        if peer == u {
            if (y_p - y_pe).abs() > 1e-6 {
                u_others.push(y_p);
            }
        } else if (rects[peer].x - ru.x).abs() < ru.w.max(rects[peer].w) {
            sibling_ys.push((peer, y_p));
        }
    }
    let bypass_below = !is_wrong_way_side(ru, rv, Side::S)
        && u_others.iter().any(|&y_other| {
            sibling_ys
                .iter()
                .any(|&(w, y_pw)| rects[w].y > ru.y && y_other < y_pw && y_pw < y_pe)
        });
    let bypass_above = !is_wrong_way_side(ru, rv, Side::N)
        && u_others.iter().any(|&y_other| {
            sibling_ys
                .iter()
                .any(|&(w, y_pw)| rects[w].y < ru.y && y_pe < y_pw && y_pw < y_other)
        });
    if bypass_below {
        bias[side_index(Side::S)] -= 4. * o.grid + o.weights.bend;
        bias[side_index(inner_side)] += 16. * o.grid;
    }
    if bypass_above {
        bias[side_index(Side::N)] -= 4. * o.grid + o.weights.bend;
        bias[side_index(inner_side)] += 16. * o.grid;
    }
    if !bypass_below && !bypass_above && !u_others.is_empty() {
        bias[side_index(inner_side)] -= o.weights.bend;
    }
    bias
}

// Select attachment sides purely from geometry, obstacle exposure, face-load
// balance, and optional candidate topology hints (never conditioned on @pin).
#[allow(clippy::too_many_arguments)]
fn choose_attachment_pair(
    scene: &SceneGraph,
    rects: &[Rect],
    obstacles: &crate::spatial::RectIndex,
    e: &Edge,
    is_reverse_return: bool,
    hint: Option<(Side, Side)>,
    face_peers: &[[OrderedSet<usize>; 4]],
    o: &LayoutOptions,
    prior: Option<&Layout>,
) -> (Side, Side) {
    let ai = scene.index(&e.source.node).unwrap();
    let bi = scene.index(&e.target.node).unwrap();
    let mut anc = crate::model::ancestors(scene, &e.source.node);
    anc.extend(crate::model::ancestors(scene, &e.target.node));
    let is_ancestor = |k: usize| anc.contains(&scene.nodes[k].id);
    let nearby = |a, b| {
        let area = crate::spatial::span(a, b).inflate(o.margin.max(4.) + 1e-6);
        obstacles.hits(area).map(|hit| (hit.id, &rects[hit.id]))
    };
    let src_side = effective_ep_side(scene, &e.source, ai);
    let dst_side = effective_ep_side(scene, &e.target, bi);
    if ai == bi {
        if src_side.is_none() && dst_side.is_none() {
            // Nested returns leave no clear way to reach an inner
            // caption. Spread repeated free loops around the perimeter,
            // starting above and below, then favoring the outside face.
            let loops = scene.edges.iter().filter(|edge| {
                edge.source.node == e.source.node && edge.target.node == e.source.node
            });
            if loops.clone().nth(1).is_some() {
                let rank = loops.take_while(|other| other.id != e.id).count();
                let right = rects.iter().all(|r| r.x <= rects[ai].x);
                let side = match rank % 4 {
                    0 => Side::N,
                    1 => Side::S,
                    n if (n == 2) == right => Side::E,
                    _ => Side::W,
                };
                return (side, side);
            }
        }
        return (src_side.unwrap_or(Side::E), dst_side.unwrap_or(Side::N));
    }
    let resolve_c = |ep: &Endpoint, idx: usize| match ep.constraint {
        PortConstraint::FixedPos { .. } | PortConstraint::FixedRatio { .. } => {
            ep.constraint.clone()
        }
        _ => ep
            .port
            .as_deref()
            .and_then(|p| scene.nodes[idx].ports.get(p))
            .filter(|p| {
                matches!(
                    p.constraint,
                    PortConstraint::FixedPos { .. }
                        | PortConstraint::FixedRatio { .. }
                        | PortConstraint::FixedSide { .. }
                )
            })
            .map(|p| p.constraint.clone())
            .unwrap_or_else(|| ep.constraint.clone()),
    };
    let src_c = resolve_c(&e.source, ai);
    let dst_c = resolve_c(&e.target, bi);
    let bias_a = corridor_straddle_bias(scene, rects, ai, &e.source, bi, &e.target, o);
    let bias_b = corridor_straddle_bias(scene, rects, bi, &e.target, ai, &e.source, o);
    let point = |node: &Node, r: Rect, s: Side, c: &PortConstraint| {
        let cx = o.corner.min(r.w / 4.);
        let cy = o.corner.min(r.h / 4.);
        let tx = match *c {
            PortConstraint::FixedPos { side, offset_grid } if side == s => {
                (r.left() + offset_grid * o.grid).clamp(r.left() + cx, r.right() - cx)
            }
            PortConstraint::FixedRatio { side, ratio } if side == s => {
                (r.left() + ratio * r.w).clamp(r.left() + cx, r.right() - cx)
            }
            _ => r.x,
        };
        let ty = match *c {
            PortConstraint::FixedPos { side, offset_grid } if side == s => (r.top()
                + record_slot_offset(node, offset_grid, o.grid))
            .clamp(r.top() + cy, r.bottom() - cy),
            PortConstraint::FixedRatio { side, ratio } if side == s => {
                (r.top() + ratio * r.h).clamp(r.top() + cy, r.bottom() - cy)
            }
            _ => r.y,
        };
        match s {
            Side::N => Point::new(tx, r.top()),
            Side::E => Point::new(r.right(), ty),
            Side::S => Point::new(tx, r.bottom()),
            Side::W => Point::new(r.left(), ty),
        }
    };
    let ra = rects[ai];
    let rb = rects[bi];
    let x_sep = rb.left() - ra.right() >= 2. * o.stub || ra.left() - rb.right() >= 2. * o.stub;
    let y_ov = ra.top() < rb.bottom() && rb.top() < ra.bottom();
    let y_sep = rb.top() - ra.bottom() >= 2. * o.stub || ra.top() - rb.bottom() >= 2. * o.stub;
    let x_ov = ra.left() < rb.right() && rb.left() < ra.right();
    // A turn between stacked groups must go around the lower title. Test
    // a lane beyond the group wall too, including on the title's side.
    let stacked = x_ov
        && y_sep
        && matches!(
            (&scene.nodes[ai].parent, &scene.nodes[bi].parent),
            (Some(a), Some(b)) if a != b
        );
    // Reciprocal diagonals between two stacked rows alternate around
    // the central gap. Keep the descending link there and take the
    // ascending one around the outside of the rightmost column.
    if x_sep
        && y_sep
        && ra.x > rb.x
        && src_side.is_none()
        && dst_side.is_none()
        && let (Some(a), Some(b)) = (&scene.nodes[ai].parent, &scene.nodes[bi].parent)
        && a != b
        && let (Some(u), Some(v)) = (scene.index(a), scene.index(b))
        && (rects[u].x - rects[v].x).abs() <= o.stub
        && (rects[u].right() - ra.right() - o.container_padding).abs() <= o.stub
        && scene.edges.iter().any(|other| {
            let (Some(i), Some(j)) = (
                scene.index(&other.source.node),
                scene.index(&other.target.node),
            ) else {
                return false;
            };
            scene.nodes[i].parent.as_ref() == Some(b)
                && scene.nodes[j].parent.as_ref() == Some(a)
                && rects[i].center().distance(Point::new(ra.x, rb.y)) <= o.stub
                && rects[j].center().distance(Point::new(rb.x, ra.y)) <= o.stub
                && other.source.constraint == PortConstraint::Free
                && other.target.constraint == PortConstraint::Free
        })
    {
        return (if ra.y < rb.y { Side::S } else { Side::E }, Side::N);
    }
    // Unloaded, opposing faces with an unobstructed center line
    // attain the global lower bound on length and bends. A different
    // hint, fixed anchor, turn bonus or prior can change the optimum.
    if prior.is_none() && !is_reverse_return && src_side.is_none() && dst_side.is_none() {
        let facing = if (ra.y - rb.y).abs() < 1e-7 && x_sep {
            Some(if ra.x < rb.x {
                (Side::E, Side::W)
            } else {
                (Side::W, Side::E)
            })
        } else if (ra.x - rb.x).abs() < 1e-7 && y_sep {
            Some(if ra.y < rb.y {
                (Side::S, Side::N)
            } else {
                (Side::N, Side::S)
            })
        } else {
            None
        };
        if let Some((sa, sb)) = facing
            && hint.is_none_or(|pair| pair == (sa, sb))
            && face_peers[ai][side_index(sa)].iter().all(|&k| k == bi)
            && face_peers[bi][side_index(sb)].iter().all(|&k| k == ai)
        {
            let a = point(&scene.nodes[ai], ra, sa, &src_c);
            let b = point(&scene.nodes[bi], rb, sb, &dst_c);
            if nearby(a, b).all(|(k, r)| {
                if k == ai || k == bi {
                    return true;
                }
                if scene.nodes[k].container && is_ancestor(k) {
                    return container_header_rect(&scene.nodes[k], *r)
                        .is_none_or(|h| !h.inflate(4.).blocks(a, b));
                }
                !r.inflate(o.margin).blocks(a, b)
            }) {
                return (sa, sb);
            }
        }
    }
    let mut best = (f64::INFINITY, Side::E, Side::W);
    let sides = [Side::E, Side::W, Side::S, Side::N];
    for sa in sides {
        for sb in sides {
            if src_side.is_some_and(|s| s != sa) || dst_side.is_some_and(|s| s != sb) {
                continue;
            }
            let a = point(&scene.nodes[ai], ra, sa, &src_c);
            let b = point(&scene.nodes[bi], rb, sb, &dst_c);
            // Every path costs at least the distance between the two
            // attachment points plus the side-specific terms. Apply all
            // bonuses before pruning. The remaining penalties are nonnegative.
            let mut side_cost = 0.;
            let mixed_axes = matches!(sa, Side::E | Side::W) != matches!(sb, Side::E | Side::W);
            if mixed_axes && ((x_sep && y_ov) || (y_sep && x_ov)) {
                side_cost += o.weights.bend;
            }
            if is_reverse_return && sa == sb && sa == Side::N {
                side_cost -= 0.5 * o.grid;
            }
            let load_a = face_peers[ai][side_index(sa)]
                .iter()
                .filter(|&&p| p != bi)
                .count();
            let load_b = face_peers[bi][side_index(sb)]
                .iter()
                .filter(|&&p| p != ai)
                .count();
            side_cost += 1.5 * (load_a + load_b) as f64;
            if stacked && sa == sb && load_a + load_b > 0 {
                side_cost += o.weights.bend;
            }
            if hint == Some((sa, sb)) {
                side_cost -= 3. * o.stub;
            }
            if let Some(prior) = prior {
                for (key, side) in [(port_key(e, true), sa), (port_key(e, false), sb)] {
                    if prior.ports.get(&key).is_some_and(|p| p.side != side) {
                        side_cost += 2. * o.grid;
                    }
                }
            }
            if src_side.is_none() && hint != Some((sa, sb)) && is_wrong_way_side(ra, rb, sa) {
                side_cost += 150_000.;
            }
            if dst_side.is_none() && hint != Some((sa, sb)) && is_wrong_way_side(rb, ra, sb) {
                side_cost += 150_000.;
            }
            side_cost += bias_a[side_index(sa)] + bias_b[side_index(sb)];
            if a.manhattan_distance(b) + side_cost > best.0 + 1e-6 {
                continue;
            }
            let (ax, ay) = sa.normal();
            let (bx, by) = sb.normal();
            let u = a.offset(ax * o.stub, ay * o.stub);
            let v = b.offset(bx * o.stub, by * o.stub);
            let mut candidates: Vec<Vec<Point>> = vec![
                vec![a, u, Point::new(u.x, v.y), v, b],
                vec![a, u, Point::new(v.x, u.y), v, b],
            ];
            if sa == sb {
                let x_lo = a.x.min(b.x) - o.margin;
                let x_hi = a.x.max(b.x) + o.margin;
                let y_lo = a.y.min(b.y) - o.margin;
                let y_hi = a.y.max(b.y) + o.margin;
                let row_top = ra.top().min(rb.top());
                let row_bottom = ra.bottom().max(rb.bottom());
                let col_left = ra.left().min(rb.left());
                let col_right = ra.right().max(rb.right());
                match sa {
                    Side::N => {
                        let lane_y = rects
                            .iter()
                            .enumerate()
                            .filter(|&(k, rk)| {
                                k != ai
                                    && k != bi
                                    && (!scene.nodes[k].container || !is_ancestor(k))
                                    && rk.right() > x_lo
                                    && rk.left() < x_hi
                                    && rk.bottom() >= row_top - o.stub
                                    && rk.top() <= row_bottom
                            })
                            .map(|(_, rk)| rk.top() - o.stub - o.margin)
                            .fold(u.y.min(v.y), f64::min);
                        if lane_y < u.y.min(v.y) - 1e-6 {
                            candidates.push(vec![
                                a,
                                Point::new(a.x, lane_y),
                                Point::new(b.x, lane_y),
                                b,
                            ]);
                        }
                    }
                    Side::S => {
                        let lane_y = rects
                            .iter()
                            .enumerate()
                            .filter(|&(k, rk)| {
                                k != ai
                                    && k != bi
                                    && (!scene.nodes[k].container || !is_ancestor(k))
                                    && rk.right() > x_lo
                                    && rk.left() < x_hi
                                    && rk.top() <= row_bottom + o.stub
                                    && rk.bottom() >= row_top
                            })
                            .map(|(_, rk)| rk.bottom() + o.stub + o.margin)
                            .fold(u.y.max(v.y), f64::max);
                        if lane_y > u.y.max(v.y) + 1e-6 {
                            candidates.push(vec![
                                a,
                                Point::new(a.x, lane_y),
                                Point::new(b.x, lane_y),
                                b,
                            ]);
                        }
                    }
                    Side::W => {
                        let lane_x = rects
                            .iter()
                            .enumerate()
                            .filter(|&(k, rk)| {
                                k != ai
                                    && k != bi
                                    && (stacked || !scene.nodes[k].container || !is_ancestor(k))
                                    && rk.bottom() > y_lo
                                    && rk.top() < y_hi
                                    && rk.right() >= col_left - o.stub
                                    && rk.left() <= col_right
                            })
                            .map(|(_, rk)| rk.left() - o.stub - o.margin)
                            .fold(u.x.min(v.x), f64::min);
                        if lane_x < u.x.min(v.x) - 1e-6 {
                            candidates.push(vec![
                                a,
                                Point::new(lane_x, a.y),
                                Point::new(lane_x, b.y),
                                b,
                            ]);
                        }
                    }
                    Side::E => {
                        let lane_x = rects
                            .iter()
                            .enumerate()
                            .filter(|&(k, rk)| {
                                k != ai
                                    && k != bi
                                    && (stacked || !scene.nodes[k].container || !is_ancestor(k))
                                    && rk.bottom() > y_lo
                                    && rk.top() < y_hi
                                    && rk.left() <= col_right + o.stub
                                    && rk.right() >= col_left
                            })
                            .map(|(_, rk)| rk.right() + o.stub + o.margin)
                            .fold(u.x.max(v.x), f64::max);
                        if lane_x > u.x.max(v.x) + 1e-6 {
                            candidates.push(vec![
                                a,
                                Point::new(lane_x, a.y),
                                Point::new(lane_x, b.y),
                                b,
                            ]);
                        }
                    }
                }
            } else {
                let bx_lo = ra.left().min(rb.left()).min(u.x).min(v.x) - o.stub - o.margin;
                let bx_hi = ra.right().max(rb.right()).max(u.x).max(v.x) + o.stub + o.margin;
                let by_lo = ra.top().min(rb.top()).min(u.y).min(v.y) - o.stub - o.margin;
                let by_hi = ra.bottom().max(rb.bottom()).max(u.y).max(v.y) + o.stub + o.margin;
                let mut x_lanes = vec![
                    u.x - o.margin - o.stub,
                    u.x + o.margin + o.stub,
                    v.x - o.margin - o.stub,
                    v.x + o.margin + o.stub,
                    (u.x + v.x) * 0.5,
                    bx_lo,
                    bx_hi,
                ];
                let mut y_lanes = vec![
                    u.y - o.margin - o.stub,
                    u.y + o.margin + o.stub,
                    v.y - o.margin - o.stub,
                    v.y + o.margin + o.stub,
                    (u.y + v.y) * 0.5,
                    by_lo,
                    by_hi,
                ];
                for (k, rk) in rects.iter().enumerate() {
                    if k == ai || k == bi || (scene.nodes[k].container && is_ancestor(k)) {
                        continue;
                    }
                    if rk.right() + o.margin < bx_lo
                        || rk.left() - o.margin > bx_hi
                        || rk.bottom() + o.margin < by_lo
                        || rk.top() - o.margin > by_hi
                    {
                        continue;
                    }
                    x_lanes.push(rk.left() - o.margin - 4.);
                    x_lanes.push(rk.right() + o.margin + 4.);
                    x_lanes.push(rk.left() - o.stub - o.margin);
                    x_lanes.push(rk.right() + o.stub + o.margin);
                    y_lanes.push(rk.top() - o.margin - 4.);
                    y_lanes.push(rk.bottom() + o.margin + 4.);
                    y_lanes.push(rk.top() - o.stub - o.margin);
                    y_lanes.push(rk.bottom() + o.stub + o.margin);
                }
                x_lanes.stable_sort_by(f64::total_cmp);
                x_lanes.dedup_by(|x, y| (*x - *y).abs() < 1.);
                y_lanes.stable_sort_by(f64::total_cmp);
                y_lanes.dedup_by(|x, y| (*x - *y).abs() < 1.);
                for lx in x_lanes {
                    if (lx - u.x).abs() > 1e-3
                        && (lx - v.x).abs() > 1e-3
                        && (lx - u.x) * ax >= -1e-6
                        && (lx - v.x) * bx >= -1e-6
                    {
                        candidates.push(vec![a, u, Point::new(lx, u.y), Point::new(lx, v.y), v, b]);
                    }
                }
                for ly in y_lanes {
                    if (ly - u.y).abs() > 1e-3
                        && (ly - v.y).abs() > 1e-3
                        && (ly - u.y) * ay >= -1e-6
                        && (ly - v.y) * by >= -1e-6
                    {
                        candidates.push(vec![a, u, Point::new(u.x, ly), Point::new(v.x, ly), v, b]);
                    }
                }
            }
            'path: for path in &candidates {
                let last_seg = path.len().saturating_sub(2);
                let mut cost = path.windows(2).map(|p| p[0].distance(p[1])).sum::<f64>();
                cost +=
                    crate::routing::coalesced(path).len().saturating_sub(2) as f64 * o.weights.bend;
                // Penalize departures and arrivals that immediately reverse their
                // mandatory outward stubs, including zero-length corner legs.
                let first_wp = path[1];
                let after = path
                    .get(2)
                    .copied()
                    .filter(|&c| first_wp.distance(c) > 1e-6)
                    .unwrap_or_else(|| path[path.len() - 2]);
                let last_wp = path[path.len() - 2];
                let before = path
                    .get(path.len().saturating_sub(3))
                    .copied()
                    .filter(|&c| last_wp.distance(c) > 1e-6)
                    .unwrap_or(first_wp);
                if (after.x - first_wp.x) * ax + (after.y - first_wp.y) * ay < -1e-6 {
                    cost += 100000.;
                }
                if (before.x - last_wp.x) * bx + (before.y - last_wp.y) * by < -1e-6 {
                    cost += 100000.;
                }
                cost += side_cost;
                if cost >= best.0 - 1e-6 {
                    continue;
                }
                for (index, p) in path.windows(2).enumerate() {
                    if p[0].distance(p[1]) < 1e-6 {
                        continue;
                    }
                    for (i, r) in nearby(p[0], p[1]) {
                        if i == ai && index == 0 || i == bi && index == last_seg {
                            continue;
                        }
                        if scene.nodes[i].container && is_ancestor(i) {
                            if let Some(hdr) = container_header_rect(&scene.nodes[i], *r)
                                && hdr.inflate(4.).blocks(p[0], p[1])
                            {
                                cost += 100000.;
                                if cost >= best.0 - 1e-6 {
                                    continue 'path;
                                }
                            }
                            continue;
                        }
                        if r.inflate(o.margin).blocks(p[0], p[1]) {
                            cost += 100000.;
                            if cost >= best.0 - 1e-6 {
                                continue 'path;
                            }
                        }
                    }
                }
                if cost < best.0 - 1e-6 {
                    best = (cost, sa, sb);
                }
            }
        }
    }
    (best.1, best.2)
}

fn port_target(
    peer: &Node,
    b: Rect,
    constraint: &PortConstraint,
    side: Side,
    other_side: Side,
    grid: f64,
) -> f64 {
    match *constraint {
        PortConstraint::FixedPos { offset_grid, .. } => {
            if matches!(side, Side::E | Side::W) && matches!(other_side, Side::E | Side::W) {
                b.top() + record_slot_offset(peer, offset_grid, grid)
            } else if matches!(side, Side::N | Side::S) && matches!(other_side, Side::N | Side::S) {
                b.left() + offset_grid * grid
            } else if matches!(side, Side::E | Side::W) {
                b.y
            } else {
                b.x
            }
        }
        PortConstraint::FixedRatio { ratio, .. } => {
            if matches!(side, Side::E | Side::W) && matches!(other_side, Side::E | Side::W) {
                b.top() + ratio * b.h
            } else if matches!(side, Side::N | Side::S) && matches!(other_side, Side::N | Side::S) {
                b.left() + ratio * b.w
            } else if matches!(side, Side::E | Side::W) {
                b.y
            } else {
                b.x
            }
        }
        _ => {
            if matches!(side, Side::E | Side::W) {
                match other_side {
                    Side::N => b.top(),
                    Side::S => b.bottom(),
                    _ => b.y,
                }
            } else {
                match other_side {
                    Side::W => b.left(),
                    Side::E => b.right(),
                    _ => b.x,
                }
            }
        }
    }
}

fn choose_port_sides(
    scene: &SceneGraph,
    rects: &[Rect],
    side_hints: &[Option<(Side, Side)>],
    o: &LayoutOptions,
    prior: Option<&Layout>,
    concept: Option<(&crate::topology::SideHints, bool)>,
) -> Vec<PortRequest> {
    let mut face_peers: Vec<[OrderedSet<usize>; 4]> =
        vec![std::array::from_fn(|_| OrderedSet::new()); scene.nodes.len()];
    let mut directed = OrderedSet::new();
    let mut tracks = OrderedMap::new();
    let mut out = Vec::with_capacity(scene.edges.len() * 2);
    let mut seen = OrderedSet::new();
    let complete =
        concept.is_some_and(|(h, _)| h.len() == scene.edges.len() && h.iter().all(Option::is_some));
    let obstacles = std::cell::LazyCell::new(|| crate::spatial::index_nodes(scene, |i| rects[i]));
    for (ei, e) in scene.edges.iter().enumerate() {
        let ai = scene.index(&e.source.node).unwrap();
        let bi = scene.index(&e.target.node).unwrap();
        let structural = concept.and_then(|(h, _)| h.get(ei).copied().flatten());
        let pair = if complete {
            structural.unwrap()
        } else {
            // Attachment candidates see the same unmodified load estimate
            // throughout the pass. Apply structural overrides to the final
            // tracks, after estimating the preferred sides.
            let hint = side_hints.get(ei).copied().flatten();
            let preferred = choose_attachment_pair(
                scene,
                rects,
                &obstacles,
                e,
                directed.contains(&(bi, ai)),
                hint,
                &face_peers,
                o,
                prior,
            );
            if ai != bi {
                directed.insert((ai, bi));
                face_peers[ai][side_index(preferred.0)].insert(bi);
                face_peers[bi][side_index(preferred.1)].insert(ai);
            }
            structural.unwrap_or(preferred)
        };
        // Parallel and antiparallel connections with the same two faces
        // take consecutive tracks in source order. Use the same canonical
        // orientation from both ends, reversing one end for U-turns.
        let forward = e.source.node <= e.target.node;
        let ordinal = if ai == bi {
            0
        } else {
            let a = 4 * ai + side_index(pair.0);
            let b = 4 * bi + side_index(pair.1);
            let count = tracks
                .entry(if forward { (a, b) } else { (b, a) })
                .or_insert(0_usize);
            *count += 1;
            *count - 1
        };
        for (source, ep, other, i, j, side, other_side) in [
            (true, &e.source, &e.target, ai, bi, pair.0, pair.1),
            (false, &e.target, &e.source, bi, ai, pair.1, pair.0),
        ] {
            let key = port_key(e, source);
            if !seen.insert(key.clone()) {
                continue;
            }
            // The projected edge of a wide sibling must not reverse the
            // branch order around the turn of a folded pipeline.
            let mut target = if structural.is_some()
                && concept.is_some_and(|(_, b)| b)
                && matches!(side, Side::N | Side::S)
            {
                rects[j].x
            } else {
                port_target(
                    &scene.nodes[j],
                    rects[j],
                    &other.constraint,
                    side,
                    other_side,
                    o.grid,
                )
            };
            if ordinal != 0
                && ep.port.is_none()
                && !matches!(
                    other.constraint,
                    PortConstraint::FixedPos { .. } | PortConstraint::FixedRatio { .. }
                )
                && matches!(
                    ep.constraint,
                    PortConstraint::Free | PortConstraint::FixedSide { .. }
                )
            {
                let same_clockwise =
                    matches!(side, Side::N | Side::E) == matches!(other_side, Side::N | Side::E);
                target += ordinal as f64
                    * if source != forward && same_clockwise {
                        -1e-4
                    } else {
                        1e-4
                    };
            }
            out.push(PortRequest {
                key,
                node: i,
                side,
                spec: ep.constraint.clone(),
                target,
            });
        }
    }
    for (i, n) in scene.nodes.iter().enumerate() {
        for p in n.ports.values() {
            let key = format!("{}#{}", n.id, p.id);
            if seen.insert(key.clone()) {
                // An unconnected port has no peer to pull it toward a
                // corner. Sort it at the middle of this wall. Using the
                // world origin instead changes the order on translation
                // and can put a local line across several reserved exits.
                let side = p.constraint.side().unwrap_or(Side::E);
                out.push(PortRequest {
                    key,
                    node: i,
                    side,
                    spec: p.constraint.clone(),
                    target: match side {
                        Side::N | Side::S => rects[i].x,
                        Side::E | Side::W => rects[i].y,
                    },
                });
            }
        }
    }
    out
}
pub(crate) fn uses_port(edge: &Edge, node: &str, name: &str) -> bool {
    [&edge.source, &edge.target]
        .iter()
        .any(|ep| ep.port.as_deref() == Some(name) && ep.node == node)
}
pub(crate) fn unused_port(scene: &SceneGraph, key: &str) -> bool {
    let Some((node, name)) = key.rsplit_once('#') else {
        return false;
    };
    scene
        .node(node)
        .and_then(|n| n.ports.get(name))
        .is_some_and(|p| p.explicit)
        && !scene.edges.iter().any(|e| uses_port(e, node, name))
}
pub fn port_key(edge: &Edge, source: bool) -> String {
    // When a hidden junction contracts into several visible connections,
    // they still refer to the same authored port, even if it was anonymous.
    if edge.id.starts_with("summary:")
        && let Some(key) = edge
            .attrs
            .get(if source { "source_port" } else { "target_port" })
    {
        return key.text.clone();
    }
    let ep = if source { &edge.source } else { &edge.target };
    ep.port
        .as_ref()
        .map(|p| format!("{}#{p}", ep.node))
        .unwrap_or_else(|| format!("{}:{}", edge.id, if source { "source" } else { "target" }))
}
fn port_indices(requests: &[PortRequest]) -> OrderedMap<&str, usize> {
    requests
        .iter()
        .enumerate()
        .map(|(i, p)| (p.key.as_str(), i))
        .collect()
}

/// Reserve a full pitch at the corners, including when estimating a
/// junction's height before assigning the individual ports.
pub(crate) fn busy_face_length(count: usize, o: &LayoutOptions) -> f64 {
    count.saturating_sub(1) as f64 * (o.port_spacing + o.margin) + 2. * o.corner.max(o.port_spacing)
}

/// Leave room for middle lanes to become straight without allowing the
/// junction to dwarf the boxes feeding it.
pub(crate) fn aligned_face_limit(height: f64, count: usize, o: &LayoutOptions) -> f64 {
    if count <= 3 {
        return height;
    }
    let growth = (count / 2 + 1).clamp(4, 6) as f64 * o.port_spacing;
    height + (2. * height / 3.).min(growth)
}

pub(crate) fn side_index(side: Side) -> usize {
    match side {
        Side::N => 0,
        Side::E => 1,
        Side::S => 2,
        Side::W => 3,
    }
}
fn stub_envelope(r: Rect, s: [bool; 4], stub: f64) -> Rect {
    let n = if s[0] { stub } else { 0. };
    let e = if s[1] { stub } else { 0. };
    let south = if s[2] { stub } else { 0. };
    let w = if s[3] { stub } else { 0. };
    Rect::new(
        r.x + (e - w) / 2.,
        r.y + (south - n) / 2.,
        r.w + e + w,
        r.h + n + south,
    )
}

/// Stacked captions share a single horizontal span between the two stubs.
pub(crate) fn aligned_caption_gap(widest: f64, o: &LayoutOptions) -> f64 {
    widest + 2. * o.stub + 2. * o.margin
}

/// Measure sends in their authored track order. The first and last
/// captions can use the outside bands, even on a reversed row.
#[derive(Clone, Copy, Default)]
pub(crate) struct Bundle {
    pub count: usize,
    pub labeled: usize,
    pub size: Point,
    inner_height: f64,
    last_height: f64,
}

impl Bundle {
    pub fn push(&mut self, size: Point) {
        self.labeled += usize::from(size.x > 0.);
        if self.count >= 2 {
            self.inner_height = self.inner_height.max(self.last_height);
        }
        self.count += 1;
        self.size.x = self.size.x.max(size.x);
        self.size.y = self.size.y.max(size.y);
        self.last_height = size.y;
    }

    fn push_text(&mut self, text: &str) -> Point {
        let size = Point::new(
            crate::labels::text_width(text),
            crate::labels::text_height(text),
        );
        self.push(size);
        size
    }

    /// Predict post-projection face length before placing adjacent rows.
    pub fn span(self, horizontal_face: bool, o: &LayoutOptions) -> f64 {
        debug_assert!(self.count >= 2);
        if horizontal_face {
            let gap = if self.count == 2 {
                o.port_spacing + 24.
            } else {
                (self.size.x * 0.65).max(o.port_spacing + 24.)
            };
            let span = self.count as f64 * gap + 2. * o.corner;
            if self.count < 3 {
                return span;
            }
            // Inner captions lie on their own vertical stroke. Keep the
            // adjacent stroke beyond the text, its padding and the mask.
            span.max(
                (self.count + 1) as f64
                    * (self.size.x / 2. + crate::labels::CAPTION_PADDING + o.margin),
            )
        } else {
            // Extra space between tracks keeps each internal caption
            // closer to its own line than to its neighbor.
            let h = self.inner_height.max(crate::labels::text_height(""));
            let pitch = (h + if self.count > 2 { 18. } else { 12. }).max(o.port_spacing);
            (self.count - 1) as f64 * pitch + 2. * (2. * o.corner).max(o.port_spacing).min(pitch)
        }
    }
}

fn grow_port_perimeters(
    scene: &SceneGraph,
    requests: &[PortRequest],
    rects: &mut [Rect],
    w_locked: &[bool],
    h_locked: &[bool],
    o: &LayoutOptions,
) -> Result<(), Error> {
    if requests.is_empty() {
        return Ok(());
    }
    // Resolve each endpoint once, including shared named ports. Index
    // each edge in both directions so local checks never scan the far
    // end's keys or compare an edge against every port on a crowded face.
    let by_key = port_indices(requests);
    let mut incident = vec![Vec::new(); rects.len()];
    for edge in &scene.edges {
        // Before packing owners, either end can be absent. Only
        // explicitly constrained ports participate in that first pass.
        let a = by_key
            .get(port_key(edge, true).as_str())
            .map(|&i| &requests[i]);
        let b = by_key
            .get(port_key(edge, false).as_str())
            .map(|&i| &requests[i]);
        if let Some(p) = a {
            incident[p.node].push((edge, p, b));
        }
        if let Some(q) = b
            && a.is_none_or(|p| p.node != q.node || p.side != q.side)
        {
            incident[q.node].push((edge, q, a));
        }
    }
    let mut by_node = vec![Vec::new(); rects.len()];
    for p in requests {
        by_node[p.node].push(p);
    }
    for (i, r) in rects.iter_mut().enumerate() {
        for side in [Side::N, Side::E, Side::S, Side::W] {
            let horiz = matches!(side, Side::N | Side::S);
            let locked = if horiz { w_locked[i] } else { h_locked[i] };
            let locked_dim = if horiz { r.w } else { r.h };
            let eff_corner = if locked {
                o.corner.min(locked_dim / 4.)
            } else {
                o.corner
            };
            let ports: Vec<_> = by_node[i]
                .iter()
                .copied()
                .filter(|p| p.side == side)
                .collect();
            if ports.is_empty() {
                continue;
            }
            let mut length =
                ports.len().saturating_sub(1) as f64 * o.port_spacing + 2. * eff_corner;
            let opp = match side {
                Side::N => Side::S,
                Side::S => Side::N,
                Side::E => Side::W,
                Side::W => Side::E,
            };
            let reach = 2. * o.port_spacing + 2. * eff_corner;
            let single = ports.len() == 1 && locked_dim < reach;
            let peer_edges: Vec<_> = if locked || (ports.len() == 1 && !single) {
                Vec::new()
            } else {
                incident[i]
                    .iter()
                    .copied()
                    .filter(|(_, p, _)| p.side == side)
                    .collect()
            };
            if ports.len() >= 2 {
                let mut facing_counts: OrderedMap<usize, usize> = OrderedMap::new();
                for &(_, _, q) in &peer_edges {
                    let Some(q) = q else { continue };
                    let peer_locked = if horiz {
                        w_locked[q.node]
                    } else {
                        h_locked[q.node]
                    };
                    if q.node != i && q.side == opp && !peer_locked {
                        *facing_counts.entry(q.node).or_default() += 1;
                    }
                }
                for (peer, count) in facing_counts {
                    if count >= 2 {
                        // A centered bundle has to leave space on either
                        // side for unrelated ports. Otherwise opposing
                        // exits force the entire bundle to jog in unison.
                        // On large faces the general crowding allowance
                        // below already supplies two spare pitches.
                        let reserve = if ports.len() > count
                            && ports.iter().all(|p| p.spec == PortConstraint::Free)
                            && peer_edges.iter().any(|(_, p, q)| {
                                q.is_some_and(|q| q.node == peer)
                                    && (p.target - if horiz { r.x } else { r.y }).abs() < 1e-3
                            }) {
                            (ports.len() - count).min(2)
                        } else {
                            0
                        };
                        length = length
                            .max((count - 1 + 2 * reserve) as f64 * o.port_spacing + 2. * o.corner);
                    }
                }
            }
            let peers: OrderedSet<&str> = peer_edges
                .iter()
                .map(|(e, _, _)| {
                    if e.source.node == scene.nodes[i].id {
                        e.target.node.as_str()
                    } else {
                        e.source.node.as_str()
                    }
                })
                .collect();
            // When both faces are busy, keep a central slot for an
            // aligned through connection. A lone port facing three slots
            // needs enough travel to reach the top or bottom slot too.
            if !locked
                && ((single && peers.len() == 1) || (ports.len() == 2 && peers.len() == 2))
                && ports.iter().all(|p| matches!(p.spec, PortConstraint::Free))
                && peer_edges.iter().any(|(_, p, q)| {
                    let Some(q) = q else { return false };
                    let center = if horiz { r.x } else { r.y };
                    if (p.target - center).abs() > o.port_spacing * 0.5 + 1e-6 || q.side != opp {
                        return false;
                    }
                    let mut slots = by_node[q.node].iter().filter(|peer| peer.side == opp);
                    if !single {
                        return slots.nth(1).is_some();
                    }
                    // A balanced fan already has a central slot.
                    // Only asymmetric neighbors displace it.
                    let skew = slots.fold(0i32, |s, peer| {
                        s + if peer.target > center + 1e-3 {
                            1
                        } else if peer.target < center - 1e-3 {
                            -1
                        } else {
                            0
                        }
                    });
                    skew.abs() >= 2
                })
            {
                length = length.max(reach);
            }
            // Match a short bundle of fixed peer anchors without depending
            // on either center. A translation during a drag must not change
            // the size. Skip widely separated slots on tall records.
            if peers.len() == 1
                && peer_edges.len() == ports.len()
                && ports.iter().all(|p| matches!(p.spec, PortConstraint::Free | PortConstraint::FixedSide { .. }))
                && peer_edges.iter().all(|(e, _, _)| {
                    let peer = if e.source.node == scene.nodes[i].id { &e.target } else { &e.source };
                    matches!(peer.constraint, PortConstraint::FixedPos { side, .. } | PortConstraint::FixedRatio { side, .. } if side == opp)
                })
            {
                let (lo, hi) = ports.iter().map(|p| p.target).fold(
                    (f64::INFINITY, f64::NEG_INFINITY),
                    |(lo, hi), t| (lo.min(t), hi.max(t))
                );
                let needed = hi - lo + 2. * eff_corner;
                if needed <= locked_dim + o.port_spacing {
                    length = length.max(needed);
                }
            }
            let unconstrained_bundle = !locked
                && ports.len() >= 2
                && peers.len() == 1
                && peer_edges.len() == ports.len()
                && peer_edges
                    .iter()
                    .any(|(e, _, _)| !e.label.trim().is_empty())
                && peer_edges.iter().all(|(e, _, _)| {
                    matches!(
                        e.source.constraint,
                        PortConstraint::Free | PortConstraint::FixedSide { .. }
                    ) && matches!(
                        e.target.constraint,
                        PortConstraint::Free | PortConstraint::FixedSide { .. }
                    )
                })
                && (!horiz
                    || peer_edges
                        .iter()
                        .all(|(_, _, q)| q.is_some_and(|q| q.node != i && q.side == opp)));
            if unconstrained_bundle {
                let mut bundle = Bundle::default();
                for (e, _, _) in peer_edges {
                    bundle.push_text(&crate::labels::connection_text(scene, e));
                }
                length = length.max(bundle.span(horiz, o));
            }
            let unconstrained_ports = ports
                .iter()
                .filter(|p| !matches!(p.spec, PortConstraint::FixedPos { .. }))
                .count();
            if !locked && unconstrained_ports > 3 {
                length = length.max(busy_face_length(unconstrained_ports, o));
            }
            let mut ratios = Vec::new();
            let movable = ports
                .iter()
                .filter(|p| {
                    !matches!(
                        p.spec,
                        PortConstraint::FixedPos { .. } | PortConstraint::FixedRatio { .. }
                    )
                })
                .count();
            for p in &ports {
                match p.spec {
                    PortConstraint::FixedPos { offset_grid, .. } => {
                        let node = &scene.nodes[i];
                        let is_rec = !horiz && is_record_shape(&node.shape);
                        let pos = if is_rec {
                            record_slot_offset(node, offset_grid, o.grid)
                        } else {
                            offset_grid * o.grid
                        };
                        let min_pos = if is_rec {
                            class_header_height(node) + 12. - 1e-6
                        } else {
                            eff_corner - 1e-6
                        };
                        let trail = if is_rec { 16. } else { eff_corner };
                        if locked && (pos < min_pos || pos > locked_dim - trail + 1e-6) {
                            return Err(Error::Layout(format!(
                                "fixed port {} exceeds locked face length",
                                p.key
                            )));
                        }
                        // A free attachment must still fit beside an unused
                        // fixed slot. Counting ports alone misses the clearance
                        // consumed by a slot close to the start of the side.
                        length = length.max(pos + movable as f64 * o.port_spacing + trail);
                    }
                    PortConstraint::FixedRatio { ratio, .. } => {
                        if ratio <= 0. || ratio >= 1. {
                            return Err(Error::Layout("port ratio must be in (0,1)".into()));
                        }
                        if locked {
                            let pos = ratio * locked_dim;
                            if pos < eff_corner - 1e-6 || pos > locked_dim - eff_corner + 1e-6 {
                                return Err(Error::Layout(format!(
                                    "fixed ratio port {} violates corner clearance on locked face",
                                    p.key
                                )));
                            }
                        }
                        length = length.max(eff_corner / ratio.min(1. - ratio));
                        ratios.push(ratio);
                    }
                    _ => {}
                }
            }
            ratios.stable_sort_by(f64::total_cmp);
            for pair in ratios.windows(2) {
                let difference = pair[1] - pair[0];
                if difference <= f64::EPSILON {
                    return Err(Error::Layout(
                        "distinct ports cannot share the same fixed ratio".into(),
                    ));
                }
                length = length.max(o.port_spacing / difference);
            }
            if !length.is_finite() {
                return Err(Error::Layout(
                    "port perimeter exceeds finite coordinate range".into(),
                ));
            }
            if locked {
                let min_span =
                    ports.len().saturating_sub(1) as f64 * o.port_spacing + 2. * eff_corner;
                if min_span > locked_dim + 1e-6 {
                    return Err(Error::Layout(format!(
                        "ports on {} exceed locked face length",
                        scene.nodes[i].id
                    )));
                }
            } else if horiz {
                r.w = r.w.max(length);
            } else {
                r.h = r.h.max(length);
            }
        }
        if crate::shapes::circular(&scene.nodes[i].shape) {
            r.w = circle_diameter(&scene.nodes[i], r.w, r.h, w_locked[i], h_locked[i])?;
            r.h = r.w;
        }
    }
    Ok(())
}
/// Candidate lattice positions in one gap between fixed anchors. In a gap
/// with k movable ports an optimal contiguous block of slots can be slid
/// until it reaches a boundary or a preferred position (absolute cost).
/// Thus k neighbors on either side of each preference suffice, even if a
/// large size lock or tiny pitch would admit billions of unused slots.
fn gap_slots(lo: f64, hi: f64, pitch: f64, preferred: &[f64], out: &mut Vec<f64>) {
    if hi + 1e-6 < lo || preferred.is_empty() {
        return;
    }
    let n = preferred.len();
    let last = ((hi + 1e-6 - lo) / pitch).floor();
    if last <= (n as f64 + 2.) * (2. * n as f64 + 1.) {
        out.extend((0..=last as usize).map(|i| lo + i as f64 * pitch));
        return;
    }
    let start = out.len();
    for &value in preferred.iter().chain([&lo, &hi]) {
        let slot = ((value.max(lo).min(hi) - lo) / pitch).round().min(last);
        let center = if slot.is_finite() {
            lo + slot * pitch
        } else {
            value
        };
        for k in -(n as isize)..=n as isize {
            let t = center + k as f64 * pitch;
            if lo <= t && t <= hi + 1e-6 {
                out.push(t);
            }
        }
    }
    out[start..].stable_sort_by(f64::total_cmp);
    out.dedup_by(|a, b| (*a - *b).abs() < pitch * 0.5 || *a == *b);
}

#[derive(PartialEq)]
enum PortAlignment {
    Facing,
    Bundle,
    Retained,
}

#[allow(clippy::needless_range_loop)]
fn assign_ports<'a>(
    scene: &SceneGraph,
    o: &LayoutOptions,
    requests: &'a [PortRequest],
    rects: &[Rect],
    pins: &[(Option<f64>, Option<f64>)],
    alignment: PortAlignment,
    out: &mut Layout,
) -> Result<(), Error> {
    let align_facing = alignment == PortAlignment::Facing;
    let align_leaves = alignment == PortAlignment::Bundle;
    let mut side_orders: Vec<(usize, Side, Vec<&'a PortRequest>, bool)> = Vec::new();
    // Resolve each endpoint once. A named port can occur on many edges,
    // and a face can serve many peers. Retain declaration order in both.
    let req_by_key = port_indices(requests);
    let face = |i: usize, side: Side| 4 * i + side as usize;
    let mut by_face = vec![Vec::new(); rects.len() * 4];
    let mut node_port_count = vec![0usize; rects.len()];
    for p in requests {
        by_face[face(p.node, p.side)].push(p);
        node_port_count[p.node] += 1;
    }
    let peer_anchor_pt = |req: &PortRequest| -> Point {
        let r = rects[req.node];
        let horiz = matches!(req.side, Side::N | Side::S);
        let t = match req.spec {
            PortConstraint::FixedRatio { ratio, .. } => {
                if horiz {
                    r.left() + ratio * r.w
                } else {
                    r.top() + ratio * r.h
                }
            }
            PortConstraint::FixedPos { offset_grid, .. } => {
                if horiz {
                    r.left() + offset_grid * o.grid
                } else {
                    r.top() + record_slot_offset(&scene.nodes[req.node], offset_grid, o.grid)
                }
            }
            _ => {
                if horiz {
                    r.x
                } else {
                    r.y
                }
            }
        };
        match req.side {
            Side::N => Point::new(t, r.top()),
            Side::S => Point::new(t, r.bottom()),
            Side::E => Point::new(r.right(), t),
            Side::W => Point::new(r.left(), t),
        }
    };
    let mut peers = vec![None; requests.len()];
    let mut pairs = Vec::with_capacity(scene.edges.len());
    for e in &scene.edges {
        let (Some(&a), Some(&b)) = (
            req_by_key.get(port_key(e, true).as_str()),
            req_by_key.get(port_key(e, false).as_str()),
        ) else {
            continue;
        };
        peers[a] = Some(peer_anchor_pt(&requests[b]));
        peers[b] = Some(peer_anchor_pt(&requests[a]));
        if requests[a].node != requests[b].node {
            pairs.push((a, b));
        }
    }
    let peer_at = |key: &str| peers[req_by_key[key]];
    let write_port = |node: &Node, r: Rect, side: Side, t: f64, key: &str, out: &mut Layout| {
        out.ports
            .insert(key.to_string(), PortPlacement::at(node, r, side, t, key, o));
    };
    let is_fixed_spec = |spec: &PortConstraint| {
        matches!(
            spec,
            PortConstraint::FixedPos { .. } | PortConstraint::FixedRatio { .. }
        )
    };
    let is_order_spec = |spec: &PortConstraint| matches!(spec, PortConstraint::FixedOrder { .. });
    // Use the same corner inset in the independent and coupled projections.
    // A single peer face gets parallel tracks, a fan keeps even intervals.
    let track_grid = |ps: &[&PortRequest], side: Side, len: f64| {
        let count = ps.len();
        let pitch = len / (count + 1) as f64;
        let inset = (2. * o.corner).max(o.port_spacing);
        if count >= 2
            && pitch > o.corner
            && scene.strata.is_empty()
            && ps.iter().any(|p| peer_at(&p.key).is_none())
        {
            // Keep an empty slot clear of the nearest attached line.
            let margin = o.corner.max(o.port_spacing).min(pitch);
            (margin, (len - 2. * margin) / (count - 1) as f64)
        } else if count >= 2
            && pitch > inset
            && matches!(side, Side::E | Side::W)
            && let Some(peer) = peer_at(&ps[0].key)
            && ps.iter().all(|p| {
                matches!(
                    p.spec,
                    PortConstraint::Free | PortConstraint::FixedSide { .. }
                ) && peer_at(&p.key) == Some(peer)
            })
        {
            (inset, (len - 2. * inset) / (count - 1) as f64)
        } else {
            (pitch, pitch)
        }
    };
    for (i, node) in scene.nodes.iter().enumerate() {
        for side in [Side::N, Side::E, Side::S, Side::W] {
            let mut ps = by_face[face(i, side)].clone();
            if ps.is_empty() {
                continue;
            }
            let reverse = matches!(side, Side::S | Side::W);
            let r = rects[i];
            let (nx, ny) = side.normal();
            let (tx, ty) = (-ny, nx);
            let face_mid = match side {
                Side::N => Point::new(r.x, r.top()),
                Side::S => Point::new(r.x, r.bottom()),
                Side::E => Point::new(r.right(), r.y),
                Side::W => Point::new(r.left(), r.y),
            };
            let cw_angle = |key: &str| -> f64 {
                peer_at(key).map_or(0., |pt| {
                    let dx = pt.x - face_mid.x;
                    let dy = pt.y - face_mid.y;
                    let fwd = dx * nx + dy * ny;
                    let cw = dx * tx + dy * ty;
                    crate::math::atan2(cw, fwd)
                })
            };
            ps.stable_sort_by(|a, b| {
                // Quantization gives a transitive tie group. Pairwise epsilon
                // comparisons can report A=B, B=C but A<C during sort.
                let order = if (a.target * 100.).round() == (b.target * 100.).round() {
                    cw_angle(&a.key).total_cmp(&cw_angle(&b.key))
                } else if reverse {
                    b.target.total_cmp(&a.target)
                } else {
                    a.target.total_cmp(&b.target)
                };
                order.then_with(|| {
                    if reverse {
                        b.key.cmp(&a.key)
                    } else {
                        a.key.cmp(&b.key)
                    }
                })
            });
            let positions: Vec<_> = ps
                .iter()
                .enumerate()
                .filter(|(_, p)| is_order_spec(&p.spec))
                .map(|(k, _)| k)
                .collect();
            let mut ordered_ports: Vec<_> = positions.iter().map(|k| ps[*k]).collect();
            ordered_ports.stable_sort_by_key(|p| {
                if let PortConstraint::FixedOrder { order, .. } = p.spec {
                    order
                } else {
                    0
                }
            });
            for (k, p) in positions.into_iter().zip(ordered_ports) {
                ps[k] = p;
            }
            let r = rects[i];
            let horiz_side = matches!(side, Side::N | Side::S);
            let len = if horiz_side { r.w } else { r.h };
            let corner = o.corner.min(len / 4.);
            let count = ps.len();
            let hdr_hi = if node.container && side == Side::N {
                container_header_rect(node, r)
                    .map(|h| (h.right() - r.left() + 12.).min(len - corner))
                    .unwrap_or(corner)
                    .max(corner)
            } else {
                corner
            };
            let mut fixed_pos = vec![None; count];
            for (j, p) in ps.iter().enumerate() {
                fixed_pos[j] = match p.spec {
                    PortConstraint::FixedRatio { ratio, .. } => Some(if reverse {
                        len - ratio * len
                    } else {
                        ratio * len
                    }),
                    PortConstraint::FixedPos { offset_grid, .. } => {
                        let off = if horiz_side {
                            offset_grid * o.grid
                        } else {
                            record_slot_offset(node, offset_grid, o.grid)
                        };
                        Some(if reverse { len - off } else { off })
                    }
                    _ => None,
                };
            }
            let fixed_order_indices: Vec<usize> =
                (0..count).filter(|&j| is_order_spec(&ps[j].spec)).collect();
            let (start, pitch) = track_grid(&ps, side, len);
            let mut desired: Vec<f64> = (0..count).map(|j| start + j as f64 * pitch).collect();
            // A wide fan can grow its hub on one face and leave two or
            // three near-misses on the other. Snap the entire group when
            // the peer centers fit within two stubs of their slots,
            // preserving order and corner clearance.
            if !align_facing
                && count > 1
                && !node.container
                && node.ports.is_empty()
                && ps.iter().all(|p| p.spec == PortConstraint::Free)
            {
                let target = |p: &PortRequest| {
                    let t = p.target - if horiz_side { r.left() } else { r.top() };
                    if reverse { len - t } else { t }
                };
                if ps.iter().zip(&desired).all(|(p, &d)| {
                    let t = target(p);
                    t >= corner && t <= len - corner && (t - d).abs() <= 2. * o.stub
                }) && ps
                    .windows(2)
                    .all(|w| target(w[1]) - target(w[0]) >= o.port_spacing)
                {
                    for (d, p) in desired.iter_mut().zip(&ps) {
                        *d = target(p);
                    }
                }
            }
            for j in 0..count {
                if let Some(v) = fixed_pos[j] {
                    desired[j] = v;
                }
            }
            // Monotonic slot allocation into gaps between fixed anchors, preserving
            // both [lo_bound, len - corner] clearance and hard FixedOrder chains.
            type SlotPlan = (Vec<f64>, Vec<(usize, f64)>);
            let try_slot_plan = |lo_bound: f64| -> Option<SlotPlan> {
                let mut anchors: Vec<(usize, f64)> = (0..count)
                    .filter_map(|j| fixed_pos[j].map(|v| (j, v)))
                    .collect();
                anchors.stable_sort_by(|a, b| a.1.total_cmp(&b.1).then(a.0.cmp(&b.0)));
                let unfixed: Vec<usize> = (0..count)
                    .filter(|&j| !is_fixed_spec(&ps[j].spec))
                    .collect();
                let mut new_desired = desired.clone();
                if lo_bound > corner + 1e-6 && anchors.is_empty() {
                    let scale_span = (len - corner - lo_bound).max(0.);
                    for (idx, &j) in unfixed.iter().enumerate() {
                        new_desired[j] =
                            lo_bound + (idx as f64 + 0.5) * scale_span / unfixed.len() as f64;
                    }
                }
                let preferred: Vec<_> = unfixed.iter().map(|&j| new_desired[j]).collect();
                let mut available = Vec::new();
                let mut begin = lo_bound;
                for end in anchors
                    .iter()
                    .filter(|&&(_, v)| v >= lo_bound - 1e-6)
                    .map(|(_, v)| v - o.port_spacing)
                    .chain(std::iter::once(len - corner))
                {
                    let hi = end.min(len - corner);
                    gap_slots(begin, hi, o.port_spacing, &preferred, &mut available);
                    let anchor_t = end + o.port_spacing;
                    begin = begin.max(anchor_t + o.port_spacing);
                }
                if available.len() < unfixed.len() {
                    return None;
                }
                let m = available.len();
                let mut used = vec![false; m];
                let k_len = fixed_order_indices.len();
                if k_len > 0 {
                    let mut dp = vec![vec![f64::INFINITY; m]; k_len];
                    let mut prev = vec![vec![0usize; m]; k_len];
                    for p in 0..m {
                        dp[0][p] = (available[p] - new_desired[fixed_order_indices[0]]).abs();
                    }
                    for k in 1..k_len {
                        let mut best_val = f64::INFINITY;
                        let mut best_q = 0usize;
                        for p in k..m {
                            if dp[k - 1][p - 1] < best_val {
                                best_val = dp[k - 1][p - 1];
                                best_q = p - 1;
                            }
                            if best_val.is_finite() {
                                dp[k][p] = best_val
                                    + (available[p] - new_desired[fixed_order_indices[k]]).abs();
                                prev[k][p] = best_q;
                            }
                        }
                    }
                    let last_p = ((k_len - 1)..m)
                        .min_by(|&a, &b| dp[k_len - 1][a].total_cmp(&dp[k_len - 1][b]))?;
                    if !dp[k_len - 1][last_p].is_finite() {
                        return None;
                    }
                    let mut chosen = vec![0usize; k_len];
                    let mut cur = last_p;
                    for k in (0..k_len).rev() {
                        chosen[k] = cur;
                        if k > 0 {
                            cur = prev[k][cur];
                        }
                    }
                    for (k, &slot_idx) in chosen.iter().enumerate() {
                        used[slot_idx] = true;
                        new_desired[fixed_order_indices[k]] = available[slot_idx];
                    }
                }
                let free_only: Vec<usize> = unfixed
                    .into_iter()
                    .filter(|&j| !is_order_spec(&ps[j].spec))
                    .collect();
                for j in free_only {
                    let ideal = new_desired[j];
                    let slot_idx = (0..m).filter(|&s| !used[s]).min_by(|&a, &b| {
                        (available[a] - ideal)
                            .abs()
                            .total_cmp(&(available[b] - ideal).abs())
                            .then(a.cmp(&b))
                    })?;
                    used[slot_idx] = true;
                    new_desired[j] = available[slot_idx];
                }
                let mut new_ordered: Vec<(usize, f64)> =
                    (0..count).map(|j| (j, new_desired[j])).collect();
                new_ordered.stable_sort_by(|a, b| a.1.total_cmp(&b.1).then(a.0.cmp(&b.0)));
                Some((new_desired, new_ordered))
            };
            let hdr_clear_unfixed = hdr_hi > corner + 1e-6;
            let mut used_hdr_lo = false;
            let mut ordered: Vec<(usize, f64)> = (0..count).map(|j| (j, desired[j])).collect();
            let order_preserved = |ord: &[(usize, f64)]| {
                let mut prev_pos = None;
                for &fo in &fixed_order_indices {
                    let pos = ord.iter().position(|&(j, _)| j == fo).unwrap();
                    if let Some(p) = prev_pos
                        && p >= pos
                    {
                        return false;
                    }
                    prev_pos = Some(pos);
                }
                true
            };
            let plan_feasible = |ord: &[(usize, f64)], lo: f64| {
                let mut lower = lo;
                ord.iter().all(|&(j, t)| {
                    let value = if fixed_pos[j].is_some() {
                        t
                    } else {
                        t.max(lower)
                    };
                    let ok = value >= lower - 1e-6 && value <= len - corner + 1e-6;
                    lower = value + o.port_spacing;
                    ok
                }) && order_preserved(ord)
            };
            if hdr_clear_unfixed
                && let Some((nd, no)) = try_slot_plan(hdr_hi)
                && order_preserved(&no)
            {
                desired = nd;
                ordered = no;
                used_hdr_lo = true;
            } else {
                ordered.stable_sort_by(|a, b| a.1.total_cmp(&b.1).then(a.0.cmp(&b.0)));
                if (ps.iter().any(|p| is_fixed_spec(&p.spec)) || !order_preserved(&ordered))
                    && !plan_feasible(&ordered, corner)
                    && let Some((nd, no)) = try_slot_plan(corner)
                {
                    desired = nd;
                    ordered = no;
                }
            }
            let mut cs = Vec::new();
            for j in 0..count {
                if let Some(v) = fixed_pos[j] {
                    cs.push(Constraint::fixed(j, v));
                }
            }
            for pair in ordered.windows(2) {
                cs.push(Constraint::separation(pair[0].0, pair[1].0, o.port_spacing));
            }
            for pair in fixed_order_indices.windows(2) {
                cs.push(Constraint::separation(pair[0], pair[1], o.port_spacing));
            }
            if !ordered.is_empty() {
                let first_j = ordered[0].0;
                let last_j = ordered[ordered.len() - 1].0;
                let lo_bound = if used_hdr_lo && fixed_pos[first_j].is_none() {
                    hdr_hi
                } else {
                    corner
                };
                cs.push(Constraint {
                    coefficients: vec![(first_j, 1.)],
                    rhs: lo_bound,
                    equality: false,
                });
                cs.push(Constraint {
                    coefficients: vec![(last_j, -1.)],
                    rhs: -(len - corner),
                    equality: false,
                });
            }
            let positions = solver::project(&desired, &vec![1.; count], &cs)?;
            for (j, p) in ps.iter().enumerate() {
                let mut t = positions[j];
                if t < corner - 1e-5 || t > len - corner + 1e-5 {
                    return Err(Error::Layout(format!(
                        "port clearance conflict at {}",
                        p.key
                    )));
                }
                if reverse {
                    t = len - t;
                }
                write_port(node, r, side, t, &p.key, out);
            }
            let final_ps: Vec<&'a PortRequest> = ordered.into_iter().map(|(j, _)| ps[j]).collect();
            if !final_ps.is_empty() {
                side_orders.push((i, side, final_ps, used_hdr_lo));
            }
        }
    }
    let can_align = |&(a, b): &(usize, usize)| {
        let (ra, rb) = (&requests[a], &requests[b]);
        let (ai, bi) = (ra.node, rb.node);
        // At a corner of a perimeter the outer port shares a face with
        // one spoke. Solve the facing pair together so both ends can
        // contribute their available travel, even on a sloped outline.
        let corner = align_leaves
            && matches!(
                (
                    by_face[face(ai, ra.side)].len(),
                    by_face[face(bi, rb.side)].len()
                ),
                (1, 2) | (2, 1)
            )
            && match ra.side {
                Side::E | Side::W => (rects[ai].y - rects[bi].y).abs() < 1e-6,
                Side::N | Side::S => (rects[ai].x - rects[bi].x).abs() < 1e-6,
            };
        is_fixed_spec(&ra.spec)
            || is_fixed_spec(&rb.spec)
            || corner
            || (align_facing
                && ((pins[ai] == (None, None) && pins[bi] == (None, None))
                    || (rects[ai].x - rects[bi].x).abs() < 1e-6
                    || (rects[ai].y - rects[bi].y).abs() < 1e-6))
    };
    let diamond = |i: usize| matches!(scene.nodes[i].shape.as_str(), "diamond" | "decision");
    let coupled = side_orders.windows(2).any(|f| {
        f[0].0 == f[1].0
            && diamond(f[0].0)
            && matches!(f[0].1, Side::N | Side::S) != matches!(f[1].1, Side::N | Side::S)
    });
    if coupled || align_leaves || pairs.iter().any(can_align) {
        let mut facing_peers = vec![Vec::new(); requests.len()];
        let mut distinct = vec![Vec::new(); by_face.len()];
        for &(a, b) in &pairs {
            let (pa, pb) = (&requests[a], &requests[b]);
            let (ai, bi) = (pa.node, pb.node);
            for (p, peer) in [(pa, bi), (pb, ai)] {
                let group = &mut distinct[face(p.node, p.side)];
                // Only the distinction between a pair and a fan matters.
                if group.len() < 3 && !group.contains(&peer) {
                    group.push(peer);
                }
            }
            if !can_align(&(a, b)) {
                continue;
            }
            let valid_facing = match (pa.side, pb.side) {
                (Side::E, Side::W) => rects[ai].right() + 2. * o.stub <= rects[bi].left() + 1e-6,
                (Side::W, Side::E) => rects[bi].right() + 2. * o.stub <= rects[ai].left() + 1e-6,
                (Side::S, Side::N) => rects[ai].bottom() + 2. * o.stub <= rects[bi].top() + 1e-6,
                (Side::N, Side::S) => rects[bi].bottom() + 2. * o.stub <= rects[ai].top() + 1e-6,
                _ => false,
            };
            if valid_facing {
                facing_peers[a].push(b);
                facing_peers[b].push(a);
            }
        }
        if coupled || facing_peers.iter().any(|v| !v.is_empty()) {
            let mut port_meta = vec![None; requests.len()];
            for (face_idx, (_, _, ps, _)) in side_orders.iter().enumerate() {
                for (j, p) in ps.iter().enumerate() {
                    port_meta[req_by_key[p.key.as_str()]] = Some((face_idx, j));
                }
            }
            // The solver already partitions independent components. Keep the
            // two axes in the same problem so ports on adjacent faces of a
            // diamond can separate along the shared sloping edge.
            let mut total_vars = 0;
            let mut face_base = Vec::with_capacity(side_orders.len());
            for (_, _, ps, _) in &side_orders {
                face_base.push(total_vars);
                total_vars += ps.len();
            }
            let mut desired = vec![0.; total_vars];
            let mut weights = vec![1.; total_vars];
            let mut cs = Vec::new();
            let mut l1_terms = Vec::new();
            let mut mutual_seen: OrderedSet<(usize, usize)> = OrderedSet::new();
            let mut active = [false; 2];

            for (face_idx, &(i, side, ref ps, used_hdr_lo)) in side_orders.iter().enumerate() {
                let horiz_axis = matches!(side, Side::N | Side::S);
                let base = face_base[face_idx];
                let r = rects[i];
                let len = if horiz_axis { r.w } else { r.h };
                let corner = o.corner.min(len / 4.);
                if len < 2. * corner - 1e-6 {
                    continue;
                }
                let hdr_lo = if used_hdr_lo {
                    container_header_rect(&scene.nodes[i], r)
                        .map(|h| (h.right() - r.left() + 12.).min(len - corner))
                        .unwrap_or(corner)
                        .max(corner)
                } else {
                    corner
                };
                let reverse = matches!(side, Side::S | Side::W);
                let count = ps.len();
                let face_origin = if horiz_axis { r.left() } else { r.top() };
                let (aff_s, aff_c) = if reverse {
                    (-1., face_origin + len)
                } else {
                    (1., face_origin)
                };

                let first_fixed = is_fixed_spec(&ps[0].spec);
                cs.push(Constraint {
                    coefficients: vec![(base, 1.)],
                    rhs: if first_fixed { corner } else { hdr_lo },
                    equality: false,
                });
                cs.push(Constraint {
                    coefficients: vec![(base + count - 1, -1.)],
                    rhs: -(len - corner),
                    equality: false,
                });
                let mut order_items: Vec<(usize, u32)> = ps
                    .iter()
                    .enumerate()
                    .filter_map(|(j, p)| match p.spec {
                        PortConstraint::FixedOrder { order, .. } => Some((j, order)),
                        _ => None,
                    })
                    .collect();
                order_items.stable_sort_by_key(|&(j, order)| (order, j));
                for pair in order_items.windows(2) {
                    cs.push(Constraint::separation(
                        base + pair[0].0,
                        base + pair[1].0,
                        o.port_spacing,
                    ));
                }

                let (start, pitch) = track_grid(ps, side, len);
                for (j, p) in ps.iter().enumerate() {
                    let v = base + j;
                    let base_t = start + j as f64 * pitch;
                    let fixed = match p.spec {
                        PortConstraint::FixedRatio { ratio, .. } => Some(if reverse {
                            len - ratio * len
                        } else {
                            ratio * len
                        }),
                        PortConstraint::FixedPos { offset_grid, .. } => {
                            let off = if matches!(side, Side::N | Side::S) {
                                offset_grid * o.grid
                            } else {
                                record_slot_offset(&scene.nodes[i], offset_grid, o.grid)
                            };
                            Some(if reverse { len - off } else { off })
                        }
                        _ => None,
                    };
                    if let Some(fv) = fixed {
                        desired[v] = fv;
                        weights[v] = 1.;
                        cs.push(Constraint::fixed(v, fv));
                    } else {
                        desired[v] = base_t;
                        weights[v] = if node_port_count[i] >= 3 && count == 1 {
                            0.1
                        } else {
                            1.
                        };
                        let peers = &facing_peers[req_by_key[p.key.as_str()]];
                        if !peers.is_empty() {
                            let mut uni_targets = Vec::new();
                            for &other in peers {
                                let peer = &requests[other];
                                let peer_idx = peer.node;
                                let peer_face = face(peer_idx, peer.side);
                                if count == 1 && distinct[peer_face].len() >= 3 {
                                    continue;
                                }
                                let pr = rects[peer_idx];
                                let peer_len = if horiz_axis { pr.w } else { pr.h };
                                let peer_corner = o.corner.min(peer_len / 4.);
                                let (ov_lo, ov_hi) = if horiz_axis {
                                    (
                                        (r.left() + hdr_lo).max(pr.left() + peer_corner),
                                        (r.right() - corner).min(pr.right() - peer_corner),
                                    )
                                } else {
                                    (
                                        (r.top() + hdr_lo).max(pr.top() + peer_corner),
                                        (r.bottom() - corner).min(pr.bottom() - peer_corner),
                                    )
                                };
                                if ov_lo > ov_hi + 1e-6 {
                                    continue;
                                }
                                // Two faces can just touch. Their independently
                                // computed ends can disagree by a few ulps.
                                let ov_hi = ov_hi.max(ov_lo);
                                let peer_pt = out.ports[&peer.key].point;
                                let target = if horiz_axis { peer_pt.x } else { peer_pt.y };
                                let coord = target.clamp(ov_lo, ov_hi);
                                // Clipping a fixed peer to the nearest corner cannot
                                // give a straight run. Keep a lone free port centered
                                // so there is space for both turns of the offset.
                                if count == 1
                                    && peers.len() == 1
                                    && is_fixed_spec(&peer.spec)
                                    && (coord - target).abs() > 1e-6
                                {
                                    continue;
                                }
                                let (p0, p1) = if horiz_axis {
                                    (
                                        Point::new(coord, r.bottom().min(pr.bottom())),
                                        Point::new(coord, r.top().max(pr.top())),
                                    )
                                } else {
                                    (
                                        Point::new(r.right().min(pr.right()), coord),
                                        Point::new(r.left().max(pr.left()), coord),
                                    )
                                };
                                let blocked = rects.iter().enumerate().any(|(k, rk)| {
                                    k != i
                                        && k != peer_idx
                                        && !scene.nodes[k].container
                                        && rk.inflate(o.margin).blocks(p0, p1)
                                });
                                if blocked {
                                    continue;
                                }
                                active[horiz_axis as usize] = true;
                                let peer_fan_skip = by_face[peer_face].len() == 1
                                    && distinct[face(i, side)].len() >= 3;
                                if peers.len() == 1
                                    && facing_peers[other].len() == 1
                                    && !is_fixed_spec(&peer.spec)
                                    && !peer_fan_skip
                                    && let Some((p_face, p_j)) = port_meta[other]
                                {
                                    let p_side = peer.side;
                                    let pv = face_base[p_face] + p_j;
                                    let pair_id = (v.min(pv), v.max(pv));
                                    if mutual_seen.insert(pair_id) {
                                        let p_len = if horiz_axis { pr.w } else { pr.h };
                                        let p_orig = if horiz_axis { pr.left() } else { pr.top() };
                                        let (ps_aff, pc_aff) =
                                            if matches!(p_side, Side::S | Side::W) {
                                                (-1., p_orig + p_len)
                                            } else {
                                                (1., p_orig)
                                            };
                                        l1_terms.push(L1Term::new(
                                            vec![(v, aff_s), (pv, -ps_aff)],
                                            pc_aff - aff_c,
                                            500.,
                                        ));
                                    }
                                } else {
                                    let t_raw = if horiz_axis {
                                        coord - r.left()
                                    } else {
                                        coord - r.top()
                                    };
                                    let param = if reverse { len - t_raw } else { t_raw };
                                    uni_targets.push(param.clamp(hdr_lo, len - corner));
                                }
                            }
                            if !uni_targets.is_empty() {
                                desired[v] =
                                    uni_targets.iter().sum::<f64>() / uni_targets.len() as f64;
                                weights[v] = 12.;
                            }
                        }
                    }
                    if j > 0 {
                        cs.push(Constraint::separation(v - 1, v, o.port_spacing));
                    }
                }
            }
            let base_constraints = cs.len();
            if coupled {
                let mut start = 0;
                for (idx, &(i, side, ref ps, _)) in side_orders.iter().enumerate() {
                    if side_orders[start].0 != i {
                        start = idx;
                    }
                    if !diamond(i) {
                        continue;
                    }
                    // t grows clockwise on every face. The last port on
                    // this face and the first port on the next must leave
                    // at least one pitch along the diagonal. In fractions
                    // of face length that distance is (1/2 - t1 + t2)
                    // times the full diagonal of the bounding rectangle.
                    let next = if side == Side::W { start } else { idx + 1 };
                    let Some(&(j, adjacent, _, _)) = side_orders.get(next) else {
                        continue;
                    };
                    if i != j
                        || !matches!(
                            (side, adjacent),
                            (Side::N, Side::E)
                                | (Side::E, Side::S)
                                | (Side::S, Side::W)
                                | (Side::W, Side::N)
                        )
                    {
                        continue;
                    }
                    let r = rects[i];
                    let (a, b) = if matches!(side, Side::N | Side::S) {
                        (r.w, r.h)
                    } else {
                        (r.h, r.w)
                    };
                    cs.push(Constraint {
                        coefficients: vec![
                            (face_base[idx] + ps.len() - 1, -b / a),
                            (face_base[next], 1.),
                        ],
                        rhs: b * (o.port_spacing / a.hypot(b) - 0.5),
                        equality: false,
                    });
                }
            }
            if active.contains(&true) || coupled {
                let solve = |rows: &[Constraint]| {
                    solver::project_compacted(&desired, &weights, rows, &[], &l1_terms)
                };
                // Explicit author positions and the face order take precedence
                // when there is no room for a full pitch on the diagonal.
                if let Ok(solved) = solve(&cs).or_else(|err| {
                    if cs.len() > base_constraints {
                        solve(&cs[..base_constraints])
                    } else {
                        Err(err)
                    }
                }) {
                    for (face_idx, &(i, side, ref ps, _)) in side_orders.iter().enumerate() {
                        let horiz_axis = matches!(side, Side::N | Side::S);
                        if !active[horiz_axis as usize] && !diamond(i) {
                            continue;
                        }
                        let r = rects[i];
                        let len = if horiz_axis { r.w } else { r.h };
                        let corner = o.corner.min(len / 4.);
                        let reverse = matches!(side, Side::S | Side::W);
                        let base = face_base[face_idx];
                        let slice = &solved[base..base + ps.len()];
                        if slice
                            .iter()
                            .all(|&pos| pos >= corner - 1e-5 && pos <= len - corner + 1e-5)
                        {
                            let node = &scene.nodes[i];
                            for (j, p) in ps.iter().enumerate() {
                                let t = if reverse { len - slice[j] } else { slice[j] };
                                write_port(node, r, side, t, &p.key, out);
                            }
                        }
                    }
                }
            }
        }
        let is_free_or_side = |s: &PortConstraint| {
            matches!(
                s,
                PortConstraint::Free
                    | PortConstraint::FixedSide { .. }
                    | PortConstraint::FixedOrder { .. }
            )
        };
        for &(a, b) in &pairs {
            let both = can_align(&(a, b));
            if !both && !align_leaves {
                continue;
            }
            let (ra_req, rb_req) = (&requests[a], &requests[b]);
            let (ai, bi) = (ra_req.node, rb_req.node);
            let (ka, kb) = (&ra_req.key, &rb_req.key);
            let (Some(pa), Some(pb)) = (out.ports.get(ka), out.ports.get(kb)) else {
                continue;
            };
            let facing_pair = match (pa.side, pb.side) {
                (Side::E, Side::W) if rects[ai].right() <= rects[bi].left() + 1e-6 => Some(true),
                (Side::W, Side::E) if rects[bi].right() <= rects[ai].left() + 1e-6 => Some(true),
                (Side::S, Side::N) if rects[ai].bottom() <= rects[bi].top() + 1e-6 => Some(false),
                (Side::N, Side::S) if rects[bi].bottom() <= rects[ai].top() + 1e-6 => Some(false),
                _ => None,
            };
            let Some(horiz_axis) = facing_pair else {
                continue;
            };

            let a_sole = by_face[face(ai, pa.side)].len() == 1;
            let b_sole = by_face[face(bi, pb.side)].len() == 1;
            let (coord_a, coord_b) = if horiz_axis {
                (pa.point.y, pb.point.y)
            } else {
                (pa.point.x, pb.point.x)
            };
            let diff = (coord_a - coord_b).abs();
            if diff <= 1e-4 || diff >= 16. {
                continue;
            }

            let ra = rects[ai];
            let rb = rects[bi];
            let shape_name = |node_idx: usize| -> &str {
                let node = &scene.nodes[node_idx];
                if node.container && !is_record_shape(&node.shape) {
                    "container"
                } else {
                    &node.shape
                }
            };
            let can_snap_end = |node_idx: usize,
                                other_idx: usize,
                                side: Side,
                                key: &str,
                                spec: &PortConstraint,
                                old_coord: f64,
                                target_coord: f64,
                                peer_pt: Point|
             -> bool {
                if !is_free_or_side(spec) {
                    return false;
                }
                let r = rects[node_idx];
                let (face_min, face_max, len) = if horiz_axis {
                    (r.top(), r.bottom(), r.h)
                } else {
                    (r.left(), r.right(), r.w)
                };
                let eff_corner = o.corner.min(len / 4.);
                if target_coord < face_min + eff_corner - 1e-6
                    || target_coord > face_max - eff_corner + 1e-6
                {
                    return false;
                }
                let peers_ok = by_face[face(node_idx, side)]
                    .iter()
                    .filter(|p| p.key != key)
                    .filter_map(|p| out.ports.get(&p.key).filter(|other| other.side == side))
                    .all(|other| {
                        let other_coord = if horiz_axis {
                            other.point.y
                        } else {
                            other.point.x
                        };
                        (target_coord - other_coord).abs() >= o.port_spacing - 1e-4
                            && (old_coord < other_coord) == (target_coord < other_coord)
                            && (old_coord > other_coord) == (target_coord > other_coord)
                    });
                if !peers_ok {
                    return false;
                }
                let t = target_coord - face_min;
                let snapped_pt = crate::shapes::attachment(shape_name(node_idx), r, side, t);
                !(0..scene.nodes.len()).any(|k| {
                    k != node_idx
                        && k != other_idx
                        && !scene.nodes[k].container
                        && rects[k].inflate(o.margin).blocks(snapped_pt, peer_pt)
                })
            };

            // In a bundle the pitch at the hub is already fixed. A lone
            // port on the opposite face can still meet it directly.
            let a_can_snap = (both || (a_sole && !b_sole && ra_req.spec == PortConstraint::Free))
                && can_snap_end(
                    ai,
                    bi,
                    pa.side,
                    ka,
                    &ra_req.spec,
                    coord_a,
                    coord_b,
                    pb.point,
                );
            let b_can_snap = (both || (b_sole && !a_sole && rb_req.spec == PortConstraint::Free))
                && can_snap_end(
                    bi,
                    ai,
                    pb.side,
                    kb,
                    &rb_req.spec,
                    coord_b,
                    coord_a,
                    pa.point,
                );
            let snap_a = a_can_snap && (!b_can_snap || a_sole || !b_sole);
            let snap_b = !snap_a && b_can_snap;

            if snap_a {
                let t = if horiz_axis {
                    coord_b - ra.top()
                } else {
                    coord_b - ra.left()
                };
                write_port(&scene.nodes[ai], ra, pa.side, t, ka, out);
            } else if snap_b {
                let t = if horiz_axis {
                    coord_a - rb.top()
                } else {
                    coord_a - rb.left()
                };
                write_port(&scene.nodes[bi], rb, pb.side, t, kb, out);
            }
        }
    }
    Ok(())
}
fn triangulated_edges(points: &[delaunator::Point]) -> Vec<(usize, usize)> {
    let tri = delaunator::triangulate(points);
    let mut edges = Vec::with_capacity(tri.triangles.len());
    for t in tri.triangles.as_chunks::<3>().0 {
        for (a, b) in [(t[0], t[1]), (t[1], t[2]), (t[2], t[0])] {
            edges.push((a.min(b), a.max(b)));
        }
    }
    if edges.is_empty() {
        edges.extend((1..points.len()).map(|i| (i - 1, i)));
    }
    edges.stable_sort_by(Ord::cmp);
    edges.dedup();
    edges
}
fn delaunay_edges(scene: &SceneGraph, layout: &Layout) -> Vec<(usize, usize)> {
    let ids: Vec<_> = scene
        .nodes
        .iter()
        .enumerate()
        .filter_map(|(i, n)| {
            layout
                .nodes
                .get(&n.id)
                .map(|r| (i, delaunator::Point { x: r.x, y: r.y }))
        })
        .collect();
    triangulated_edges(
        &ids.iter()
            .map(|(_, p)| delaunator::Point { x: p.x, y: p.y })
            .collect::<Vec<_>>(),
    )
    .into_iter()
    .map(|(a, b)| (ids[a].0, ids[b].0))
    .collect()
}
pub fn stability(scene: &SceneGraph, prior: &Layout, current: &Layout) -> StabilityMetrics {
    let pairs: Vec<_> = scene
        .nodes
        .iter()
        .filter_map(|n| Some((*prior.nodes.get(&n.id)?, *current.nodes.get(&n.id)?)))
        .collect();
    if pairs.iter().all(|(a, b)| a.x == b.x && a.y == b.y) {
        return StabilityMetrics::default();
    }
    let n = pairs.len().max(1) as f64;
    let delta = Point::new(
        pairs.iter().map(|(a, b)| b.x - a.x).sum::<f64>() / n,
        pairs.iter().map(|(a, b)| b.y - a.y).sum::<f64>() / n,
    );
    let drift = pairs
        .iter()
        .map(|(a, b)| (b.x - a.x - delta.x).powi(2) + (b.y - a.y - delta.y).powi(2))
        .sum();
    let changed: Vec<_> = pairs
        .iter()
        .map(|(a, b)| a.x != b.x || a.y != b.y)
        .collect();
    let mut flips = 0;
    for (i, (a, b)) in pairs.iter().enumerate().filter(|(i, _)| changed[*i]) {
        for (j, (c, d)) in pairs.iter().enumerate() {
            if i == j || changed[j] && j < i {
                continue;
            }
            flips += usize::from((a.x - c.x) * (b.x - d.x) < -1.);
            flips += usize::from((a.y - c.y) * (b.y - d.y) < -1.);
        }
    }
    let mut distortion = 0.;
    // Use the already indexed surviving rectangles. Looking up both endpoints
    // in string-keyed maps for every triangle edge dominated local Wasm edits.
    let points: Vec<_> = pairs
        .iter()
        .map(|(a, _)| delaunator::Point { x: a.x, y: a.y })
        .collect();
    for (a, b) in triangulated_edges(&points) {
        let old = pairs[a].0.center().distance(pairs[b].0.center());
        let new = pairs[a].1.center().distance(pairs[b].1.center());
        distortion += ((new - old) / old.max(1.)).powi(2);
    }
    StabilityMetrics {
        translation: delta,
        squared_drift: drift,
        order_flips: flips,
        proximity_distortion: distortion,
    }
}
/// Check the final drawing, including the features that are added only
/// after a geometry candidate has won.
pub fn validate(scene: &SceneGraph, l: &Layout, o: &LayoutOptions) -> Result<(), Error> {
    validate_model(scene, o)?;
    validate_drawing(scene, l, o)?;
    if scene.zones.iter().any(|z| {
        let expected = zone_contour(scene, l, z, o.grid);
        let actual = &l.zones[&z.id];
        expected.len() != actual.len()
            || expected
                .iter()
                .zip(actual)
                .any(|(a, b)| a.distance(*b) > 1e-5)
    }) {
        return Err(Error::Layout("stale zone contour".into()));
    }
    if !crate::labels::placements_clear(scene, l) {
        return Err(Error::Layout("caption collides with drawing".into()));
    }
    Ok(())
}

fn validate_drawing(scene: &SceneGraph, l: &Layout, o: &LayoutOptions) -> Result<(), Error> {
    validate_geometry(scene, l, o)?;
    if l.typography.enlarged && !typography::room_for_type(scene, l) {
        return Err(Error::Layout("enlarged lettering does not fit".into()));
    }
    if scene.zones.len() != l.zones.len()
        || scene.zones.iter().any(|z| {
            l.zones
                .get(&z.id)
                .is_none_or(|pts| pts.iter().any(|p| !p.x.is_finite() || !p.y.is_finite()))
        })
    {
        return Err(Error::Layout("missing or invalid zone contour".into()));
    }
    if !crate::labels::captions_match(scene, l, o) {
        return Err(Error::Layout("missing, duplicate or stale captions".into()));
    }
    Ok(())
}

fn validate_constraints(scene: &SceneGraph, l: &Layout, o: &LayoutOptions) -> Result<(), Error> {
    const EPS: f64 = 1e-4;
    if !scene.layout_rules.is_empty() || scene.nodes.iter().any(|n| !n.annotations.is_empty()) {
        let annotations: Vec<_> = scene
            .nodes
            .iter()
            .map(|n| effective_annotations(scene, &n.id, &n.annotations, o.variant.as_deref()))
            .collect();
        let locks = parse_pin_locks(&annotations, o)?;
        let PositionPins {
            mut pins,
            relatives,
        } = position_pins(scene, &annotations, o)?;
        // Resolve against the final walls. A group can grow after seeding.
        let mut expected: Vec<_> = scene.nodes.iter().map(|n| l.nodes[&n.id]).collect();
        resolve_pins(&mut expected, &mut pins, &relatives)?;
        for (i, n) in scene.nodes.iter().enumerate() {
            let r = l.nodes[&n.id];
            let (w, h) = locks.locked_sizes[i];
            if (r.x - expected[i].x).abs() > EPS
                || (r.y - expected[i].y).abs() > EPS
                || w.is_some_and(|v| (r.w - v).abs() > EPS)
                || h.is_some_and(|v| (r.h - v).abs() > EPS)
            {
                return Err(Error::Layout(format!(
                    "pin or size lock violated for {}",
                    n.id
                )));
            }
        }
    }
    for rel in &scene.relations {
        let mut distance = rel.gap_grid.map(|v| v * o.grid);
        for pair in rel.members.windows(2) {
            let (Some(&a), Some(&b)) = (l.nodes.get(&pair[0]), l.nodes.get(&pair[1])) else {
                return Err(Error::Layout("unknown relation member".into()));
            };
            let delta = match (rel.axis, rel.distribute, rel.gap_grid) {
                (Axis::Row, false, _) => b.y - a.y,
                (Axis::Col, false, _) => b.x - a.x,
                (Axis::Row, true, Some(_)) => b.left() - a.right(),
                (Axis::Col, true, Some(_)) => b.top() - a.bottom(),
                (Axis::Row, true, None) => b.x - a.x,
                (Axis::Col, true, None) => b.y - a.y,
            };
            let target = if rel.distribute {
                *distance.get_or_insert(delta)
            } else {
                0.
            };
            if (delta - target).abs() > EPS {
                return Err(Error::Layout(format!(
                    "layout relation violated between {} and {}",
                    pair[0], pair[1]
                )));
            }
        }
    }
    Ok(())
}

struct FaceSlot<'a> {
    node: &'a str,
    side: Side,
    clockwise: f64,
    order: Option<u32>,
}

fn validate_port<'a>(
    node: &'a Node,
    key: &str,
    constraint: &PortConstraint,
    l: &Layout,
    o: &LayoutOptions,
) -> Result<FaceSlot<'a>, Error> {
    let port = l
        .ports
        .get(key)
        .ok_or_else(|| Error::Layout(format!("missing port {key}")))?;
    let r = l.nodes[&node.id];
    let (offset, length, wall) = match port.side {
        Side::N => (
            port.point.x - r.left(),
            r.w,
            Point::new(port.point.x, r.top()),
        ),
        Side::S => (
            port.point.x - r.left(),
            r.w,
            Point::new(port.point.x, r.bottom()),
        ),
        Side::E => (
            port.point.y - r.top(),
            r.h,
            Point::new(r.right(), port.point.y),
        ),
        Side::W => (
            port.point.y - r.top(),
            r.h,
            Point::new(r.left(), port.point.y),
        ),
    };
    let locked = match *constraint {
        PortConstraint::FixedPos { side, offset_grid } => {
            Some(if matches!(side, Side::N | Side::S) {
                offset_grid * o.grid
            } else {
                record_slot_offset(node, offset_grid, o.grid)
            })
        }
        PortConstraint::FixedRatio { ratio, .. } => Some(ratio * length),
        _ => None,
    };
    let shape = if node.container && !is_record_shape(&node.shape) {
        "container"
    } else {
        &node.shape
    };
    let (nx, ny) = port.side.normal();
    let corner = o.corner.min(length / 4.);
    if offset < corner - 1e-5
        || offset > length - corner + 1e-5
        || constraint.side().is_some_and(|s| s != port.side)
        || locked.is_some_and(|v| (offset - v).abs() > 1e-5)
        || crate::shapes::attachment(shape, r, port.side, offset).distance(port.point) > 1e-5
        || wall.offset(nx * o.stub, ny * o.stub).distance(port.stub) > 1e-5
    {
        return Err(Error::Layout(format!(
            "port {key} violates its attachment or position"
        )));
    }
    Ok(FaceSlot {
        node: &node.id,
        side: port.side,
        clockwise: if matches!(port.side, Side::W | Side::S) {
            length - offset
        } else {
            offset
        },
        order: match constraint {
            PortConstraint::FixedOrder { order, .. } => Some(*order),
            _ => None,
        },
    })
}

pub(crate) fn validate_geometry(
    scene: &SceneGraph,
    l: &Layout,
    o: &LayoutOptions,
) -> Result<(), Error> {
    // Layout is public and deserializable. Establish completeness before
    // looking up any siblings, parents, port owners or routing obstacles.
    if let Some(node) = scene
        .nodes
        .iter()
        .find(|node| !l.nodes.contains_key(&node.id))
    {
        return Err(Error::Layout(format!("missing geometry for {}", node.id)));
    }
    if scene.nodes.len() != l.nodes.len() || scene.edges.len() != l.routes.len() {
        return Err(Error::Layout("stale node or edge geometry".into()));
    }
    let mut slots = Vec::with_capacity(l.ports.len());
    let mut shared = OrderedSet::new();
    validate_constraints(scene, l, o)?;
    if l.labels.iter().any(|p| {
        let r = p.bounds;
        [r.x, r.y, r.w, r.h, p.anchor.x, p.anchor.y, p.slide]
            .iter()
            .any(|v| !v.is_finite())
            || r.w < 0.
            || r.h < 0.
    }) {
        return Err(Error::Layout("invalid label geometry".into()));
    }
    for (key, p) in &l.ports {
        if p.key != *key
            || [p.point.x, p.point.y, p.stub.x, p.stub.y]
                .iter()
                .any(|v| !v.is_finite())
        {
            return Err(Error::Layout(format!("invalid port geometry at {key}")));
        }
    }
    for a in &scene.nodes {
        let ra = l.nodes[&a.id];
        if [ra.x, ra.y, ra.w, ra.h].iter().any(|x| !x.is_finite()) || ra.w <= 0. || ra.h <= 0. {
            return Err(Error::Layout("non-finite or empty node geometry".into()));
        }
        for port in a.ports.values() {
            let key = format!("{}#{}", a.id, port.id);
            slots.push(validate_port(a, &key, &port.constraint, l, o)?);
        }
        let title = crate::labels::node_title(a);
        let title_height = if let Some(code) = crate::highlight::measure(&a.label, &a.shape) {
            code.total_h - 8.
        } else {
            (title.lines().count().saturating_sub(1)) as f64 * 20.
                + 18.
                + if a.shape == "database" { 16. } else { 0. }
        };
        if !a.container
            && !is_record_shape(&a.shape)
            && !matches!(a.shape.as_str(), "diamond" | "decision")
            && !is_compact_pseudostate(a)
            && (title_width(a) - 32. > ra.w + 1e-6 || title_height > ra.h + 1e-6)
        {
            return Err(Error::Layout(format!(
                "title does not fit the locked size of {}",
                a.id
            )));
        }
        if matches!(a.shape.as_str(), "diamond" | "decision")
            && (title_width(a) - 16.) / ra.w
                + crate::labels::text_height(&crate::labels::node_title(a)) * 16. / 15. / ra.h
                > 1.
        {
            return Err(Error::Layout(format!(
                "decision title does not fit the locked size of {}",
                a.id
            )));
        }
        if is_record_shape(&a.shape) {
            let mut fields = Vec::new();
            for port in a
                .ports
                .values()
                .filter(|p| matches!(p.constraint, PortConstraint::FixedPos { .. }))
            {
                let placement = &l.ports[&format!("{}#{}", a.id, port.id)];
                let height = 15. + (port.label.split('\n').count() - 1) as f64 * 18.;
                let width = (record_row_width(&port.label) - 24.).max(0.);
                let bounds = Rect::new(
                    ra.left() + 12. + width / 2.,
                    placement.point.y - 7. + height / 2.,
                    width,
                    height,
                );
                if !ra.encloses(bounds) || fields.iter().any(|r: &Rect| r.intersects(bounds)) {
                    return Err(Error::Layout(format!(
                        "record field {}#{} overlaps another row or exceeds its locked size; increase pos spacing or record dimensions",
                        a.id, port.id
                    )));
                }
                fields.push(bounds);
            }
        }
        if let Some(p) = &a.parent
            && l.nodes.get(p).is_none_or(|r| !r.encloses(ra))
        {
            return Err(Error::Layout(format!("{} escapes container {p}", a.id)));
        }
    }
    let index = crate::spatial::node_index(scene, l);
    for (i, a) in scene.nodes.iter().enumerate() {
        let ra = l.nodes[&a.id];

        for hit in index.hits(ra).filter(|h| h.id > i) {
            let b = &scene.nodes[hit.id];
            if ra.intersects(l.nodes[&b.id])
                && !has_ancestor(scene, &a.id, &b.id)
                && !has_ancestor(scene, &b.id, &a.id)
            {
                return Err(Error::Layout(format!(
                    "node collision: {} and {}",
                    a.id, b.id
                )));
            }
        }
    }
    for e in &scene.edges {
        let route = l
            .routes
            .get(&e.id)
            .ok_or_else(|| Error::Layout(format!("missing route {}", e.id)))?;
        for (source, ep) in [(true, &e.source), (false, &e.target)] {
            let key = port_key(e, source);
            let Some(node) = scene.node(&ep.node) else {
                return Err(Error::Layout(format!("missing endpoint {key}")));
            };
            let slot = validate_port(node, &key, &ep.constraint, l, o)?;
            if ep.port.is_none() && (!e.id.starts_with("summary:") || shared.insert(key)) {
                slots.push(slot);
            }
        }
        if route.edge != e.id
            || !crate::routing::route_geometry_valid_in(scene, l, e, route, o.margin, Some(&index))
        {
            return Err(Error::Layout(format!(
                "route {} violates attachment, clearance or simple-path constraints",
                e.id
            )));
        }
    }
    if slots.len() != l.ports.len() {
        return Err(Error::Layout("missing or stale port geometry".into()));
    }
    // A valid individual attachment can still crowd or pass a neighbor.
    // Count physical ports once, including unused declarations, and keep
    // the last ranked port even when free slots occur between two ranks.
    slots.stable_sort_by(|a, b| {
        (a.node, a.side)
            .cmp(&(b.node, b.side))
            .then_with(|| a.clockwise.total_cmp(&b.clockwise))
    });
    let mut last_order = None;
    for (i, p) in slots.iter().enumerate() {
        if i == 0 || (p.node, p.side) != (slots[i - 1].node, slots[i - 1].side) {
            last_order = None;
        } else if p.clockwise < slots[i - 1].clockwise + o.port_spacing - 1e-5 {
            return Err(Error::Layout(format!(
                "insufficient port spacing on {}",
                p.node
            )));
        }
        if let Some(order) = p.order {
            if last_order.is_some_and(|prev| prev > order) {
                return Err(Error::Layout(format!("port order violated on {}", p.node)));
            }
            last_order = Some(order);
        }
    }
    if !crate::routing::separated_routes(scene, l, None) {
        return Err(Error::Layout(
            "routes overlap along a shared segment".into(),
        ));
    }
    Ok(())
}
/// Preserve the canonical boxes across progressive steps. The visible
/// topology may include new edges contracting hidden intermediate nodes.
pub(crate) fn project_geometry(
    scene: &SceneGraph,
    canonical: &Layout,
    o: &LayoutOptions,
) -> Result<Layout, Error> {
    validate_model(scene, o)?;
    let mut out = Layout::default();
    let mut rects = Vec::with_capacity(scene.nodes.len());
    let mut keys = OrderedSet::new();
    for node in &scene.nodes {
        let r = *canonical
            .nodes
            .get(&node.id)
            .ok_or_else(|| Error::Layout(format!("missing geometry for {}", node.id)))?;
        out.nodes.insert(node.id.clone(), r);
        rects.push(r);
        keys.extend(node.ports.keys().map(|id| format!("{}#{id}", node.id)));
    }
    if scene
        .edges
        .iter()
        .all(|e| canonical.routes.contains_key(&e.id))
    {
        out.typography = canonical.typography.clone();
        for e in &scene.edges {
            out.routes
                .insert(e.id.clone(), canonical.routes[&e.id].clone());
            keys.extend([port_key(e, true), port_key(e, false)]);
        }
        out.ports = canonical
            .ports
            .iter()
            .filter(|(key, _)| keys.contains(*key))
            .map(|(key, p)| (key.clone(), p.clone()))
            .collect();
        out.labels = canonical
            .labels
            .iter()
            .filter(|l| {
                out.nodes.contains_key(&l.feature)
                    || out.routes.contains_key(&l.feature)
                    || keys.contains(&l.feature)
            })
            .cloned()
            .collect();
        refresh_labels(scene, &mut out);
        if !crate::labels::captions_match(scene, &out, o) {
            out.labels = crate::labels::place_with_prior(scene, o, &out, Some(canonical))?;
        }
        if out.typography.enlarged && !typography::room_for_type(scene, &out) {
            out.typography.enlarged = false;
        }
        out.reused_routes = out.routes.len();
    } else {
        let sizes: Vec<_> = rects.iter().map(|r| Point::new(r.w, r.h)).collect();
        let fan = crate::presentation::port_fan(scene, &sizes, o, 1., Some(canonical));
        let hints = fan
            .as_ref()
            .and_then(|p| p.sides.as_ref())
            .map(|s| (s, true));
        let requests = choose_port_sides(scene, &rects, &[], o, Some(canonical), hints);
        let pins: Vec<_> = rects.iter().map(|r| (Some(r.x), Some(r.y))).collect();
        assign_ports(
            scene,
            o,
            &requests,
            &rects,
            &pins,
            if fan.is_some() {
                PortAlignment::Bundle
            } else {
                PortAlignment::Retained
            },
            &mut out,
        )?;
        if fan.is_none() || !crate::routing::coordinate_fan(scene, o, &mut out) {
            crate::routing::route_all(scene, o, Some(canonical), &mut out)?;
            crate::routing::nudge_channels(scene, o, &mut out);
        }
        out.labels = crate::labels::place_with_prior(scene, o, &out, Some(canonical))?;
    }
    populate_zones(scene, &mut out, o.grid);
    validate_drawing(scene, &out, o)?;
    Ok(out)
}

fn zone_contour(scene: &SceneGraph, out: &Layout, zone: &Zone, grid: f64) -> Vec<Point> {
    crate::zones::ellipse_with_grid(scene, &out.nodes, zone, grid)
        .map(|e| e.sample_polygon(crate::zones::SAMPLES))
        .unwrap_or_default()
}
fn populate_zones(scene: &SceneGraph, out: &mut Layout, grid: f64) {
    out.zones.clear();
    for zone in &scene.zones {
        out.zones
            .insert(zone.id.clone(), zone_contour(scene, out, zone, grid));
    }
}
pub fn convex_hull(mut points: Vec<Point>) -> Vec<Point> {
    points.stable_sort_by(|a, b| a.x.total_cmp(&b.x).then(a.y.total_cmp(&b.y)));
    points.dedup();
    if points.len() < 3 {
        return points;
    }
    fn cross(a: Point, b: Point, c: Point) -> f64 {
        (b.x - a.x) * (c.y - a.y) - (b.y - a.y) * (c.x - a.x)
    }
    let mut lower = Vec::new();
    for &p in &points {
        while lower.len() >= 2 && cross(lower[lower.len() - 2], lower[lower.len() - 1], p) <= 0. {
            lower.pop();
        }
        lower.push(p);
    }
    let mut upper = Vec::new();
    for &p in points.iter().rev() {
        while upper.len() >= 2 && cross(upper[upper.len() - 2], upper[upper.len() - 1], p) <= 0. {
            upper.pop();
        }
        upper.push(p);
    }
    lower.pop();
    upper.pop();
    lower.extend(upper);
    lower
}

// Query keys exclude source origins. Byte-only edits can reuse geometry, and local container
// changes only invalidate an independent container when its reserved bounds remain feasible.
fn attr_key(a: &Attributes) -> Vec<(&str, &str)> {
    a.iter()
        .map(|(k, v)| (k.as_str(), v.text.as_str()))
        .collect()
}
fn annotation_key(a: &[Annotation]) -> Vec<(&str, Vec<(&str, &str)>)> {
    a.iter()
        .map(|a| (a.name.as_str(), attr_key(&a.attrs)))
        .collect()
}
fn node_key(n: &Node) -> String {
    serde_json::to_string(&(
        &n.id,
        title_width(n).max(112.),
        crate::labels::node_title(n).split('\n').count(),
        // External record titles and code blocks can change their own
        // extent even when the ordinary title stays below the minimum.
        (is_record_shape(&n.shape)
            || crate::highlight::has_code_blocks(&n.label)
            || crate::shapes::circular(&n.shape))
        .then_some(&n.label),
        &n.parent,
        &n.shape,
        n.container,
        attr_key(&n.attrs),
        annotation_key(&n.annotations),
        n.ports
            .values()
            .map(|p| (&p.id, &p.label, &p.constraint))
            .collect::<Vec<_>>(),
    ))
    .unwrap()
}
fn query_keys(scene: &SceneGraph, o: &LayoutOptions) -> (OrderedMap<String, String>, String) {
    let mut keys = OrderedMap::new();
    for n in &scene.nodes {
        keys.insert(format!("n:{}", n.id), node_key(n));
    }
    for e in &scene.edges {
        let text = crate::labels::connection_text(scene, e);
        let key = serde_json::to_string(&(
            &e.id,
            (&e.source.node, &e.source.port, &e.source.constraint),
            (&e.target.node, &e.target.port, &e.target.constraint),
            crate::labels::text_width(&text),
            crate::labels::text_height(&text),
            // A label equal to every use of a named port hides that port's
            // caption. Equal-width edits can therefore add or remove ink.
            (e.source.port.is_some() || e.target.port.is_some()).then_some(&e.label),
            e.kind,
            attr_key(&e.attrs),
            annotation_key(&e.annotations),
        ))
        .unwrap();
        keys.insert(format!("e:{}", e.id), key);
    }
    (keys, query_config(scene, o))
}

pub(crate) fn query_config(scene: &SceneGraph, o: &LayoutOptions) -> String {
    let zones: Vec<_> = scene
        .zones
        .iter()
        .map(|z| (&z.id, &z.label, &z.members, attr_key(&z.attrs)))
        .collect();
    let relations: Vec<_> = scene
        .relations
        .iter()
        .map(|r| (r.axis, &r.members, r.distribute, r.gap_grid))
        .collect();
    let rules: Vec<_> = scene
        .layout_rules
        .iter()
        .map(|r| (&r.target, &r.variant, annotation_key(&r.annotations)))
        .collect();
    serde_json::to_string(&(zones, relations, rules, o)).expect("serializable semantic geometry")
}
fn refresh_labels(scene: &SceneGraph, layout: &mut Layout) {
    for label in &mut layout.labels {
        if let Some(edge) = scene.edge(&label.feature) {
            label.text = layout.typography.connection_text(scene, edge);
        } else if let Some(node) = scene.node(&label.feature) {
            label.text = crate::labels::node_title(node);
        } else if let Some((node, port)) = label.feature.rsplit_once('#')
            && let Some(p) = scene.node(node).and_then(|n| n.ports.get(port))
        {
            label.text = p.label.clone();
        }
    }
}

fn local_query(
    scene: &SceneGraph,
    o: &LayoutOptions,
    prior: &Layout,
    keys: &OrderedMap<String, String>,
) -> Option<Layout> {
    if prior.entity_keys.is_empty() {
        return None;
    }
    // Both maps are ordered: a merge detects changes in linear time without
    // doing two tree lookups per unaffected entity.
    let mut changed = Vec::new();
    let mut before = prior.entity_keys.iter().peekable();
    let mut after = keys.iter().peekable();
    loop {
        match (before.peek(), after.peek()) {
            (Some((a, av)), Some((b, bv))) => match a.cmp(b) {
                std::cmp::Ordering::Less => changed.push(before.next()?.0.as_str()),
                std::cmp::Ordering::Greater => changed.push(after.next()?.0.as_str()),
                std::cmp::Ordering::Equal => {
                    if av != bv {
                        changed.push(b.as_str());
                    }
                    before.next();
                    after.next();
                }
            },
            (Some(_), None) => {
                changed.extend(before.map(|(key, _)| key.as_str()));
                break;
            }
            (None, Some(_)) => {
                changed.extend(after.map(|(key, _)| key.as_str()));
                break;
            }
            (None, None) => break,
        }
    }
    reflow_component(scene, o, prior, changed, false)
}

// The document owns an immutable, already validated snapshot. A single
// plain leaf-title patch preserves graph membership, ports and all other
// semantic keys. Public layout callers still get full cache validation.
pub(crate) fn relayout_leaf(
    scene: &SceneGraph,
    o: &LayoutOptions,
    prior: &Layout,
    index: usize,
) -> Option<Layout> {
    let node = scene.nodes.get(index)?;
    if node.parent.is_none()
        || !prior.labels.is_empty()
        || !scene.zones.is_empty()
        || !scene.relations.is_empty()
        || !scene.layout_rules.is_empty()
        || scene
            .nodes
            .iter()
            .any(|n| !n.annotations.is_empty() || !n.ports.is_empty())
    {
        return None;
    }
    let key = format!("n:{}", node.id);
    let value = node_key(node);
    if prior.entity_keys.get(&key)? == &value {
        return None;
    }
    let mut out = reflow_component(scene, o, prior, vec![&key], true)?;
    out.entity_keys.insert(key, value);
    Some(out)
}

fn reflow_component(
    scene: &SceneGraph,
    o: &LayoutOptions,
    prior: &Layout,
    changed: Vec<&str>,
    plain_leaf: bool,
) -> Option<Layout> {
    if changed.is_empty() {
        return None;
    }
    let root_of = |id: &str| -> Option<String> {
        let mut n = scene.node(id)?;
        let mut root = None;
        while let Some(parent) = &n.parent {
            root = Some(parent.clone());
            n = scene.node(parent)?;
        }
        root
    };
    let mut root = None;
    for key in changed {
        let ids = if let Some(id) = key.strip_prefix("n:") {
            vec![id]
        } else {
            let e = scene.edge(key.strip_prefix("e:")?)?;
            vec![e.source.node.as_str(), e.target.node.as_str()]
        };
        for id in ids {
            let r = root_of(id)?;
            if root.as_ref().is_some_and(|old| old != &r) {
                return None;
            }
            root = Some(r);
        }
    }
    let root = root?;
    let members: OrderedSet<_> = scene
        .nodes
        .iter()
        .filter(|n| n.id == root || has_ancestor(scene, &n.id, &root))
        .map(|n| n.id.clone())
        .collect();
    if scene
        .edges
        .iter()
        .any(|e| members.contains(&e.source.node) != members.contains(&e.target.node))
        || scene.relations.iter().any(|r| {
            r.members.iter().any(|id| members.contains(id))
                && r.members.iter().any(|id| !members.contains(id))
        })
    {
        return None;
    }
    // Outside relational anchors need the enclosing query and cannot be solved in isolation.
    for n in scene.nodes.iter().filter(|n| members.contains(&n.id)) {
        for a in effective_annotations(scene, &n.id, &n.annotations, o.variant.as_deref())
            .iter()
            .filter(|a| a.name == "pin")
        {
            for axis in ["x", "y"] {
                if let Some(v) = a.attrs.get(axis)
                    && let Some(raw) = pin_anchor_raw(&v.text)
                    && !crate::model::resolve_scoped_node(scene, n.parent.as_deref(), &raw)
                        .is_some_and(|target| members.contains(&target.id))
                {
                    return None;
                }
            }
        }
    }
    let mut graph = crate::views::filter_exact(scene, &members);
    let bounds = *prior.nodes.get(&root)?;
    let index = graph.index(&root)?;
    graph.nodes[index].parent = None;
    graph.nodes[index].annotations.retain(|a| a.name != "pin");
    let make = |text: String| Value {
        text,
        ..Default::default()
    };
    graph.nodes[index].annotations.push(Annotation {
        name: "pin".into(),
        attrs: [
            ("x".into(), make(format!("{}g", bounds.x / o.grid))),
            ("y".into(), make(format!("{}g", bounds.y / o.grid))),
            (
                "lock".into(),
                make(format!(
                    "[w: {}g, h: {}g]",
                    bounds.w / o.grid,
                    bounds.h / o.grid
                )),
            ),
        ]
        .into_iter()
        .collect(),
        ..Default::default()
    });
    // A source layout rule overrides inline pins, so remove just the root's memory-only rule.
    graph.layout_rules.retain(|r| r.target != root);
    let internal_edges: OrderedSet<_> = graph.edges.iter().map(|e| e.id.clone()).collect();
    let owned = |key: &str| {
        if let Some(edge) = key
            .strip_suffix(":source")
            .or_else(|| key.strip_suffix(":target"))
        {
            internal_edges.contains(edge)
        } else {
            key.rsplit_once('#')
                .is_some_and(|(id, _)| members.contains(id))
        }
    };
    // Both parts use the same membership predicate, including anonymous
    // port keys and SQL captions. Do not clone and then delete an entire
    // component before merging its replacement.
    let subset = |inside: bool| Layout {
        nodes: prior
            .nodes
            .iter()
            .filter(|(id, _)| members.contains(*id) == inside)
            .map(|(id, r)| (id.clone(), *r))
            .collect(),
        ports: prior
            .ports
            .iter()
            .filter(|(key, _)| owned(key) == inside)
            .map(|(key, p)| (key.clone(), p.clone()))
            .collect(),
        routes: prior
            .routes
            .iter()
            .filter(|(id, _)| internal_edges.contains(*id) == inside)
            .map(|(id, r)| (id.clone(), r.clone()))
            .collect(),
        labels: prior
            .labels
            .iter()
            .filter(|p| {
                (internal_edges.contains(&p.feature)
                    || members.contains(&p.feature)
                    || owned(&p.feature))
                    == inside
            })
            .cloned()
            .collect(),
        ..Default::default()
    };
    let partial_prior = subset(true);
    let mut local = layout(&graph, o, Some(&partial_prior)).ok()?;
    let &root_rect = local.nodes.get(&root)?;
    let same_bounds = (root_rect.x - bounds.x).abs() <= 1e-6
        && (root_rect.y - bounds.y).abs() <= 1e-6
        && (root_rect.w - bounds.w).abs() <= 1e-6
        && (root_rect.h - bounds.h).abs() <= 1e-6;
    if !same_bounds {
        return None;
    }
    local.nodes.insert(root.clone(), bounds);
    // The exterior diagram cannot enter the unchanged root. Only
    // compose independently validated drawings when every changed body
    // and shaft remains strictly inside that boundary with clearance.
    let inner = bounds.inflate(-o.margin);
    if plain_leaf
        && local.labels.is_empty()
        && local
            .nodes
            .iter()
            .all(|(id, r)| id == &root || inner.encloses(*r))
        && local
            .routes
            .values()
            .flat_map(|r| &r.points)
            .all(|&p| inner.contains(p))
    {
        let mut out = prior.clone();
        out.solved_nodes = local.solved_nodes;
        out.reused_routes = prior.routes.len() - local.routes.len() + local.reused_routes;
        out.nodes.extend(local.nodes);
        out.ports.extend(local.ports);
        out.routes.extend(local.routes);
        out.stability = stability(scene, prior, &out);
        return Some(out);
    }
    if plain_leaf {
        return None;
    }
    let mut out = subset(false);
    out.diagnostics = prior.diagnostics.clone();
    out.solved_nodes = local.solved_nodes;
    out.nodes.extend(local.nodes);
    out.ports.extend(local.ports);
    out.routes.extend(local.routes);
    out.labels.extend(local.labels);
    refresh_labels(scene, &mut out);
    out.reused_routes = out.routes.len().saturating_sub(internal_edges.len()) + local.reused_routes;
    out.stability = stability(scene, prior, &out);
    populate_zones(scene, &mut out, o.grid);
    // Outside routes cannot enter the unchanged container boundary, so geometry validity composes.
    if validate_drawing(scene, &out, o).is_ok() && crate::labels::placements_clear(scene, &out) {
        Some(out)
    } else {
        None
    }
}

pub(crate) fn validate_model(scene: &SceneGraph, o: &LayoutOptions) -> Result<(), Error> {
    if let Some(view) = o.viewport {
        view.validate()?;
    }
    if !o.grid.is_finite()
        || o.grid <= 0.
        || [
            o.margin,
            o.stub,
            o.port_spacing,
            o.corner,
            o.lane_spacing,
            o.container_padding,
        ]
        .iter()
        .any(|x| !x.is_finite() || *x <= 0.)
        || !o.target_aspect_ratio.is_finite()
        || o.target_aspect_ratio <= 0.
        || o.stub < o.margin
    {
        return Err(Error::Layout(
            "layout distances must be positive and stub >= margin".into(),
        ));
    }
    let weights = &o.weights;
    if [
        weights.pin,
        weights.crossing,
        weights.flip,
        weights.bend,
        weights.pill,
        weights.backward,
        weights.length,
        weights.centeredness,
        weights.source_order,
        weights.symmetry,
    ]
    .iter()
    .any(|w| !w.is_finite() || *w < 0.)
        || weights.pin == 0.
    {
        return Err(Error::Layout(
            "objective weights must be finite and nonnegative; pin weight must be positive".into(),
        ));
    }
    let mut ids = OrderedSet::new();
    for node in &scene.nodes {
        if !ids.insert(node.id.as_str()) {
            return Err(Error::Layout(format!("duplicate node ID {}", node.id)));
        }
        if let Some(parent) = &node.parent
            && (scene.node(parent).is_none() || parent == &node.id)
        {
            return Err(Error::Layout(format!("invalid parent of {}", node.id)));
        }
    }
    let check = |p: &PortConstraint| -> bool {
        match p {
            PortConstraint::FixedRatio { ratio, .. } => {
                ratio.is_finite() && *ratio > 0. && *ratio < 1.
            }
            PortConstraint::FixedPos { offset_grid, .. } => {
                offset_grid.is_finite() && *offset_grid >= 0.
            }
            _ => true,
        }
    };
    let mut edges = OrderedSet::new();
    for e in &scene.edges {
        if !edges.insert(e.id.as_str()) {
            return Err(Error::Layout(format!("duplicate edge ID {}", e.id)));
        }
        for a in effective_annotations(scene, &e.id, &e.annotations, o.variant.as_deref()) {
            let attrs = &a.attrs;
            let numeric = |key| value(attrs, key).is_some();
            let valid = match a.name.as_str() {
                "route" => {
                    let segment = attrs.contains_key("segment") || attrs.contains_key("lane");
                    let channel = attrs.contains_key("channel_x");
                    (segment || channel)
                        && (!channel || numeric("channel_x"))
                        && (!segment
                            || (numeric("lane")
                                && value(attrs, "segment")
                                    .is_some_and(|s| s >= 1. && s.fract() == 0.)))
                        && attrs
                            .keys()
                            .all(|k| matches!(k.as_str(), "segment" | "lane" | "channel_x"))
                }
                "label" => {
                    !attrs.is_empty()
                        && crate::labels::manual_center(Some(&a), o.grid).is_ok()
                        && (!attrs.contains_key("slide")
                            || value(attrs, "slide").is_some_and(|s| (0. ..=1.).contains(&s)))
                        && attrs
                            .get("slot")
                            .is_none_or(|s| matches!(s.text.as_str(), "above" | "below" | "inline"))
                        && attrs
                            .keys()
                            .all(|k| matches!(k.as_str(), "x" | "y" | "slot" | "slide"))
                }
                _ => true,
            };
            if !valid {
                return Err(Error::Layout(format!(
                    "invalid @{} arguments for {}",
                    a.name, e.id
                )));
            }
        }
        for ep in [&e.source, &e.target] {
            let node = scene
                .node(&ep.node)
                .ok_or_else(|| Error::Layout(format!("unknown endpoint {}", ep.node)))?;
            if !check(&ep.constraint)
                || ep
                    .port
                    .as_ref()
                    .is_some_and(|p| !node.ports.contains_key(p))
            {
                return Err(Error::Layout(format!(
                    "invalid endpoint port at {}",
                    ep.node
                )));
            }
        }
    }
    for node in &scene.nodes {
        if node
            .ports
            .iter()
            .any(|(key, p)| key != &p.id || !check(&p.constraint))
            || has_ancestor(scene, &node.id, &node.id)
        {
            return Err(Error::Layout(format!(
                "invalid ports or cyclic ownership at {}",
                node.id
            )));
        }
    }
    for r in &scene.relations {
        if r.members.len() < 2
            || r.members.iter().any(|id| !ids.contains(id.as_str()))
            || r.members
                .iter()
                .map(String::as_str)
                .collect::<OrderedSet<_>>()
                .len()
                != r.members.len()
            || r.gap_grid.is_some_and(|gap| !gap.is_finite() || gap < 0.)
        {
            return Err(Error::Layout("invalid alignment or distribution".into()));
        }
    }
    for zone in &scene.zones {
        if zone.members.iter().any(|id| !ids.contains(id.as_str())) {
            return Err(Error::Layout(format!("unknown member of zone {}", zone.id)));
        }
    }
    Ok(())
}

fn order_flat_ranks(
    scene: &SceneGraph,
    ranks: &[usize],
    rects: &mut [Rect],
    o: &LayoutOptions,
    spacing: f64,
) {
    let explicit_side = |ep: &Endpoint| -> Option<Side> {
        ep.constraint.side().or_else(|| {
            let idx = scene.index(&ep.node)?;
            let port_id = ep.port.as_ref()?;
            scene.nodes[idx].ports.get(port_id)?.constraint.side()
        })
    };
    // Preserve edge order for barycenters. The same adjacency index
    // serves leaf detection, source compaction and all four sweeps.
    let mut peers = vec![Vec::new(); scene.nodes.len()];
    for e in &scene.edges {
        if let (Some(a), Some(b)) = (scene.index(&e.source.node), scene.index(&e.target.node)) {
            peers[a].push((b, &e.target, true));
            peers[b].push((a, &e.source, false));
        }
    }
    let mut satellites: Vec<(usize, usize, Side)> = Vec::new();
    let mut is_sat = vec![false; scene.nodes.len()];
    for (i, node) in scene.nodes.iter().enumerate() {
        if let &[(hub, ep, _)] = peers[i].as_slice()
            && peers[hub].len() >= 2
            && let Some(side @ (Side::N | Side::S)) = explicit_side(ep)
            && !effective_annotations(scene, &node.id, &node.annotations, o.variant.as_deref())
                .iter()
                .any(|a| a.name == "pin")
        {
            satellites.push((i, hub, side));
            is_sat[i] = true;
        }
    }
    // These are nonnegative topological ranks generated by the planner.
    // Direct indexing lets us count demand even across empty ranks.
    let mut effective_ranks = ranks.to_vec();
    let mut by_rank = vec![Vec::new(); ranks.iter().copied().max().map_or(0, |r| r + 1)];
    for (i, &r) in effective_ranks.iter().enumerate() {
        if !is_sat[i] {
            by_rank[r].push(i);
        }
    }
    if !satellites.is_empty() {
        for i in 0..scene.nodes.len() {
            if is_sat[i] {
                continue;
            }
            if peers[i].iter().any(|&(_, _, outgoing)| !outgoing) {
                continue;
            }
            let min_succ = peers[i]
                .iter()
                .filter(|&&(t, _, _)| !is_sat[t])
                .map(|&(t, _, _)| effective_ranks[t])
                .min();
            if let Some(sr) = min_succ
                && sr > effective_ranks[i] + 1
            {
                let target_r = sr - 1;
                if by_rank[target_r].len() < 4 {
                    by_rank[effective_ranks[i]].retain(|&x| x != i);
                    effective_ranks[i] = target_r;
                    by_rank[target_r].push(i);
                }
            }
        }
    }
    let ranks = &effective_ranks[..];
    if !by_rank.iter().any(|m| m.len() > 1) && satellites.is_empty() {
        return;
    }
    let caption_h = scene
        .edges
        .iter()
        .map(|e| crate::labels::text_height(&crate::labels::connection_text(scene, e)))
        .fold(0., f64::max);
    let row_gap = (caption_h + 48.).max(64.) * spacing;
    let has_explicit_ports = scene
        .nodes
        .iter()
        .any(|n| is_record_shape(&n.shape) || !n.ports.is_empty());
    let mut rank_list: Vec<_> = (0..by_rank.len())
        .filter(|&r| !by_rank[r].is_empty())
        .collect();
    // Count all the gaps spanned by each edge with two endpoint updates.
    let mut changes = vec![0isize; by_rank.len()];
    for (a, neighbors) in peers.iter().enumerate() {
        if is_sat[a] {
            continue;
        }
        for &(b, _, outgoing) in neighbors {
            if outgoing && !is_sat[b] && ranks[a] != ranks[b] {
                let (ia, ib) = (ranks[a], ranks[b]);
                changes[ia.min(ib)] += 1;
                changes[ia.max(ib)] -= 1;
            }
        }
    }
    let (mut open, mut max_cross) = (0, 0);
    for change in changes {
        open += change;
        max_cross = max_cross.max(open);
    }
    let mut corridor = if has_explicit_ports {
        160.
    } else {
        o.margin.max(48.)
    };
    if max_cross >= 6 {
        corridor = corridor.max(((max_cross + 2) as f64 * o.lane_spacing.max(13.)).min(220.));
    }
    let mut x = 0.;
    let mut prev_r = 0usize;
    let mut prev_w = 0.;
    for (idx, &r) in rank_list.iter().enumerate() {
        let members = &by_rank[r];
        let w = members.iter().map(|&i| rects[i].w).fold(0., f64::max);
        if idx == 0 {
            x = r as f64 * 240. * spacing;
        } else {
            x += ((r - prev_r) as f64 * 240.).max((prev_w + w) / 2. + 2. * o.stub + corridor)
                * spacing;
        }
        for &i in members {
            rects[i].x = x;
        }
        prev_r = r;
        prev_w = w;
    }
    let stack = |members: &[usize], rects: &mut [Rect]| {
        if members.is_empty() {
            return;
        }
        let total: f64 = members
            .iter()
            .map(|&i| top_extra(&scene.nodes[i]) + rects[i].h)
            .sum::<f64>()
            + (members.len() - 1) as f64 * row_gap;
        let mut cursor = -total / 2.;
        for &i in members {
            let extra = top_extra(&scene.nodes[i]);
            rects[i].y = cursor + extra + rects[i].h / 2.;
            cursor += extra + rects[i].h + row_gap;
        }
    };
    for members in &by_rank {
        stack(members, rects);
    }
    for sweep in 0..4 {
        for &r in &rank_list {
            let members = &mut by_rank[r];
            if members.len() < 2 {
                continue;
            }
            let mut keyed: Vec<_> = members
                .iter()
                .map(|&i| {
                    let (mut sum, mut count) = (0., 0);
                    for &(other, ep, _) in &peers[i] {
                        if !is_sat[other] && ranks[other] != r && (sweep > 0 || ranks[other] < r) {
                            sum += peer_row(&scene.nodes[other], rects[other], ep, o.grid);
                            count += 1;
                        }
                    }
                    (
                        if count == 0 {
                            rects[i].y
                        } else {
                            sum / count as f64
                        },
                        i,
                    )
                })
                .collect();
            keyed.stable_sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)));
            for (slot, (_, i)) in members.iter_mut().zip(keyed) {
                *slot = i;
            }
            stack(members, rects);
        }
        rank_list.reverse();
    }
    // The sort retains the declaration order along each hub face.
    satellites.stable_sort_by_key(|&(_, hub, side)| (hub, side == Side::S));
    for group in satellites.chunk_by(|a, b| a.1 == b.1 && a.2 == b.2) {
        let (_, hub, side) = group[0];
        let hub_r = rects[hub];
        let gap = (row_gap + 24.).max(88.);
        let total_w: f64 =
            group.iter().map(|&(i, _, _)| rects[i].w).sum::<f64>() + (group.len() - 1) as f64 * 32.;
        let mut cursor_x = hub_r.x - total_w / 2.;
        for &(sat, _, _) in group {
            rects[sat].x = cursor_x + rects[sat].w / 2.;
            cursor_x += rects[sat].w + 32.;
            if side == Side::N {
                rects[sat].y = hub_r.top() - top_extra(&scene.nodes[hub]) - gap - rects[sat].h / 2.;
            } else {
                rects[sat].y =
                    hub_r.bottom() + gap + top_extra(&scene.nodes[sat]) + rects[sat].h / 2.;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::lower;
    use crate::syntax::parse;

    #[test]
    fn slot_candidates_follow_port_count_for_large_locked_faces() {
        let mut slots = Vec::new();
        gap_slots(
            12.,
            10_000_000_000.,
            16.,
            &[44., 80., 9_999_999_999.],
            &mut slots,
        );
        assert!(slots.len() <= 35);
        assert!(slots.contains(&44.) && slots.contains(&76.) && slots.contains(&92.));
        assert!(slots.windows(2).all(|p| p[1] >= p[0] + 16.));
        slots.clear();
        gap_slots(12., 88., 1e-12, &[24., 66.], &mut slots);
        assert!(slots.len() <= 20);
        assert!(slots.iter().any(|&x| (x - 24.).abs() < 1e-9));
    }

    #[test]
    fn layout_options_serde_defaults_and_cache_config_reflect_explore_candidates() {
        let off: LayoutOptions = serde_json::from_str(r#"{"explore_candidates":false}"#).unwrap();
        assert!(!off.explore_candidates);
        assert_eq!(off.grid, GRID);

        let default_json: LayoutOptions = serde_json::from_str("{}").unwrap();
        assert!(default_json.explore_candidates);

        let scene = lower(&parse("a -> b;"));
        let l1 = layout(&scene, &default_json, None).unwrap();
        let l2 = layout(&scene, &off, None).unwrap();
        assert_ne!(l1.cache_config, l2.cache_config);
    }

    #[test]
    fn scoped_pin_cycles_and_siblings_resolve_lexically() {
        let valid = lower(&parse("sub {\n b\n a @pin(x: b.E + 4g)\n}\n"));
        assert!(layout(&valid, &LayoutOptions::default(), None).is_ok());

        let cyclic = lower(&parse(
            "sub {\n a @pin(x: b.E + 4g)\n b @pin(x: a.W - 4g)\n}\n",
        ));
        let err = layout(&cyclic, &LayoutOptions::default(), None).unwrap_err();
        assert!(err.to_string().contains("cyclic relative pin anchors"));
    }

    #[test]
    fn local_query_detects_external_prefix_pin_dependency() {
        let opts = LayoutOptions::default();
        let before = lower(&parse(
            "sub {\n a @pin(x: sub_ext.E + 4g)\n}\nsub_ext [label: \"Old\"]\n",
        ));
        let prior = layout(&before, &opts, None).unwrap();
        let after = lower(&parse(
            "sub {\n a @pin(x: sub_ext.E + 4g)\n}\nsub_ext [label: \"Much Longer External Node\"]\n",
        ));
        let keys = query_keys(&after, &opts).0;
        assert!(local_query(&after, &opts, &prior, &keys).is_none());
    }

    #[test]
    fn candidate_scoring_and_relation_compatibility_behave_deterministically() {
        let opts = LayoutOptions::default();
        let chain = lower(&parse("a -> b -> c;"));
        let chain_anns: Vec<Vec<Annotation>> = chain
            .nodes
            .iter()
            .map(|n| effective_annotations(&chain, &n.id, &n.annotations, opts.variant.as_deref()))
            .collect();
        let chain_locks = parse_pin_locks(&chain_anns, &opts).unwrap();
        let chain_sizes = compute_base_sizes(&chain, &chain_locks, &opts).unwrap();
        let chain_plans = crate::topology::candidates(&chain, &chain_sizes, &opts);
        assert!(!chain_plans.is_empty());

        let mut lr_chain = chain_plans[0].clone();
        lr_chain.axis = FlowAxis::LeftToRight;
        lr_chain.fold_row = vec![0; chain.nodes.len()];
        assert!(candidate_is_flat_chain_or_star(&chain, &lr_chain));

        let mut tb_chain = lr_chain.clone();
        tb_chain.axis = FlowAxis::TopToBottom;
        assert!(candidate_is_flat_chain_or_star(&chain, &tb_chain));

        // 1-hop star (`hub -> l0..l7`) favors LeftToRight deterministically (including the -35 bonus).
        let star = lower(&parse(
            "hub -> l0; hub -> l1; hub -> l2; hub -> l3; hub -> l4; hub -> l5; hub -> l6; hub -> l7;",
        ));
        let anns: Vec<Vec<Annotation>> = star
            .nodes
            .iter()
            .map(|n| effective_annotations(&star, &n.id, &n.annotations, opts.variant.as_deref()))
            .collect();
        let locks = parse_pin_locks(&anns, &opts).unwrap();
        let base_sizes = compute_base_sizes(&star, &locks, &opts).unwrap();
        let plans = crate::topology::candidates(&star, &base_sizes, &opts);
        assert!(!plans.is_empty());

        let mut lr_plan = plans[0].clone();
        lr_plan.axis = FlowAxis::LeftToRight;
        lr_plan.fold_row = vec![0; star.nodes.len()];
        assert!(candidate_is_flat_chain_or_star(&star, &lr_plan));

        let mut tb_plan = lr_plan.clone();
        tb_plan.axis = FlowAxis::TopToBottom;
        assert!(candidate_is_flat_chain_or_star(&star, &tb_plan));

        let lr_out = solve_candidate_layout(&CandidateInput {
            scene: &star,
            corridors: &Corridors::new(&star, &opts),
            options: &opts,
            annotations: &anns,
            locks: &locks,
            base_sizes: &base_sizes,
            plan: Some(&lr_plan),
            previous: None,
            spacing: 1.,
            packing: Packing::Normal,
        })
        .unwrap()
        .0;
        let tb_out = solve_candidate_layout(&CandidateInput {
            scene: &star,
            corridors: &Corridors::new(&star, &opts),
            options: &opts,
            annotations: &anns,
            locks: &locks,
            base_sizes: &base_sizes,
            plan: Some(&tb_plan),
            previous: None,
            spacing: 1.,
            packing: Packing::Normal,
        })
        .unwrap()
        .0;
        let s_lr = score_candidate_preview(&star, &opts, &lr_plan, &lr_out);
        let s_tb = score_candidate_preview(&star, &opts, &tb_plan, &tb_out);
        assert!(
            s_lr < s_tb,
            "LR 1-hop star score {s_lr} should beat TB {s_tb}"
        );

        let mut folded_plan = lr_plan.clone();
        if folded_plan.fold_row.len() >= 2 {
            folded_plan.fold_row[1] = 1;
        }
        assert!(!candidate_is_flat_chain_or_star(&star, &folded_plan));
        let s_folded = score_candidate_preview(&star, &opts, &folded_plan, &lr_out);
        assert!(
            ((s_folded - s_lr) - 35.0).abs() < 1e-6,
            "flat chain/star should receive exact 35.0 LR bonus: lr={s_lr} no_bonus={s_folded}"
        );

        let row_scene = lower(&parse("a; b; c; align row [a, b, c];"));
        assert!(candidate_compatible_with_relations(&row_scene, &lr_chain));
        assert!(!candidate_compatible_with_relations(&row_scene, &tb_chain));

        let col_scene = lower(&parse("a; b; c; align col [a, b, c];"));
        assert!(candidate_compatible_with_relations(&col_scene, &tb_chain));
        assert!(!candidate_compatible_with_relations(&col_scene, &lr_chain));
    }

    #[test]
    fn independent_axis_pins_and_relative_container_wall_pins_solve_cleanly() {
        let opts = LayoutOptions::default();
        // Pinning x only leaves y free to align along the shared row.
        let x_only = lower(&parse(
            "a @pin(x: 0g, y: 0g);\nb @pin(x: 20g);\na -> b;\nalign row [a, b];",
        ));
        let xl = layout(&x_only, &opts, None).unwrap();
        assert!((xl.nodes["b"].x - 20. * opts.grid).abs() < 1e-6);
        assert!((xl.nodes["b"].y - xl.nodes["a"].y).abs() < 1e-6);

        // Relative pin against a container's east wall tracks the live expanded wall.
        let rel = lower(&parse(
            "box: Box {\n c1: WideFirstChildLabel\n c2: Second\n c1 -> c2\n}\nsat @pin(x: box.E + 6g, y: box.N + 2g)\nbox.c2 -> sat;",
        ));
        let rl = layout(&rel, &opts, None).unwrap();
        let box_r = rl.nodes["box"];
        let sat_r = rl.nodes["sat"];
        assert!((sat_r.x - (box_r.right() + 6. * opts.grid)).abs() < 1e-4);
        assert!((sat_r.y - (box_r.top() + 2. * opts.grid)).abs() < 1e-4);
    }

    #[test]
    fn size_locks_apply_before_port_growth_and_reject_overflowing_fixed_pos() {
        let opts = LayoutOptions::default();
        let ok = lower(&parse(
            "hub @pin(lock: [w: 10g, h: 6g]) {\n port p1 [side: E, pos: 2g]\n}\nleaf;\nhub#p1 -> leaf;",
        ));
        let ok_l = layout(&ok, &opts, None).unwrap();
        assert!((ok_l.nodes["hub"].w - 10. * opts.grid).abs() < 1e-6);
        assert!((ok_l.nodes["hub"].h - 6. * opts.grid).abs() < 1e-6);

        let overflow = lower(&parse(
            "hub @pin(lock: [w: 6g, h: 4g]) {\n port p1 [side: E, pos: 8g]\n}\nleaf;\nhub#p1 -> leaf;",
        ));
        assert!(layout(&overflow, &opts, None).is_err());

        let corner_ratio = lower(&parse(
            "hub @pin(lock: [w: 6g, h: 4g]) {\n port p1 [side: E, ratio: 0.05]\n}\nleaf;\nhub#p1 -> leaf;",
        ));
        assert!(layout(&corner_ratio, &opts, None).is_err());

        // Compact 3-port face skips >3 Prescale, while 4-port unconstrained face scales perimeter.
        let three = lower(&parse("h;\na; b; c;\nh -> a; h -> b; h -> c;"));
        let four = lower(&parse("h;\na; b; c; d;\nh -> a; h -> b; h -> c; h -> d;"));
        let l3 = layout(&three, &opts, None).unwrap();
        let l4 = layout(&four, &opts, None).unwrap();
        assert!(l4.nodes["h"].h > l3.nodes["h"].h);
    }

    #[test]
    fn fixed_order_ports_preserve_monotonic_order_around_fixed_pos_and_ratio() {
        let opts = LayoutOptions::default();
        let s = lower(&parse(
            "hub @pin(lock: [w: 10g, h: 24g]) {\n port a [side: E, order: 1]\n port p [side: E, pos: 8g]\n port r [side: E, ratio: 0.65]\n port b [side: E, order: 2]\n}\nx1; x2; x3; x4;\nhub#a -> x1;\nhub#p -> x2;\nhub#r -> x3;\nhub#b -> x4;",
        ));
        let l = layout(&s, &opts, None).unwrap();
        let hr = l.nodes["hub"];
        let corner = opts.corner.min(hr.h / 4.);
        let pa = l.ports["hub#a"].point.y;
        let pp = l.ports["hub#p"].point.y;
        let pr = l.ports["hub#r"].point.y;
        let pb = l.ports["hub#b"].point.y;
        assert!(pa + opts.port_spacing <= pb + 1e-6);
        assert!((pp - (hr.top() + 8. * opts.grid)).abs() < 1e-5);
        assert!((pr - (hr.top() + 0.65 * hr.h)).abs() < 1e-5);
        for &y in &[pa, pp, pr, pb] {
            assert!(y >= hr.top() + corner - 1e-5 && y <= hr.bottom() - corner + 1e-5);
        }
    }

    #[test]
    fn scanline_overlapping_pairs_matches_quadratic_oracle() {
        let rects = vec![
            Rect::new(0., 0., 100., 60.),
            Rect::new(80., 20., 60., 40.),
            Rect::new(140., 20., 40., 40.), // touches rect[1] at x = 110 without overlapping
            Rect::new(40., 45., 50., 30.),
            Rect::new(300., 300., 50., 50.),
        ];
        let nodes: Vec<usize> = (0..rects.len()).collect();
        let mut got = scanline_overlapping_pairs(&rects, &nodes);
        got.sort_unstable();
        let mut expected = Vec::new();
        for i in 0..rects.len() {
            for j in (i + 1)..rects.len() {
                if rects[i].intersects(rects[j]) {
                    expected.push((i, j));
                }
            }
        }
        assert_eq!(got, expected);
    }

    #[test]
    fn container_header_rect_with_ports_clears_north_ports() {
        let scene = lower(&parse("grp: \"Header\" {\n a\n}\next -> grp.N;\n"));
        let grp = scene.node("grp").unwrap();
        let r = Rect::new(200., 100., 320., 180.);
        let base = container_header_rect(grp, r).unwrap();

        let empty_ports = OrderedMap::new();
        assert_eq!(
            container_header_rect_with_ports(grp, r, &empty_ports),
            Some(base)
        );

        let mut ports = OrderedMap::new();
        ports.insert(
            "ext->grp:target".into(),
            PortPlacement {
                point: Point::new(base.x, r.top()),
                stub: Point::new(base.x, r.top() - 16.),
                side: Side::N,
                key: "ext->grp:target".into(),
            },
        );
        let shifted = container_header_rect_with_ports(grp, r, &ports).unwrap();
        assert!(shifted.left() >= base.x + 12. - 1e-6);
        assert!(shifted.right() <= r.right() - 12. + 1e-6);
    }

    #[test]
    fn named_duplex_ports_keep_leaf_proportions_and_wide_corridor() {
        let src = include_str!("../tests/fixtures/quality/10-many-named-ports.diagram");
        let scene = lower(&parse(src));
        let opts = LayoutOptions::default();
        let l = layout(&scene, &opts, None).unwrap();
        let widths: Vec<f64> = (0..4).map(|i| l.nodes[&format!("p{i}")].w).collect();
        let max_w = widths.iter().copied().fold(0., f64::max);
        let min_w = widths.iter().copied().fold(f64::INFINITY, f64::min);
        assert!(max_w / min_w < 1.15, "leaf width ratio: {:?}", widths);
        for i in 0..4 {
            let r = l.nodes[&format!("p{i}")];
            assert!(r.w > r.h, "expected leaf-proportioned rect for p{i}: {r:?}");
        }
        let q = l.nodes["queue"];
        let p0 = l.nodes["p0"];
        let corridor = q.left() - p0.right();
        assert!(
            corridor >= 180.,
            "expected widened named-port corridor >= 180px, got {corridor} (p0={p0:?}, q={q:?})"
        );
    }

    #[test]
    fn pair_bundle_and_hinted_facing_align_in_stage1b() {
        let opts = LayoutOptions::default();
        // Parallel bundle (a <-> b with >= 2 edges) aligns rows even when b also has
        // an external incoming edge from a lower rank/row.
        let bundle_src = "u -> v -> y;\nroot -> a;\na -> b: m1;\na -> b: m2;\na -> b: m3;\ny -> b;";
        let bundle_scene = lower(&parse(bundle_src));
        let bundle_layout = layout(&bundle_scene, &opts, None).unwrap();
        let ra = bundle_layout.nodes["a"];
        let rb = bundle_layout.nodes["b"];
        assert!(
            (ra.y - rb.y).abs() < 1e-2,
            "pair_bundle should align rows: a={ra:?}, b={rb:?}"
        );

        // Hinted facing S -> N on a folded bypass aligns x even when deg >= 3 and desired x differs.
        let hint_src = "n0; n1; n2; n3; n4; s0; s1;\nn0 -> n1; n1 -> n2; n2 -> n3; n3 -> n4; n1 -> n4;\ns0 -> n1; n4 -> s1;";
        let scene = lower(&parse(hint_src));
        let annotations: Vec<Vec<Annotation>> = scene
            .nodes
            .iter()
            .map(|nd| {
                effective_annotations(&scene, &nd.id, &nd.annotations, opts.variant.as_deref())
            })
            .collect();
        let locks = parse_pin_locks(&annotations, &opts).unwrap();
        let base_sizes = compute_base_sizes(&scene, &locks, &opts).unwrap();
        let mut side_hints = vec![None; scene.edges.len()];
        let bypass_idx = scene
            .edges
            .iter()
            .position(|e| e.source.node == "n1" && e.target.node == "n4")
            .unwrap();
        side_hints[bypass_idx] = Some((Side::S, Side::N));
        let plan = crate::topology::TopologyPlan {
            axis: crate::topology::FlowAxis::LeftToRight,
            ranks: vec![0, 1, 2, 2, 1, 0, 2],
            order: vec![0, 0, 0, 1, 1, 1, 2],
            fold_row: vec![0, 0, 0, 1, 1, 0, 1],
            edge_guides: Vec::new(),
            side_hints,
            search_states: 1,
        };
        let input = CandidateInput {
            scene: &scene,
            corridors: &Corridors::new(&scene, &opts),
            options: &opts,
            annotations: &annotations,
            locks: &locks,
            base_sizes: &base_sizes,
            plan: Some(&plan),
            previous: None,
            spacing: 1.,
            packing: Packing::Normal,
        };
        let (hinted_layout, _, _) = solve_candidate_layout(&input).unwrap();
        let n1 = hinted_layout.nodes["n1"];
        let n4 = hinted_layout.nodes["n4"];
        assert!(
            (n1.x - n4.x).abs() < 1e-2,
            "hinted_facing (S, N) should align n1.x == n4.x: n1={n1:?}, n4={n4:?}"
        );
    }

    #[test]
    fn corridor_lookup_counts_only_guides_inside_the_requested_rank_interval() {
        let mut plan = TopologyPlan {
            axis: crate::topology::FlowAxis::LeftToRight,
            ranks: vec![0, 0, 0, 0, 1],
            order: vec![2, 1, 0, 0, 0],
            fold_row: vec![0; 5],
            edge_guides: Vec::new(),
            side_hints: Vec::new(),
            search_states: 0,
        };
        let positions = [-1., 0., 1e-6, 0.75, 1. - 1e-6, 1., 1.25, 1.5, 2., 2.5];
        for rank in -1..=1 {
            for (edge, &position) in positions.iter().enumerate() {
                plan.edge_guides.push(crate::topology::RankGuide {
                    edge,
                    rank,
                    position,
                });
            }
        }
        assert_eq!(
            guide_corridor_gaps(&plan, &[0, 1, 2, 3, 4], 24.),
            [48., 24., 0., 0.]
        );
        assert_eq!(guide_corridor_gaps(&plan, &[2, 0], 24.), [120.]);
    }

    #[test]
    fn edge_guides_widen_rank_corridor_gaps_in_build_plan_rects() {
        let opts = LayoutOptions::default();
        let scene = lower(&parse("a -> b -> c; d -> b;"));
        let sizes = vec![Point::new(100., 40.); scene.nodes.len()];
        let mut plain = crate::topology::TopologyPlan {
            axis: crate::topology::FlowAxis::LeftToRight,
            ranks: vec![0, 1, 2, 0],
            order: vec![0, 0, 0, 2],
            fold_row: vec![0; scene.nodes.len()],
            edge_guides: Vec::new(),
            side_hints: Vec::new(),
            search_states: 0,
        };
        let rects_plain = build_plan_rects(
            &scene,
            &Corridors::new(&scene, &opts),
            &sizes,
            &plain,
            &opts,
            1.,
        );
        for (edge, position) in [1., 1.25, 1.5].into_iter().enumerate() {
            plain.edge_guides.push(crate::topology::RankGuide {
                edge,
                rank: 0,
                position,
            });
        }
        let rects_guided = build_plan_rects(
            &scene,
            &Corridors::new(&scene, &opts),
            &sizes,
            &plain,
            &opts,
            1.,
        );
        let gap_plain = rects_plain[3].top() - rects_plain[0].bottom();
        let gap_guided = rects_guided[3].top() - rects_guided[0].bottom();
        assert!(
            gap_guided >= gap_plain + 2. * opts.lane_spacing - 1e-6,
            "expected guided gap >= plain + 2*lane_spacing, got plain={gap_plain}, guided={gap_guided}"
        );
    }

    #[test]
    fn cross_fold_parallel_bundle_does_not_collapse_fold_rows() {
        let opts = LayoutOptions::default();
        let src =
            "a -> b -> c: validate access;\nb -> d: validate access;\nb -> d: retry;\nc -> d;";
        let scene = lower(&parse(src));
        let annotations: Vec<Vec<Annotation>> = scene
            .nodes
            .iter()
            .map(|nd| {
                effective_annotations(&scene, &nd.id, &nd.annotations, opts.variant.as_deref())
            })
            .collect();
        let locks = parse_pin_locks(&annotations, &opts).unwrap();
        let base_sizes = compute_base_sizes(&scene, &locks, &opts).unwrap();
        let mut side_hints = vec![None; scene.edges.len()];
        for (idx, e) in scene.edges.iter().enumerate() {
            if e.source.node == "b" && e.target.node == "d" {
                side_hints[idx] = Some((Side::E, Side::W));
            }
        }
        let plan = crate::topology::TopologyPlan {
            axis: crate::topology::FlowAxis::LeftToRight,
            ranks: vec![0, 1, 1, 2],
            order: vec![0, 0, 1, 1],
            fold_row: vec![0, 0, 1, 1],
            edge_guides: Vec::new(),
            side_hints,
            search_states: 1,
        };
        let input = CandidateInput {
            scene: &scene,
            corridors: &Corridors::new(&scene, &opts),
            options: &opts,
            annotations: &annotations,
            locks: &locks,
            base_sizes: &base_sizes,
            plan: Some(&plan),
            previous: None,
            spacing: 1.,
            packing: Packing::Normal,
        };
        let expected_gap = (2. * opts.stub + 2. * opts.margin + 48.).max(96.) + 28.;
        let built = build_plan_rects(
            &scene,
            &Corridors::new(&scene, &opts),
            &base_sizes,
            &plan,
            &opts,
            1.,
        );
        assert!(
            built[3].top() - built[1].bottom() >= expected_gap - 1e-3,
            "build_plan_rects should reserve fold gap >= {expected_gap}, got b={:?}, d={:?}",
            built[1],
            built[3]
        );
        let (out, _, _) = solve_candidate_layout(&input).unwrap();
        let rb = out.nodes["b"];
        let rd = out.nodes["d"];
        assert!(
            (rd.y - rb.y).abs() >= expected_gap + rb.h * 0.5,
            "cross-fold parallel bundle should not collapse b and d rows: b={rb:?}, d={rd:?}"
        );
    }

    #[test]
    fn reciprocal_links_share_one_corridor_and_exclude_perimeter_captions() {
        let opts = LayoutOptions::default();
        let scene = lower(&parse(
            "a -> b\nb.W -> a.E: ok\na.E -> b.W: send\na.N -> b.N: long outer return\na -> c: single\nc -> a\n",
        ));
        let demand = Corridors::new(&scene, &opts);
        assert_eq!(demand.links.iter().filter(|l| l.bundle_start).count(), 1);
        assert!(demand.links[0].bundle_start);
        let a = scene.index("a").unwrap();
        let b = scene.index("b").unwrap();
        let c = scene.index("c").unwrap();
        let bodies = [Rect::new(0., 0., 120., 100.); 3];
        let width = demand.parallel_width(&scene, &bodies, a, b, &opts).unwrap();
        let expected = crate::labels::text_width("ok")
            + crate::labels::text_width("send")
            + 2. * opts.stub
            + 2. * opts.margin
            + 48.;
        assert_eq!(width, expected);
        assert!(
            demand
                .parallel_width(&scene, &bodies, b, a, &opts)
                .is_none()
        );
        assert!(demand.parallel(a, c));
        assert!(
            demand
                .parallel_width(&scene, &bodies, a, c, &opts)
                .is_none()
        );
    }

    #[test]
    fn labeled_parallel_bundle_reserves_wide_polygon_corridor() {
        let opts = LayoutOptions::default();
        let src = "a [shape: diamond]; b [shape: cache];\na -> b: retry;\na -> b: ack;\na -> b: read through;";
        let scene = lower(&parse(src));
        let out = layout(&scene, &opts, None).unwrap();
        let ra = out.nodes["a"];
        let rb = out.nodes["b"];
        let req = Corridors::new(&scene, &opts)
            .parallel_width(&scene, &[ra, rb], 0, 1, &opts)
            .unwrap();
        assert!(
            rb.left() - ra.right() >= req - 1e-3,
            "expected corridor gap >= {req}, got a={ra:?}, b={rb:?}"
        );
    }

    #[test]
    fn regression_hugo_guide_separation_constraints_solve_cleanly() {
        let src = r#"
kubectl: "kubectl / GitOps" [shape: actor]
apiserver: "kube-apiserver"
reconciler: "Operator Reconciler"

kubectl.E -> apiserver.W: "apply CR"
apiserver.E -> reconciler.W: "watch event"
reconciler.N -> apiserver.N: "patch status"

align row [kubectl, apiserver, reconciler]
distribute row [kubectl, apiserver, reconciler] [gap: 8g]
"#;
        let scene = lower(&parse(src));
        let opts = LayoutOptions::default();
        let out = layout(&scene, &opts, None).expect("hugo guide pattern should compile cleanly");
        validate(&scene, &out, &opts).expect("layout should validate without collision or overlap");
    }

    #[test]
    fn regression_tala_cicd_vpc_compiles_with_explore_candidates() {
        let src = include_str!("../examples/tala-cicd-vpc.diagram");
        let scene = lower(&parse(src));
        let opts = LayoutOptions {
            explore_candidates: true,
            ..Default::default()
        };
        let out = layout(&scene, &opts, None).expect("tala-cicd-vpc should compile cleanly");
        validate(&scene, &out, &opts).expect("tala-cicd-vpc layout should validate cleanly");
    }

    #[test]
    fn regression_conditional_stages_folds_at_articulation_cuts() {
        let src = include_str!("../examples/conditional-stages.diagram");
        let scene = lower(&parse(src));
        let opts = LayoutOptions {
            explore_candidates: true,
            ..Default::default()
        };
        let out = layout(&scene, &opts, None).expect("conditional-stages should compile cleanly");
        validate(&scene, &out, &opts).expect("conditional-stages should validate cleanly");
        let fold_turn_bends: usize = scene
            .edges
            .iter()
            .filter(|e| {
                (e.source.node == "join0" && e.target.node == "d1")
                    || (e.source.node == "join1" && e.target.node == "d2")
            })
            .filter_map(|e| out.routes.get(&e.id))
            .map(|r| crate::routing::coalesced(&r.points).len().saturating_sub(2))
            .sum();
        assert!(
            fold_turn_bends <= 6,
            "expected <= 6 bends across articulation folds, got {fold_turn_bends}"
        );
        let callouts = out.labels.iter().filter(|l| l.callout).count();
        assert_eq!(callouts, 0, "expected 0 callouts, got {callouts}");
        assert!(out.nodes["d1"].y > out.nodes["d0"].y + 100.);
        assert!(out.nodes["d2"].y > out.nodes["d1"].y + 100.);
    }

    #[test]
    fn regression_wide_parallel_pipeline_prefers_folded_candidate() {
        let src = include_str!("../tests/fixtures/quality/c0ffee77-parallel.diagram");
        let scene = lower(&parse(src));
        let opts = LayoutOptions {
            explore_candidates: true,
            ..Default::default()
        };
        let out = layout(&scene, &opts, None).expect("parallel pipeline should compile");
        validate(&scene, &out, &opts).expect("parallel pipeline layout should validate");
        let distinct_y: OrderedSet<i64> = out.nodes.values().map(|r| r.y.round() as i64).collect();
        assert!(
            distinct_y.len() > 1,
            "expected a folded multi-row layout to be chosen over the unfolded strip, got y values: {distinct_y:?}"
        );
    }

    #[test]
    fn regression_d1a60001_cycle_compiles_fast_in_debug() {
        let src = concat!(
            "n0: \"東京 API 0\" [shape: cache]\n",
            "n1: \"Event journal 1\" [shape: rect]\n",
            "n2: \"Regional gateway 2\" [shape: queue]\n",
            "n3: \"Event journal 3\" [shape: rect]\n",
            "n4: \"API 4\" [shape: cache]\n",
            "n5: \"Organization membership service 5\" [shape: queue]\n",
            "n6: \"Organization membership service 6\" [shape: database]\n",
            "n7: \"API 7\" [shape: queue]\n",
            "n8: \"API 8\" [shape: cache]\n",
            "n9: \"API 9\" [shape: diamond]\n",
            "n10: \"Event journal 10\" [shape: queue]\n",
            "n11: \"東京 API 11\" [shape: database]\n",
            "n12: \"Organization membership service 12\" [shape: rect]\n",
            "n0 -> n1:\n",
            "n1 -> n2:\n",
            "n2 -> n3: validate organization access\n",
            "n3 -> n4:\n",
            "n4 -> n5: read through\n",
            "n5 -> n6: read through\n",
            "n6 -> n7: send\n",
            "n7 -> n8:\n",
            "n8 -> n9: read through\n",
            "n9 -> n10:\n",
            "n10 -> n11: validate organization access\n",
            "n11 -> n12: read through\n",
            "n12 -> n0: retry\n",
            "n11 -> n10: validate organization access\n",
            "n1 -> n12:\n",
            "n11 -> n2:\n",
            "n6 -> n4: validate organization access\n",
        );
        let opts = LayoutOptions {
            explore_candidates: true,
            ..Default::default()
        };
        let t0 = std::time::Instant::now();
        let doc = crate::compile_with(src, &opts, None).expect("d1a60001-cycle should compile");
        let elapsed_ms = t0.elapsed().as_millis();
        validate(&doc.scene, &doc.layout, &opts).expect("d1a60001-cycle should validate");
        assert!(
            elapsed_ms < 1500,
            "expected d1a60001-cycle debug compile < 1500ms, got {elapsed_ms}ms"
        );
    }

    #[test]
    fn regression_fuzz_parallel_and_dag_fit_readable_text() {
        let fuzz_parallel_5 = concat!(
            "n0: \"Organization membership service 0\" [shape: rect]\n",
            "n1: \"Organization membership service 1\" [shape: cache]\n",
            "n2: \"地域ゲートウェイ 2\" [shape: rect]\n",
            "n3: \"Organization membership service 3\" [shape: diamond]\n",
            "n4: \"Ledger 4\" [shape: rect]\n",
            "n5: \"Ledger 5\" [shape: database]\n",
            "n6: \"Validate request 6\" [shape: queue]\n",
            "n7: \"API 7\" [shape: database]\n",
            "n0 -> n1: ack\n",
            "n1 -> n2: read through\n",
            "n2 -> n3: send\n",
            "n3 -> n4: send\n",
            "n4 -> n5: send\n",
            "n5 -> n6: send\n",
            "n6 -> n7: retry\n",
            "n6 -> n7: send\n",
            "n2 -> n7: retry\n",
            "n0 -> n7: read through\n",
            "n0 -> n7: retry\n",
        );
        let fuzz_dag_4 = concat!(
            "n0: \"API 0\" [shape: cache]\n",
            "n1: \"Worker 1\" [shape: rect]\n",
            "n2: \"Event log 2\" [shape: queue]\n",
            "n3: \"地域ゲートウェイ 3\" [shape: diamond]\n",
            "n4: \"Cache 4\" [shape: cache]\n",
            "n5: \"Validate request 5\" [shape: diamond]\n",
            "n6: \"地域ゲートウェイ 6\" [shape: diamond]\n",
            "n7: \"地域ゲートウェイ 7\" [shape: rect]\n",
            "n0 -> n1: send\n",
            "n1 -> n2: retry\n",
            "n2 -> n3: retry\n",
            "n3 -> n4: read through\n",
            "n4 -> n5: read through\n",
            "n5 -> n6: ack\n",
            "n6 -> n7: read through\n",
            "n1 -> n4: validate organization access\n",
            "n1 -> n6: validate organization access\n",
            "n1 -> n7:\n",
            "n4 -> n7: read through\n",
            "n5 -> n7: validate organization access\n",
        );
        let opts = LayoutOptions {
            explore_candidates: true,
            ..Default::default()
        };
        for (name, src) in [
            ("fuzz-parallel-5", fuzz_parallel_5),
            ("fuzz-dag-4", fuzz_dag_4),
        ] {
            let doc = crate::compile_with(src, &opts, None)
                .unwrap_or_else(|e| panic!("{name} should compile: {e}"));
            validate(&doc.scene, &doc.layout, &opts)
                .unwrap_or_else(|e| panic!("{name} should validate: {e}"));
            let b = crate::render::bounds(&doc.scene, &doc.layout);
            let min_fit_px = 14.0 * (1200.0 / b.w).min(860.0 / b.h).min(1.0);
            assert!(
                min_fit_px >= 8.0,
                "{name} rendered min_fit_px={min_fit_px:.2} < 8.0 (bounds={b:?})"
            );
        }
    }

    #[test]
    fn regression_conditional_stages_total_bends_within_budget() {
        let src = include_str!("../examples/conditional-stages.diagram");
        let opts = LayoutOptions {
            explore_candidates: true,
            ..Default::default()
        };
        let doc = crate::compile_with(src, &opts, None)
            .expect("conditional-stages should compile cleanly");
        validate(&doc.scene, &doc.layout, &opts)
            .expect("conditional-stages should validate cleanly");
        let total_bends: usize = doc
            .layout
            .routes
            .values()
            .map(|r| crate::routing::coalesced(&r.points).len().saturating_sub(2))
            .sum();
        assert!(
            total_bends <= 8,
            "expected <= 8 total coalesced bends on conditional-stages, got {total_bends}"
        );
    }

    fn proper_crossings_count(layout: &Layout) -> usize {
        let routes: Vec<Vec<Point>> = layout
            .routes
            .values()
            .map(|r| crate::routing::coalesced(&r.points))
            .collect();
        let mut count = 0usize;
        for i in 0..routes.len() {
            for j in (i + 1)..routes.len() {
                for pa in routes[i].windows(2) {
                    for pb in routes[j].windows(2) {
                        if crate::routing::proper_crossing(pa[0], pa[1], pb[0], pb[1]) {
                            count += 1;
                        }
                    }
                }
            }
        }
        count
    }

    fn max_port_detour(layout: &Layout) -> f64 {
        layout
            .routes
            .values()
            .filter_map(|r| {
                let pts = crate::routing::coalesced(&r.points);
                let (first, last) = (pts.first()?, pts.last()?);
                let direct = (first.x - last.x).abs() + (first.y - last.y).abs();
                if direct <= 1e-6 {
                    return None;
                }
                let len: f64 = pts.windows(2).map(|w| w[0].distance(w[1])).sum();
                Some(len / direct)
            })
            .fold(0., f64::max)
    }

    #[test]
    fn aligned_request_path_fits_its_branches_on_both_sides() {
        let d =
            crate::compile(include_str!("../examples/progressive-architecture.diagram")).unwrap();
        let l = &d.layout;
        let r = &l.nodes;
        let baseline = r["api"].y;
        for [a, b] in [["client", "waf"], ["waf", "api"], ["api", "db"]] {
            assert!(r[a].right() < r[b].left());
            assert!((r[a].y - r[b].y).abs() < 1e-6);
        }
        for upper in ["bus", "billing", "telemetry"] {
            for lower in ["cache", "replica"] {
                assert!((r[upper].y - baseline) * (r[lower].y - baseline) < 0.);
            }
        }
        let frame = crate::render::bounds(&d.scene, l);
        assert!(frame.w < 1350. && frame.h < 650., "{frame:?}");
        assert_eq!(proper_crossings_count(l), 0);
        assert!(l.labels.iter().all(|x| !x.callout));
    }

    #[test]
    fn parallel_captions_only_need_full_line_height_between_tracks() {
        let d = crate::compile(
            "a -> b: validate organization access
            a -> b: read through
            a -> b: read through",
        )
        .unwrap();
        for r in d.layout.nodes.values() {
            assert!(r.h <= 200., "{r:?}");
        }
        assert!(
            d.layout
                .routes
                .values()
                .all(|r| crate::routing::coalesced(&r.points).len() == 2)
        );
        assert!(d.layout.labels.iter().all(|l| !l.callout));
    }

    #[test]
    fn architecture_example_has_zero_crossings_and_low_detour() {
        let src = include_str!("../examples/architecture.diagram");
        let opts = LayoutOptions::default();
        let doc = crate::compile_with(src, &opts, None).expect("architecture should compile");
        validate(&doc.scene, &doc.layout, &opts).expect("architecture should validate");
        let crossings = proper_crossings_count(&doc.layout);
        let detour = max_port_detour(&doc.layout);
        assert_eq!(crossings, 0, "expected 0 proper crossings, got {crossings}");
        assert!(
            detour < 2.5,
            "expected max port detour < 2.5, got {detour:.3}"
        );
    }

    #[test]
    fn abc12345_dag_has_zero_wrong_way_port_exits() {
        let src = include_str!("../tests/fixtures/quality/abc12345-dag.diagram");
        let opts = LayoutOptions::default();
        let doc = crate::compile_with(src, &opts, None).expect("abc12345-dag should compile");
        validate(&doc.scene, &doc.layout, &opts).expect("abc12345-dag should validate");
        for e in &doc.scene.edges {
            let ai = doc.scene.index(&e.source.node).unwrap();
            let bi = doc.scene.index(&e.target.node).unwrap();
            if ai == bi {
                continue;
            }
            let ra = doc.layout.nodes[&e.source.node];
            let rb = doc.layout.nodes[&e.target.node];
            let pa = &doc.layout.ports[&port_key(e, true)];
            let pb = &doc.layout.ports[&port_key(e, false)];
            if effective_ep_side(&doc.scene, &e.source, ai).is_none() {
                assert!(
                    !is_wrong_way_side(ra, rb, pa.side),
                    "edge {} source exited wrong-way side {:?} (ra={ra:?}, rb={rb:?})",
                    e.id,
                    pa.side
                );
            }
            if effective_ep_side(&doc.scene, &e.target, bi).is_none() {
                assert!(
                    !is_wrong_way_side(rb, ra, pb.side),
                    "edge {} target exited wrong-way side {:?} (ra={ra:?}, rb={rb:?})",
                    e.id,
                    pb.side
                );
            }
        }
    }

    #[test]
    fn multi_slot_records_and_named_ports_have_zero_crossings_and_compact_detour() {
        let opts = LayoutOptions::default();
        for (name, src) in [
            (
                "multi-slot-records",
                include_str!("../examples/multi-slot-records.diagram"),
            ),
            (
                "10-many-named-ports",
                include_str!("../tests/fixtures/quality/10-many-named-ports.diagram"),
            ),
        ] {
            let doc = crate::compile_with(src, &opts, None)
                .unwrap_or_else(|e| panic!("{name} should compile: {e}"));
            validate(&doc.scene, &doc.layout, &opts)
                .unwrap_or_else(|e| panic!("{name} should validate: {e}"));
            let crossings = proper_crossings_count(&doc.layout);
            let detour = max_port_detour(&doc.layout);
            assert_eq!(
                crossings, 0,
                "{name}: expected 0 proper crossings, got {crossings}"
            );
            assert!(
                detour < 3.5,
                "{name}: expected max port detour < 3.5, got {detour:.3}"
            );
        }
    }
}
