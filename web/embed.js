const loaderCache = new Map();

function defaultModuleUrl() {
  return (
    globalThis.SMARTER_DIAGRAMS_WASM_URL ||
    new URL('./pkg/smarter_diagrams.js', import.meta.url).href
  );
}

async function loadBindings(moduleUrl) {
  const url = moduleUrl || defaultModuleUrl();
  if (!loaderCache.has(url)) {
    loaderCache.set(
      url,
      (async () => {
        const mod = await import(/* @vite-ignore */ url);
        if (typeof mod.default === 'function') {
          await mod.default();
        }
        return mod;
      })()
    );
  }
  return loaderCache.get(url);
}

const SHADOW_STYLES = `
:host {
  display: block;
  max-width: 100%;
  --sd-paper: var(--sd-embed-paper, #f8fafc);
  --sd-ink: var(--sd-embed-ink, #0f172a);
  --sd-muted: var(--sd-embed-muted, #475569);
  --sd-accent: var(--sd-embed-accent, #0369a1);
  --sd-card: var(--sd-embed-card, #ffffff);
  --sd-zone: var(--sd-embed-zone, rgba(2, 132, 199, 0.08));
}
@media (prefers-color-scheme: dark) {
  :host(:not([data-color-scheme="light"])) {
    --sd-paper: var(--sd-embed-paper, #0f172a);
    --sd-ink: var(--sd-embed-ink, #f8fafc);
    --sd-muted: var(--sd-embed-muted, #cbd5e1);
    --sd-accent: var(--sd-embed-accent, #38bdf8);
    --sd-card: var(--sd-embed-card, #1e293b);
    --sd-zone: var(--sd-embed-zone, rgba(56, 189, 248, 0.14));
  }
}
.sd-stage {
  width: 100%;
  overflow-x: auto;
}
.sd-stage svg {
  display: block;
  width: 100%;
  height: auto;
}
:host([fit]) { height: 65svh; }
:host([fit]) .sd-stage {
  height: 100%;
  display: grid;
  place-items: center;
  contain: size;
  overflow: hidden;
}
.sd-error {
  margin: 0;
  padding: 0.75rem 1rem;
  border: 1px solid #ef4444;
  border-radius: 6px;
  background: rgba(239, 68, 68, 0.08);
  color: #b91c1c;
  font: 13px/1.4 ui-monospace, SFMono-Regular, Menlo, Consolas, monospace;
  white-space: pre-wrap;
}
`;

export class SmarterDiagramElement extends HTMLElement {
  static get observedAttributes() {
    return ['src', 'theme', 'view', 'step', 'focus', 'hops', 'wasm-url', 'fit'];
  }

  constructor() {
    super();
    this._renderSeq = 0;
    this._inlineSource = null;
    this._root = this.attachShadow({ mode: 'open' });
  }

  connectedCallback() {
    this._captureInlineSource();
    this.render();
  }

  disconnectedCallback() {
    this._renderSeq++;
    this._release();
  }

  _release() {
    this._observer?.disconnect();
    clearTimeout(this._resizeTimer);
    this._doc?.free();
    this._doc = this._observer = null;
  }

  attributeChangedCallback() {
    if (this.isConnected) {
      this.render();
    }
  }

  _captureInlineSource() {
    if (this._inlineSource !== null) return;
    const tpl = this.querySelector('script[type="text/plain"], template');
    if (tpl) {
      this._inlineSource = (tpl.textContent || '').trim();
    } else {
      this._inlineSource = (this.textContent || '').trim();
    }
  }

  async _resolveSource() {
    const srcAttr = this.getAttribute('src');
    if (srcAttr) {
      const resp = await fetch(srcAttr);
      if (!resp.ok) {
        throw new Error(`Failed to fetch diagram source '${srcAttr}' (${resp.status})`);
      }
      return await resp.text();
    }
    this._captureInlineSource();
    return this._inlineSource || '';
  }

  _showError(err) {
    const style = `<style>${SHADOW_STYLES}</style>`;
    const pre = document.createElement('pre');
    pre.className = 'sd-error';
    pre.setAttribute('role', 'alert');
    pre.textContent = err instanceof Error ? err.message : String(err);
    this._root.innerHTML = style;
    this._root.appendChild(pre);
  }

