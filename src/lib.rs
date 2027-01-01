//! Text-authored diagrams with lossless syntax, transactional editing and deterministic layout.
//!
//! The [online guide](https://robot-head.github.io/smarter-diagrams/) covers the
//! diagram language, CLI, Wasm bindings, integrations and executable extensions.
//! Start with [`compile`] for static export, or [`Document`] for a live editor.
//!
//! ```
//! let diagram = smarter_diagrams::compile("client -> gateway: HTTPS\n")?;
//! assert_eq!(diagram.scene.nodes.len(), 2);
//! let svg = diagram.to_svg();
//! assert!(svg.contains("<svg"));
//! # Ok::<(), smarter_diagrams::Error>(())
//! ```
mod collections;
pub mod document;
mod drag;
pub mod drift;
pub mod edit;
#[cfg(feature = "export")]
pub mod export;
pub mod formal;
pub mod highlight;
mod json;
pub mod labels;
pub mod layout;
pub mod lint;
pub mod lsp;
mod math;
pub mod mcp;
pub mod model;
mod ownership;
mod presentation;
pub mod render;
pub mod routing;
mod shapes;
pub mod simulation;
pub mod solver;
pub mod spatial;
pub mod statecharts;
pub mod syntax;
pub mod themes;
pub mod topology;
pub mod views;
#[cfg(feature = "wasm")]
mod wasm;
mod zones;

pub use collections::{OrderedMap, OrderedSet};
pub use document::Document;
pub use drag::DragSession;
pub use layout::{Layout, LayoutEnergy, LayoutOptions};
pub use model::{Diagnostic, SceneGraph};
pub use syntax::Parse;

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("invalid diagram: {0:?}")]
    Diagnostics(Vec<Diagnostic>),
    #[error("invalid edit: {0}")]
    Edit(String),
    #[error("infeasible layout: {0}")]
    Layout(String),
}
impl Error {
    /// Human-readable source locations; columns count Unicode characters, not bytes.
    pub fn with_source(&self, source: &str) -> String {
        match self {
            Self::Diagnostics(diagnostics) => diagnostics
                .iter()
                .map(|d| {
                    let offset = if d.message.contains("complete endpoints") {
                        d.span.end
                    } else {
                        d.span.start
                    };
                    let mut at = offset.min(source.len());
                    while !source.is_char_boundary(at) {
                        at -= 1;
                    }
                    let prefix = &source[..at];
                    let line = prefix.bytes().filter(|b| *b == b'\n').count() + 1;
                    let col = prefix.rsplit('\n').next().unwrap_or("").chars().count() + 1;
                    format!(
                        "line {line}:{col} — {}: {}",
                        if d.severity == model::Severity::Error {
                            "error"
                        } else {
                            "warning"
                        },
                        d.message
                    )
                })
                .collect::<Vec<_>>()
                .join("\n"),
            _ => self.to_string(),
        }
    }
}

#[derive(Debug, Clone)]
/// A synchronized syntax, semantic graph and geometry compilation result.
pub struct Diagram {
    /// Immutable lossless source syntax, including trivia and source ranges.
    pub parse: Parse,
    /// Resolved entities, ownership, ports and shared semantic relations.
    pub scene: SceneGraph,
    /// Validated node boxes, connector routes, ports, labels and zones.
    pub layout: Layout,
}
impl Diagram {
    /// Measure the work of the finished drawing with the options used to compile it.
    /// Compare totals only for the same scene, options and edit history.
    ///
    /// ```
    /// use smarter_diagrams::{compile, LayoutOptions};
    /// let diagram = compile("client -> gateway: HTTPS")?;
    /// let energy = diagram.energy(&LayoutOptions::default())?;
    /// assert!(energy.total() >= energy.wire && energy.wire > 0.);
    /// # Ok::<(), smarter_diagrams::Error>(())
    /// ```
    pub fn energy(&self, options: &LayoutOptions) -> Result<LayoutEnergy, Error> {
        layout::energy(&self.scene, &self.layout, options)
    }

    /// Render the existing scene and geometry as escaped, accessible SVG.
    pub fn to_svg(&self) -> String {
        render::svg(&self.scene, &self.layout)
    }
    /// Render the existing scene and geometry with an explicit [`themes::ThemePalette`].
    pub fn to_svg_with_theme(&self, theme: &themes::ThemePalette) -> String {
        render::svg_with_theme(&self.scene, &self.layout, Some(theme))
    }
}
/// Compile UTF-8 source with default options and no prior geometry.
///
/// Returns source diagnostics or a layout error for inconsistent hard constraints.
pub fn compile(source: &str) -> Result<Diagram, Error> {
    compile_with(source, &LayoutOptions::default(), None)
}
/// Compile with explicit layout options and optional previous geometry.
///
/// Surviving entities anchor to the prior layout. Compatible semantic geometry
/// and independent container queries can be reused; structural changes may
/// require a global solve. See [`LayoutOptions`] and [`Layout`].
pub fn compile_with(
    source: &str,
    options: &LayoutOptions,
    previous: Option<&Layout>,
) -> Result<Diagram, Error> {
    let parse = syntax::parse(source);
    let scene = model::lower(&parse);
    let errors: Vec<_> = scene
        .diagnostics
        .iter()
        .filter(|d| d.severity == model::Severity::Error)
        .cloned()
        .collect();
    if !errors.is_empty() {
        return Err(Error::Diagnostics(errors));
    }
    let layout = layout::layout(&scene, options, previous)?;
    Ok(Diagram {
        parse,
        scene,
        layout,
    })
}
