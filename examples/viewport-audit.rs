//! Compare both layout energies and fitted type at identical viewport sizes.
//! Pipe in a JSON array of {id, source} records (see docs/viewport-layout.md).
use serde::Deserialize;
use serde_json::json;
use smarter_diagrams::{Diagram, Document, LayoutOptions, Viewport, compile_with, render};
use std::time::Instant;

#[derive(Deserialize)]
struct Input {
    id: String,
    source: String,
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let inputs: Vec<Input> = serde_json::from_reader(std::io::stdin().lock())?;
    let views = [(360., 640.), (680., 500.), (720., 450.), (1280., 800.)];
    let mut seen = std::collections::BTreeSet::new();
    for Input { id, source } in inputs {
        if !seen.insert(source.clone()) {
            continue;
        }
        let start = Instant::now();
        let baseline = Document::new(&source)?;
        let baseline_us = start.elapsed().as_micros();
        for (width, height) in views {
            let view = Viewport { width, height };
            let options = LayoutOptions {
                viewport: Some(view),
                ..Default::default()
            };
            let reference = LayoutOptions {
                target_aspect_ratio: width / height,
                ..Default::default()
            };
            let start = Instant::now();
            let mut doc = Document::with_options(&source, options.clone())?;
            let solve_us = start.elapsed().as_micros();
            let before = baseline.snapshot();
            let after = doc.snapshot();
            let measure = |d: &Diagram| -> Result<_, smarter_diagrams::Error> {
                let frame = render::bounds(&d.scene, &d.layout);
                let (_, zoom) = view.fit(frame)?;
                let font = d.layout.typography.caption_size()
                    + if d.layout.labels.is_empty() { 1. } else { 0. };
                Ok((
                    font * zoom,
                    d.energy(&options)?.total(),
                    d.energy(&reference)?.total(),
                ))
            };
            let (px, work, export) = measure(&before)?;
            let (new_px, new_work, new_export) = measure(&after)?;
            let states = after.layout.shape_search_states;
            let warm = compile_with(&source, &options, Some(&after.layout))?;
            assert_eq!(warm.layout.solved_nodes, 0, "{id} at {width}x{height}");
            assert_eq!(warm.layout.reused_routes, after.layout.routes.len(), "{id}");
            assert!(warm.to_svg() == after.to_svg(), "{id} changed on replay");
            assert!(
                states <= options.shape_budget,
                "{id} exceeded the search budget"
            );
            assert!(
                new_px + 1e-6 >= px && new_work <= work + 1e-6 && new_export <= export + 1e-6,
                "{id} regressed at {width}x{height}"
            );
            drop(after);
            let neighbor = Viewport {
                width: width + 1.,
                height,
            };
            let start = Instant::now();
            let changed = doc.set_viewport(neighbor)?;
            let resize_us = start.elapsed().as_micros();
            // An incumbent can become ineligible even one pixel away.
            // Revisiting those same two sizes must not flip back and forth.
            let mut switches = usize::from(changed);
            for size in [view, neighbor, view] {
                switches += usize::from(doc.set_viewport(size)?);
            }
            assert!(switches <= 1, "{id} oscillated at {width}x{height}");
            println!(
                "{}",
                json!({
                    "id": id, "width": width, "height": height, "states": states,
                    "text_px": [px, new_px], "energy": [work, new_work],
                    "reference": [export, new_export], "baseline_us": baseline_us,
                    "solve_us": solve_us, "resize_us": resize_us, "switched": changed,
                    "switches": switches
                })
            );
        }
    }
    Ok(())
}
