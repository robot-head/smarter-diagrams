//! Output two drawings and their energy from the same compiler for visual review.
//! Run with `npm run audit:energy` or pipe a diagram to this example directly.
use smarter_diagrams::{LayoutOptions, compile_with};
use std::io::{self, Read};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut source = String::new();
    io::stdin().read_to_string(&mut source)?;
    let draw = |explore_candidates| {
        let options = LayoutOptions {
            explore_candidates,
            ..Default::default()
        };
        let diagram = compile_with(&source, &options, None)?;
        let energy = diagram.energy(&options)?;
        Ok::<_, smarter_diagrams::Error>(serde_json::json!({
            "energy": energy.report(),
            "layout": diagram.layout,
            "svg": diagram.to_svg(),
        }))
    };
    serde_json::to_writer(
        io::stdout().lock(),
        &serde_json::json!({"off": draw(false)?, "on": draw(true)?}),
    )?;
    Ok(())
}
