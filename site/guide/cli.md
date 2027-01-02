# CLI and export

```sh
smarter-diagrams [INPUT|-] [-o OUTPUT] [--view NAME | --step NAME] [--variant NAME] [--viewport WIDTHxHEIGHT] [--format FORMAT]
smarter-diagrams edit --operations JSON
smarter-diagrams mcp
```

Omit `INPUT` or use `-` to read stdin. Output defaults to stdout. Unknown flags, malformed source and infeasible geometry produce an error on stderr and a nonzero exit status.

Use `--viewport 360x640` to lay out a diagram for a phone. Supply the usable width and height in CSS pixels after subtracting any controls and padding. The dimensions guide placement, routing and [energy](/language/layout#layout-energy). Exported files keep their natural dimensions and full margins.

## Formats

| Format | Output | Feature |
| --- | --- | --- |
| `svg` (default) | Escaped, accessible SVG with source entity attributes | Core |
| `json` | Pretty-printed layout geometry | Core |
| `energy` | Total layout energy and its weighted components as JSON | Core |
| `check` | Node/edge counts and geometry success | Core |
| `lint` | Structured aesthetic findings | Core |
| `png` | Raster image at CLI scale 1 | `export` |
| `pdf` | Vector PDF | `export` |
| `gif`, `apng` | Animated frames | `export` |

```sh
smarter-diagrams examples/architecture.diagram -o architecture.svg
smarter-diagrams tests/fixtures/viewport/join.diagram --viewport 360x640 -o phone.svg
smarter-diagrams examples/architecture.diagram --view request_only --format check
smarter-diagrams examples/architecture.diagram --format json -o layout.json
smarter-diagrams examples/architecture.diagram --format energy
smarter-diagrams examples/architecture.diagram --format lint
smarter-diagrams examples/architecture.diagram --format pdf -o architecture.pdf
```

`--view` projects the canonical graph before laying out the selected entities. Use `--variant` to select a named `@layout`. Use either `--view` or `--step` to measure a particular drawing.

In `--format json`, each label’s `text` includes the visible line breaks and its `feature` identifies the connection. The optional `typography` object records the chosen wrapping and type size. When it is absent, the drawing uses natural line breaks, 15 px captions and 16 px titles. When `enlarged` is true, those sizes are 16 and 17 px. Soft breaks leave the authored source unchanged.

The [layout energy](/language/layout#layout-energy) report has a `total` and a `components` object. Each component already includes its weight. To see the effect of searching for alternatives, run the same command with `--no-explore-candidates` and compare both reports. Inspect the SVGs alongside the numbers.

## Source edits from a process

```sh
printf 'a\nb\n' | smarter-diagrams edit --operations \
  '[{"PinNode":{"node":"b","pin":{"AbsoluteGrid":{"x":15,"y":0}},"size_lock":null}}]'
```

The command reads source from stdin, applies a typed operation array, validates the resulting diagram, and writes the new source. The operation's spelling and enum casing follow Serde's Rust representation. See the [MCP guide](/guide/mcp) for the same structured request over JSON-RPC.

## Native rendering API

With `export`, call `export::png(&svg, scale)` or `export::pdf(&svg)`. PNG scale must be finite and in `(0, 8]`; output is capped at 100 megapixels. SVG remains useful when a large diagram would exceed the raster cap.

Native text export loads installed fonts and chooses an available sans-serif family. Install a TrueType/OpenType font if the machine has none. Glyph metrics vary across machines. The layout uses conservative text-width estimates. For reproducible output, install the same fonts on each machine.

PDF export usually embeds selectable text. If the PDF writer cannot embed the subset of a font used in the drawing, it retries using vector outlines for all text on the page. The letters remain sharp at any zoom, but you cannot select or search them in that PDF.

Browser SVG colors use CSS custom properties such as `--sd-fg`, `--sd-edge`, `--sd-bg`, and `--sd-database`, with light-mode color fallbacks. Inline SVG inherits these properties from its host; an SVG used as an image needs the palette embedded in the file. Native PNG/PDF exports resolve the emitted fallbacks so browser theming does not remove fills or text.

## Export pipeline and runtime matrix

Every output target shares the same parse, lower, and constraint/orthogonal-routing core, then forks at serialization:

```diagram
src: "Source or @patch"
core: "smarter-diagrams core\nParse · Lower · Layout · Route" [shape: service]
svg: "SVG output\n--sd-* vars + fallbacks" [shape: queue]
json: "JSON IR\nnodes · edges · routes · labels"
native: "Native resolve\nembed palette + system fonts" [shape: worker]
png: "resvg raster\nPNG (<= 8x, 100 MP cap)" [shape: database]
pdf: "svg2pdf vector\nPDF document" [shape: database]
browser: "Browser DOM / SVG\nCSS theme vars + web fonts" [shape: cache]

src -> core: "compile"
core -> svg: "--format svg"
core -> json: "--format json"
svg -> browser: "Wasm / inline HTML"
svg -> native: "export feature"
native -> png: "--format png"
native -> pdf: "--format pdf"
```

### Formats and where each step runs

| Stage / Format | Where it runs | Inputs & dependencies | Notes |
| --- | --- | --- | --- |
| `--format svg` | Core CLI, Native lib, Wasm | Pure Rust (`no_std`-friendly core, zero raster deps) | Emits standalone SVG with CSS custom properties (`--sd-*`) and literal fallback colors; `--theme` / `--theme-file` overrides the palette directly. |
| `--format json` | Core CLI, Native lib, Wasm | Pure Rust (`serde_json`) | Outputs geometry (`x`, `y`, `width`, `height`), container bounds, edge waypoints, label frames, diagnostics, and layout scores. |
| `--format check` / `lint` | Core CLI, Native lib | Pure Rust | Validates syntax, constraint feasibility, and lint rules without writing SVG/PNG bytes. |
| `--format png` | Native CLI / Rust `export` feature | `resvg` + `usvg` + `fontdb` + system TrueType/OpenType fonts | Resolves `var(--sd-*, fallback)` declarations into concrete SVG attributes (`export::native_svg`) before rasterization. Scale `(0, 8]`, capped at 100 MP. |
| `--format pdf` | Native CLI / Rust `export` feature | `svg2pdf` + system fonts | Keeps vector geometry and embeds text when possible. Uses glyph outlines if font subsetting fails. |
| Playground SVG / PNG | Browser (`web/pkg` Wasm + `<canvas>`) | Wasm compiles SVG; browser `<canvas>` rasterizes | In the browser, Wasm runs only parsing, layout, and SVG generation; PNG download uses the browser's HTML5 Canvas API and loaded web fonts rather than `resvg`. |