  async render() {
    const seq = ++this._renderSeq;
    this._release();
    this.removeAttribute('data-sd-ready');
    const fail = err => {
      if (seq !== this._renderSeq || !this.isConnected) return;
      this._release();
      this.removeAttribute('data-sd-ready');
      this._showError(err);
    };
    try {
      const source = await this._resolveSource();
      if (seq !== this._renderSeq || !this.isConnected) return;
      if (!source.trim()) {
        this._root.innerHTML = `<style>${SHADOW_STYLES}</style><div class="sd-stage"></div>`;
        return;
      }

      const bindings = await loadBindings(this.getAttribute('wasm-url'));
      const camera = this.hasAttribute('fit') ? await import('./screen-fit.js') : null;
      if (seq !== this._renderSeq || !this.isConnected) return;

      const theme = (this.getAttribute('theme') || '').trim();
      const step = (this.getAttribute('step') || this.getAttribute('view') || '').trim();
      const focus = (this.getAttribute('focus') || '').trim();
      const hops = Math.max(1, Number.parseInt(this.getAttribute('hops') || '1', 10) || 1);

      const draw = doc => {
        if (focus) {
          if (theme) doc.set_theme(theme);
          return doc.focus_svg(focus, hops);
        }
        if (step) return doc.step_svg(step, theme || 'auto');
        return theme ? doc.svg_themed(theme) : doc.svg();
      };
      if (camera) {
        this._root.innerHTML = `<style>${SHADOW_STYLES}</style><div class="sd-stage"></div>`;
        const stage = this._root.querySelector('.sd-stage');
        let bounds;
        const update = solve => {
          if (seq !== this._renderSeq || !this.isConnected) return;
          const width = stage.clientWidth, height = stage.clientHeight;
          if (!width || !height) return;
          const viewport = {width, height};
          if (!this._doc) {
            this._doc = bindings.WasmDocument.new_with_options(source, JSON.stringify({viewport}));
          }
          if (!bounds || (solve && (this._doc.set_viewport(width, height) || step))) {
            const refocus = camera.rememberLink(stage);
            stage.innerHTML = draw(this._doc);
            bounds = stage.querySelector('svg').getAttribute('viewBox').split(/\s+/).map(Number);
            refocus?.();
          }
          const svg = stage.querySelector('svg'), screen = camera.screenFit(bounds, viewport);
          camera.resetType(svg);
          svg.setAttribute('viewBox', screen.bounds.join(' '));
          svg.style.width = screen.bounds[2] * screen.zoom + 'px';
          svg.style.height = screen.bounds[3] * screen.zoom + 'px';
          camera.fitType(svg, screen.zoom, screen.bounds);
          this.setAttribute('data-sd-ready', 'true');
        };
        const fit = solve => { try { update(solve); } catch (error) { fail(error); } };
        this._observer = new ResizeObserver(() => {
          if (seq !== this._renderSeq || !this.isConnected) return;
          clearTimeout(this._resizeTimer);
          this._resizeTimer = setTimeout(() => fit(true), 120);
          fit(false);
        });
        this._observer.observe(stage);
        fit(false);
        return;
      }

      const doc = new bindings.WasmDocument(source);
      let svg;
      try {
        svg = draw(doc);
      } finally {
        doc.free();
      }

      if (seq !== this._renderSeq || !this.isConnected) return;
      this.setAttribute('data-sd-ready', 'true');
      this._root.innerHTML = `<style>${SHADOW_STYLES}</style><div class="sd-stage">${svg}</div>`;
      const element = this._root.querySelector('svg');
      element.setAttribute('width', '100%');
      element.setAttribute('height', 'auto');
    } catch (err) {
      fail(err);
    }
  }
}

export function registerSmarterDiagram(tagName = 'smarter-diagram') {
  if (!customElements.get(tagName)) {
    customElements.define(tagName, SmarterDiagramElement);
  }
}

if (typeof customElements !== 'undefined') {
  registerSmarterDiagram();
}
