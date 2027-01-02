use serde_json::Value;
use std::io::Write;
use std::process::{Command, Output, Stdio};

fn run_cli(args: &[&str], stdin_data: Option<&str>) -> Output {
    let bin = env!("CARGO_BIN_EXE_smarter-diagrams");
    let mut cmd = Command::new(bin);
    cmd.args(args).stdout(Stdio::piped()).stderr(Stdio::piped());
    if stdin_data.is_some() {
        cmd.stdin(Stdio::piped());
    } else {
        cmd.stdin(Stdio::null());
    }
    let mut child = cmd.spawn().expect("spawn smarter-diagrams");
    if let Some(input) = stdin_data {
        child
            .stdin
            .as_mut()
            .unwrap()
            .write_all(input.as_bytes())
            .unwrap();
    }
    child.wait_with_output().unwrap()
}

#[test]
fn cli_dump_themes_returns_valid_nonempty_builtin_catalog() {
    let out = run_cli(&["--dump-themes"], None);
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let themes: Vec<Value> = serde_json::from_slice(&out.stdout).unwrap();
    assert!(!themes.is_empty(), "expected at least one built-in theme");
    assert!(
        themes
            .iter()
            .any(|t| t["id"].as_str() == Some("catppuccin-mocha")),
        "expected catppuccin-mocha in built-in themes"
    );
    for t in &themes {
        assert!(t["id"].as_str().is_some_and(|s| !s.is_empty()));
        assert!(t["label"].as_str().is_some_and(|s| !s.is_empty()));
        assert!(t["dark"].is_boolean());
        assert!(t["css"].is_string());
    }
}

#[test]
fn cli_formats_check_lint_view_step_and_theme_work_end_to_end() {
    let sample = concat!(
        "a: Client\n",
        "b: API\n",
        "c: Database\n",
        "a -> b: HTTPS\n",
        "b -> c: SQL\n",
        "view api_only { include a -> b }\n",
        "step s1 { include a -> b }\n",
    );

    let check = run_cli(&["-", "--format", "check"], Some(sample));
    assert!(
        check.status.success(),
        "{}",
        String::from_utf8_lossy(&check.stderr)
    );
    let check_msg = String::from_utf8_lossy(&check.stdout);
    assert!(check_msg.contains("3 nodes, 2 edges; geometry valid"));

    let lint = run_cli(&["-", "--format", "lint"], Some(sample));
    assert!(
        lint.status.success(),
        "{}",
        String::from_utf8_lossy(&lint.stderr)
    );
    let findings: Vec<Value> = serde_json::from_slice(&lint.stdout).unwrap();
    assert!(
        findings.is_empty(),
        "simple chain should lint cleanly: {findings:?}"
    );

    let view_svg = run_cli(&["-", "--view", "api_only"], Some(sample));
    assert!(
        view_svg.status.success(),
        "{}",
        String::from_utf8_lossy(&view_svg.stderr)
    );
    let view_text = String::from_utf8_lossy(&view_svg.stdout);
    assert!(view_text.contains("data-node=\"a\"") && !view_text.contains("data-node=\"c\""));

    let step_svg = run_cli(
        &["-", "--step", "s1", "--theme", "catppuccin-mocha"],
        Some(sample),
    );
    assert!(
        step_svg.status.success(),
        "{}",
        String::from_utf8_lossy(&step_svg.stderr)
    );
    let step_text = String::from_utf8_lossy(&step_svg.stdout);
    assert!(step_text.contains("data-explicit-theme=\"catppuccin-mocha\""));
    assert!(step_text.contains("data-node=\"a\"") && !step_text.contains("data-node=\"c\""));
}

