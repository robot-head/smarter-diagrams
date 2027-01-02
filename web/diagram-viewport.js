// Start fitted. Manual zoom persists, and ordinary wheel gestures retain
// normal page scrolling and scroll chaining.
import {touchGestures} from './touch-gestures.js';
import {fitType, openingScale, rememberLink, resetType, screenFit} from './screen-fit.js';
import {connectCaptions} from './connection-reader.js';

const caption = '[data-draggable-label="true"]';

export class DiagramViewport {
  constructor(viewport, controls, label, onLayout) {
    this.viewport = viewport;
    this.reader = connectCaptions(this, controls);
    const {onTap} = this.reader;
    this.onLayout = onLayout;
    if (onLayout) viewport.dataset.responsive = '';
    this.zoom=1;this.fitted=true;this.readable=true;
    viewport.classList.add('diagram-viewport');viewport.tabIndex=0;viewport.setAttribute('role','region');
    this.description = `${label}. Ctrl or Command plus scroll to zoom. Use arrow keys or swipe to pan.`;
    viewport.setAttribute('aria-label', this.description);
    controls.classList.add('diagram-controls');controls.setAttribute('role','group');controls.setAttribute('aria-label',`${label} viewing controls`);
    const button=(text,name,action)=>{const b=document.createElement('button');b.textContent=text;b.setAttribute('aria-label',name);b.addEventListener('click',action);controls.append(b);return b};
    button('−','Zoom out',()=>this.setZoom(this.zoom/1.25));
    this.output=document.createElement('output');this.output.setAttribute('aria-live','polite');this.output.setAttribute('aria-label','Diagram scale');button('','Actual size (100%)',()=>this.setZoom(1)).append(this.output);
    button('+','Zoom in',()=>this.setZoom(this.zoom*1.25));button('Fit','Fit diagram',()=>{this.reader.clear();this.fitted=true;this.readable=false;this.fit(true)});
    this.hint=document.createElement('span');this.hint.className='diagram-pan-hint';controls.append(this.hint);this.updateHint();
    this.more=document.createElement('span');this.more.className='diagram-overflow-hint';this.more.textContent='Pan for more · Fit shows all';this.more.hidden=true;controls.append(this.more);
    touchGestures(viewport,{onTap,getZoom:()=>this.zoom,setZoom:value=>this.setZoom(value),enabled:()=>!viewport.classList.contains('touch-edit')});
    viewport.addEventListener('wheel',event=>{if(!event.ctrlKey&&!event.metaKey)return;event.preventDefault();this.setZoom(this.zoom*Math.exp(-Math.max(-100,Math.min(100,event.deltaY))*.005))},{passive:false});
    this.observer = new ResizeObserver(() => this.resize());
    this.observer.observe(viewport);
    this.apply();
  }
  // Measure the host, never the drawing. Height excludes both scrollbars
  // and controls so a readable, overflowing first view cannot shrink Fit.
  contentSize() {
    const el = this.viewport, style = getComputedStyle(el);
    const px = value => Number.parseFloat(value) || 0;
    const height = this.onLayout ? el.offsetHeight : px(style.maxHeight) || el.offsetHeight;
    return {
      width: Math.max(1, Math.floor(el.clientWidth - px(style.paddingLeft) - px(style.paddingRight))),
      height: Math.max(1, Math.floor(height - px(style.paddingTop) - px(style.paddingBottom)
        - px(style.borderTopWidth) - px(style.borderBottomWidth))),
    };
  }
  layoutOptions() {
    const viewport = this.contentSize();
    this.lastSize = viewport;
    return JSON.stringify({viewport});
  }
  // While resizing, move the camera immediately. Only reconsider the graph
  // after the host settles. Manual zoom and a locked gesture own the camera.
  resize() {
    clearTimeout(this.timer);
    if (!this.fitted || this.frame || !this.target) { this.updateOverflow(); this.reader.resize(); return; }
    const anchor = this.anchor();
    this.fitAfterResize();
    this.restore(anchor);
  }
  fitAfterResize() {
    this.fit();
    if (this.onLayout) this.timer = setTimeout(() => this.reflow(), 120);
  }
  reflow() {
    if (!this.onLayout || !this.fitted || this.frame || !this.target) return;
    const size = this.contentSize();
    if (size.width === this.lastSize?.width && size.height === this.lastSize.height) return;
    const anchor = this.anchor();
    const refocus = rememberLink(this.viewport);
    if (this.onLayout(size) !== false) this.lastSize = size;
    refocus?.();
    this.restore(anchor);
  }
  anchor() {
    if (!this.onLayout) return;
    const v = this.viewport;
    // A linked node is inside the focusable SVG anchor.
    const focused = v.querySelector('a:focus > [data-node], [data-node]:focus-within');
    const tracked = focused || v.querySelector(caption + '[data-highlighted]') ||
      (this.reader.selected && v.querySelector('path.edge[data-highlighted]'));
    // Recompute automatic opening shifts against the new bounds. Only
    // follow a node after deliberate panning, allowing for pixel rounding.
    if (!tracked && ((v.scrollLeft <= 1 && v.scrollTop <= 1) ||
        (Math.abs(v.scrollLeft - this.initialLeft) <= 1 && Math.abs(v.scrollTop - this.initialTop) <= 1))) return;
    const box = v.getBoundingClientRect();
    const cx = box.left + box.width / 2, cy = box.top + box.height / 2;
    // Keep a traced connection or focused node in view. If the user has
    // panned a readable initial view, follow the node nearest its center.
    let anchor, best = Infinity;
    for (const el of tracked ? [tracked] : v.querySelectorAll('[data-node]')) {
      const r = el.getBoundingClientRect();
      const x = r.left + r.width / 2 - cx, y = r.top + r.height / 2 - cy;
      const d = x * x + y * y;
      if (d < best) {
        best = d;
        const kind = el.dataset.label ? 'label' : el.dataset.edge ? 'edge' : 'node';
        anchor = {selected: !!this.reader.selected, kind, id: el.dataset[kind], x, y};
      }
    }
    return anchor;
  }
  restore(anchor) {
    if (!anchor) return;
    const v = this.viewport;
    const selector = {label: caption, edge: 'path.edge', node: '[data-node]'}[anchor.kind];
    const el = [...v.querySelectorAll(selector)].find(e => e.dataset[anchor.kind] === anchor.id);
    if (!el) return;
    if (anchor.kind !== 'node') this.reader.show(el, anchor.selected);
    const box = v.getBoundingClientRect(), r = el.getBoundingClientRect();
    v.scrollBy(r.left + r.width / 2 - box.left - box.width / 2 - anchor.x,
      r.top + r.height / 2 - box.top - box.height / 2 - anchor.y);
  }
  updateHint(moving = this.viewport.classList.contains('touch-edit')) {
    const touch = matchMedia('(pointer: coarse)').matches;
    const pan = touch ? 'Pinch to zoom · drag to pan' : 'Ctrl/⌘ + scroll to zoom · swipe to pan';
    const trace = touch ? 'Pinch to zoom · tap a label' : 'Ctrl/⌘ + scroll to zoom · Shift + ←/→ to trace';
    const text = moving ? 'Drag nodes or connection labels' : this.hasCaptions ? trace : pan;
    if (this.hint.textContent !== text) this.hint.textContent = text;
  }
  lockFrame(bounds){this.frame=[...bounds];this.fitted=false;}
  attach(target,bounds) {
    const native = target.dataset.nativeViewBox || target.getAttribute('viewBox');
    this.reader.clear();
    const hasCaptions = !!target.querySelector(caption);
    if (hasCaptions !== this.hasCaptions) {
      this.hasCaptions = hasCaptions;
      const hint = ' Shift plus left or right traces labeled connections. Enter zooms to the line. Escape clears the highlight.';
      this.viewport.setAttribute('aria-label', this.description + (hasCaptions ? hint : ''));
      if (hasCaptions) this.viewport.setAttribute('aria-keyshortcuts', 'Shift+ArrowLeft Shift+ArrowRight');
      else this.viewport.removeAttribute('aria-keyshortcuts');
      this.updateHint();
    }
    this.target=target;this.naturalBounds=native?native.split(/\s+/).map(Number):bounds;
    this.bounds=this.frame||bounds||this.naturalBounds;
    if(native){target.dataset.nativeViewBox=this.naturalBounds.join(' ');target.setAttribute('viewBox',this.bounds.join(' '))}
    this.fitted?this.fit():this.apply();
  }
  setZoom(value){this.fitted=false;this.zoom=Math.max(.05,Math.min(4,value));this.apply();this.reader.manual()}
  fit(resetFrame = false) {
    if (resetFrame) {
      this.frame = undefined;
      this.reflow();
    }
    if (!this.naturalBounds || this.frame) return;
    const fit = screenFit(this.naturalBounds, this.contentSize(), !!this.onLayout);
    this.bounds = fit.bounds;
    if (this.target.hasAttribute('viewBox')) this.target.setAttribute('viewBox', this.bounds.join(' '));
    const touch = matchMedia('(pointer: coarse)').matches;
    const floor = this.readable ? (touch ? .55 : .7) : 0;
    this.zoom = Math.max(floor, fit.zoom);
    const responsive = this.onLayout && this.target.matches('svg');
    if (responsive) resetType(this.target);
    this.apply();
    this.viewport.scrollTo(0, 0);
    if (responsive && this.readable && touch) openingScale(this, fit.zoom);
    if (responsive && this.zoom === fit.zoom) fitType(this.target, this.zoom, this.bounds);
    this.initialLeft = this.viewport.scrollLeft;
    this.initialTop = this.viewport.scrollTop;
  }
  updateOverflow() {
    const v = this.viewport;
    this.more.hidden = v.scrollWidth <= v.clientWidth + 1 && v.scrollHeight <= v.clientHeight + 1;
  }
  apply() {
    const percent = `${Math.round(this.zoom * 100)}%`;
    if (this.output.textContent !== percent) this.output.textContent = percent;
    if (!this.target || !this.bounds) return;
    const size = {
      width: `${this.bounds[2] * this.zoom}px`,
      height: `${this.bounds[3] * this.zoom}px`,
      maxWidth: 'none', maxHeight: 'none', display: 'block', margin: 'auto',
    };
    for (const [name, value] of Object.entries(size)) {
      if (this.target.style[name] !== value) this.target.style[name] = value;
    }
    this.updateOverflow();
  }
}