#[test]
fn viewport_is_shared_by_the_cli_and_layout_api() {
    let source = include_str!("fixtures/viewport/join.diagram");
    let options = smarter_diagrams::LayoutOptions {
        viewport: Some(smarter_diagrams::Viewport {
            width: 360.,
            height: 640.,
        }),
        ..Default::default()
    };
    let diagram = smarter_diagrams::compile_with(source, &options, None).unwrap();
    let result = run_cli(
        &["--viewport", "360x640", "--format", "energy"],
        Some(source),
    );
    assert!(result.status.success());
    let value: Value = serde_json::from_slice(&result.stdout).unwrap();
    assert!(
        (value["total"].as_f64().unwrap() - diagram.energy(&options).unwrap().total()).abs() < 1e-6
    );
    let svg = run_cli(&["--viewport", "360×640"], Some(source));
    assert!(svg.status.success());
    assert_eq!(
        String::from_utf8(svg.stdout).unwrap().trim(),
        diagram.to_svg().trim()
    );
    // Malformed dimensions can reject the command before it reads stdin.
    // Use the same diagram from disk so an early exit cannot race the pipe.
    for invalid in ["640", "0x100", "100x-1", "NaNx480", "200x"] {
        let result = run_cli(
            &[
                "--viewport",
                invalid,
                "tests/fixtures/viewport/join.diagram",
            ],
            None,
        );
        let message = String::from_utf8_lossy(&result.stderr);
        assert!(!result.status.success(), "accepted {invalid}");
        assert!(message.contains("viewport"), "{invalid}: {message}");
    }
}

#[test]
fn energy_reports_the_selected_drawing_and_preserves_the_json_format() {
    let source = "a -> b: first\nb -> c: second\nview pair { include a -> b }\nstep intro { include a -> b }\n";
    let full = smarter_diagrams::compile(source).unwrap();
    let o = smarter_diagrams::LayoutOptions::default();
    for selector in [&[][..], &["--view", "pair"], &["--step", "intro"]] {
        let format = |name| {
            let args = [&["-", "--format", name][..], selector].concat();
            let output = run_cli(&args, Some(source));
            assert!(
                output.status.success(),
                "{}",
                String::from_utf8_lossy(&output.stderr)
            );
            serde_json::from_slice::<Value>(&output.stdout).unwrap()
        };
        let geometry = format("json");
        assert!(geometry.get("total").is_none());
        let expected = if selector.is_empty() {
            full.clone()
        } else if selector[0] == "--step" {
            smarter_diagrams::views::step_diagram(&full, "intro", &o).unwrap()
        } else {
            smarter_diagrams::compile("a -> b: first\n").unwrap()
        };
        assert_eq!(
            geometry["routes"].as_object().unwrap().len(),
            expected.scene.edges.len()
        );
        let report = format("energy");
        let terms = expected.energy(&o).unwrap();
        let sum = report["components"]
            .as_object()
            .unwrap()
            .values()
            .map(|n| n.as_f64().unwrap())
            .sum::<f64>();
        assert!((report["total"].as_f64().unwrap() - terms.total()).abs() < 1e-6);
        assert!((sum - terms.total()).abs() < 1e-6);
        assert_eq!(report["components"]["movement"], 0.);
    }
}

#[test]
fn cli_edit_subcommand_and_output_flag_preserve_valid_diagram() {
    let source = "a: Client\nb: Server\na -> b\n";
    let ops = serde_json::to_string(&[smarter_diagrams::edit::DiagramEditOp::PinNode {
        node: "a".into(),
        pin: smarter_diagrams::edit::PinExpr::AbsoluteGrid { x: 4, y: 8 },
        size_lock: None,
    }])
    .unwrap();
    let edited = run_cli(&["edit", "--operations", &ops], Some(source));
    assert!(
        edited.status.success(),
        "{}",
        String::from_utf8_lossy(&edited.stderr)
    );
    let new_src = String::from_utf8_lossy(&edited.stdout);
    assert!(new_src.contains("a -> b"), "{new_src}");
    assert!(new_src.contains("@pin(grid: 4, 8)"), "{new_src}");

    let temp_dir = std::env::temp_dir();
    let out_path = temp_dir.join(format!(
        "smarter-diagrams-cli-test-{}.svg",
        std::process::id()
    ));
    let written = run_cli(&["-", "-o", out_path.to_str().unwrap()], Some(&new_src));
    assert!(
        written.status.success(),
        "{}",
        String::from_utf8_lossy(&written.stderr)
    );
    let file_svg = std::fs::read_to_string(&out_path).unwrap();
    let _ = std::fs::remove_file(&out_path);
    assert!(file_svg.contains("<svg") && file_svg.contains("data-node=\"a\""));
}

#[test]
fn step_exports_use_selected_variant_and_keep_long_summaries_in_frame() {
    let word = "W".repeat(70);
    let source = format!(
        "a\nmiddle: {word}\nb\na -> middle -> b\n@layout(vertical) {{\n a @pin(grid: 0,0)\n middle @pin(grid:0,8)\n b @pin(grid:0,16)\n}}\nstep first {{ include a,b }}\nstep last {{ include * }}\n"
    );
    let export = |step, format| {
        let result = run_cli(
            &[
                "-",
                "--variant",
                "vertical",
                "--step",
                step,
                "--format",
                format,
            ],
            Some(&source),
        );
        assert!(
            result.status.success(),
            "{}",
            String::from_utf8_lossy(&result.stderr)
        );
        String::from_utf8(result.stdout).unwrap()
    };
    let first = export("first", "svg");
    let last = export("last", "svg");
    let bounds = |svg: &str| {
        svg.split("viewBox=\"")
            .nth(1)
            .unwrap()
            .split('"')
            .next()
            .unwrap()
            .split_whitespace()
            .map(|s| s.parse::<f64>().unwrap())
            .collect::<Vec<_>>()
    };
    assert_eq!(bounds(&first), bounds(&last));
    let layout: smarter_diagrams::Layout = serde_json::from_str(&export("first", "json")).unwrap();
    assert_eq!(layout.nodes["b"].y, 256.);
    let label = &layout.labels[0];
    assert!(label.text.contains(&word));
    let frame = bounds(&first);
    assert!(label.bounds.left() >= frame[0] && label.bounds.right() <= frame[0] + frame[2]);
    assert!(first.contains(&word));
}

#[test]
fn step_json_keeps_visible_boxes_and_routes_contracted_paths_around_obstacles() {
    let source = "a @pin(grid: 0, 0)\nx @pin(grid: 14, 0)\nb @pin(grid: 28, 0)\nhidden @pin(grid: 14, 10)\na -> hidden -> b\nstep reveal { include a,b,x }\n";
    let out = run_cli(&["-", "--step", "reveal", "--format", "json"], Some(source));
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let l: smarter_diagrams::Layout = serde_json::from_slice(&out.stdout).unwrap();
    let d = smarter_diagrams::compile(source).unwrap();
    let scene = smarter_diagrams::views::project(&d.scene, "reveal").unwrap();
    assert_eq!(l.nodes.len(), 3);
    assert_eq!(l.routes.len(), 1);
    assert_eq!(l.nodes["x"], d.layout.nodes["x"]);
    assert!(
        l.routes["summary:a->b"]
            .points
            .iter()
            .any(|p| p.y.abs() > 24.)
    );
    smarter_diagrams::layout::validate(&scene, &l, &Default::default()).unwrap();
    assert!(
        !run_cli(
            &["-", "--step", "missing", "--format", "check"],
            Some(source)
        )
        .status
        .success()
    );
}

#[cfg(feature = "export")]
#[test]
fn flow_animations_export_exactly_one_frame_per_edge() {
    let source = "a -> b: first\nb -> c: second\nflow request { a -> b -> c }\n";
    for format in ["apng", "gif"] {
        let out = run_cli(
            &["-", "--format", format, "--theme", "catppuccin-mocha"],
            Some(source),
        );
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
        if format == "apng" {
            assert_eq!(out.stdout.windows(4).filter(|s| *s == b"fcTL").count(), 2);
        } else {
            assert!(out.stdout.starts_with(b"GIF89a"));
            assert_eq!(
                out.stdout
                    .windows(3)
                    .filter(|s| *s == [0x21, 0xf9, 4])
                    .count(),
                2
            );
        }
    }
}

#[test]
fn cli_rejects_invalid_arguments_and_malformed_inputs() {
    let unknown_flag = run_cli(&["--does-not-exist"], None);
    assert!(!unknown_flag.status.success());

    let unknown_theme = run_cli(&["-", "--theme", "nonexistent-theme"], Some("a -> b\n"));
    assert!(!unknown_theme.status.success());
    assert!(
        String::from_utf8_lossy(&unknown_theme.stderr).contains("unknown theme"),
        "{}",
        String::from_utf8_lossy(&unknown_theme.stderr)
    );

    let conflict = run_cli(
        &["-", "--view", "v1", "--step", "s1"],
        Some("a -> b\nview v1 { include a }\nstep s1 { include a }\n"),
    );
    assert!(!conflict.status.success());
    assert!(String::from_utf8_lossy(&conflict.stderr).contains("cannot combine --view and --step"));

    let syntax_err = run_cli(&["-"], Some("a ->\n"));
    assert!(!syntax_err.status.success());
}
