const caption = '[data-draggable-label="true"]';
const parts = '[data-edge], [data-callout-for], ' + caption;
const idOf = el => el?.dataset.edge ?? el?.dataset.calloutFor ?? el?.dataset.label;

function element(name, className, parent) {
  const el = document.createElement(name);
  el.className = className;
  parent?.append(el);
  return el;
}

// Use screen rectangles so text transforms, flow badges, rounded corners
// and arrowheads all count. The label should move only as far as needed
// to bring both complete endpoint silhouettes into view.
function connectionZoom(view, ink, pivot, clearance = 0) {
  const v = view.viewport;
  const visible = (rects, margin = 0) => {
    const box = v.getBoundingClientRect();
    const x = box.left + v.clientLeft;
    const y = box.top + v.clientTop;
    return rects.every(r => r.left >= x + margin && r.top >= y + margin &&
      r.right <= x + v.clientWidth - margin && r.bottom <= y + v.clientHeight - margin);
  };
  const start = pivot.getBoundingClientRect();
  const rects = () => ink.map(el => el.getBoundingClientRect());
  const span = (all, lo, hi) => [Math.min(...all.map(r => r[lo])), Math.max(...all.map(r => r[hi]))];
  const text = ink.flatMap(el => [...el.querySelectorAll('text')]);
  const type = Math.min(...text.map(t => parseFloat(getComputedStyle(t).fontSize) * t.getScreenCTM().a));
  if (!Number.isFinite(type) || !type) return;
  const current = rects();
  const room = view.contentSize();
  const axis = (low, high, size) => {
    const [a,b] = span(current, low, high);
    return (size - 32) / Math.max(1, b - a);
  };
  const fit = Math.min(axis('left','right',room.width), axis('top','bottom',room.height));
  if (fit <= 0) return;
  const factor = Math.min(Math.max(1, 12.05 / type), fit);
  const zoom = Math.min(Math.max(1, view.zoom), view.zoom * factor);
  const enlarge = zoom > view.zoom + 1e-6;
  if (!enlarge && visible(current, clearance)) return;
  function move() {
    const old = {zoom: view.zoom, fitted:view.fitted, x:v.scrollLeft, y:v.scrollTop};
    view.fitted = false;
    view.zoom = zoom;
    view.apply();
    // Displaying the pan hint can put the controls on another row.
    const box = v.getBoundingClientRect();
    const moved = pivot.getBoundingClientRect(), after = rects();
    const adjust = (low, high, border, size) => {
      const [a,b] = span(after, low, high);
      const want = (moved[low]+moved[high]-start[low]-start[high]) / 2;
      const origin = box[low] + border;
      return Math.max(b-origin-size+12, Math.min(a-origin-12, want));
    };
    v.scrollBy(adjust('left','right',v.clientLeft,v.clientWidth),
      adjust('top','bottom',v.clientTop,v.clientHeight));
    const restore = () => {
      view.fitted = old.fitted;
      view.zoom = old.zoom;
      // After rotation the old scale can crop a fitted diagram. Refit
      // the overview and let the usual debounce reconsider its geometry.
      const now = view.contentSize();
      if (old.fitted && !view.frame && (room.width !== now.width || room.height !== now.height)) {
        view.fitAfterResize();
      } else view.apply();
      v.scrollTo(old.x, old.y);
    };
    // An OS scrollbar may have consumed space during apply().
    if (visible(rects())) return restore;
    restore();
  }
  return {move, enlarge};
}

// Hover gives a temporary trace. Selection (touch, click, or keyboard)
// persists while the reader uses its controls or pans the drawing.
export function connectCaptions(view, controls) {
  const viewport = view.viewport;
  const message = element('span', 'diagram-caption-reader', controls);
  message.setAttribute('aria-live', 'polite');
  message.setAttribute('aria-atomic', 'true');
  const reader = element('aside', 'diagram-line-reader');
  reader.setAttribute('aria-label', 'Selected connection');
  reader.hidden = true;
  viewport.after(reader);
  const names = element('div', 'line-endpoints', reader);
  const from = element('span', '', names);
  const symbol = element('span', 'line-direction', names);
  const to = element('span', '', names);
  const line = element('strong', 'line-words', reader);
  from.dir = to.dir = line.dir = 'auto';
  const actions = element('div', 'line-actions', reader);
  const zoom = element('button', 'line-zoom', actions);
  const close = element('button', 'line-close', actions);
  close.textContent = 'Close';
  close.type = zoom.type = 'button';
  let active = [], endpoints = [], selected, pivot, restore;

  // The expanded canvas can fill the entire screen. Put a shortcut in
  // its hint row if the details would otherwise start below the fold.
  let details;
  function shortcut() {
    if (details) return details;
    details = element('button', 'line-details', controls);
    details.type = 'button';
    const words = element('strong', '', details);
    words.dir = 'auto';
    element('span', '', details).textContent = 'Line details ↓';
    details.addEventListener('click', () => {
      reader.scrollIntoView({block:'nearest', inline:'nearest'});
      // Even at a readable scale the page can now cut off the source
      // or destination. Let “Show whole line” return without zooming.
      if (zoom.hidden && clippedByPage()) {
        zoom.hidden = false;
        reader.scrollIntoView({block:'nearest', inline:'nearest'});
      }
      (zoom.hidden ? close : zoom).focus({preventScroll:true});
    });
    return details;
  }

  function clippedByPage() {
    return details && !details.hidden &&
      [...active, ...endpoints].some(el => el.getBoundingClientRect().top < 8);
  }

  function dock() {
    if (reader.hidden) return;
    const box = viewport.getBoundingClientRect();
    reader.style.width = box.width + 'px';
    reader.style.marginLeft = '0';
    const offset = box.left - reader.getBoundingClientRect().left + (box.width - reader.offsetWidth) / 2;
    reader.style.marginLeft = Math.max(0, offset) + 'px';
    // A negative margin uses only the empty space below the entire SVG.
    // With no room, stay in normal document flow, outside the pan area.
    const blank = box.bottom - view.target.getBoundingClientRect().bottom;
    const height = reader.offsetHeight + 10;
    reader.style.marginTop = blank >= height + 4 && viewport.scrollHeight <= viewport.clientHeight + 1
      ? -height + 'px' : '';
    if (controls.closest('.diagram-expanded') && reader.getBoundingClientRect().bottom > box.bottom) {
      const button = shortcut();
      const title = line.textContent || from.textContent + ' ' + symbol.textContent + ' ' + to.textContent;
      if (button.firstChild.textContent !== title) button.firstChild.textContent = title;
      button.hidden = false;
    } else if (details) details.hidden = true;
  }

  // Keep the return control within reach after a tap. Only scroll the
  // page if the canvas and the reader fit together. Keyboard traversal
  // itself pans the canvas without moving the surrounding page.
  function reveal() {
    if (reader.hidden) return;
    const bottom = reader.getBoundingClientRect().bottom + 8;
    const height = window.visualViewport?.height ?? window.innerHeight;
    if (bottom > height && bottom - viewport.getBoundingClientRect().top <= height) {
      reader.scrollIntoView({block:'nearest', inline:'nearest'});
    }
  }

  function update(resized = false) {
    if (reader.hidden) return;
    // Retain the original return camera across any number of rotations.
    // Allow for strokes extending beyond the endpoints' geometric boxes.
    const reframe = resized && restore && !view.frame;
    const plan = endpoints.length && view.target.matches('svg') &&
      connectionZoom(view, [...active, ...endpoints], pivot, reframe ? 12 : 0);
    if (reframe && plan) plan.move();
    zoom.textContent = restore ? 'Back to diagram' : plan?.enlarge ? 'Zoom to line' : 'Show whole line';
    zoom.hidden = !restore && !plan;
    dock();
  }

  function clear() {
    restore?.();
    restore = undefined;
    selected = undefined;
    for (const el of active) el.removeAttribute('data-highlighted');
    for (const el of endpoints) el.removeAttribute('data-line-end');
    active = [];
    endpoints = [];
    message.textContent = '';
    reader.hidden = true;
    if (details) details.hidden = true;
  }
  function show(target, pin = false, toggle = false) {
    const part = target.closest(parts) || target.closest('a')?.querySelector(parts);
    const svg = part?.ownerSVGElement;
    if (!svg) return clear();
    const id = idOf(part);
    if (selected === id && toggle) return clear();
    if (part.hasAttribute('data-highlighted') && !pin) return;
    clear();
    for (const el of svg.querySelectorAll(parts)) {
      if (idOf(el) !== id) continue;
      el.setAttribute('data-highlighted', '');
      active.push(el);
    }
    if (!pin) return;
    const shaft = active.find(el => el.matches('path.edge'));
    const tag = active.find(el => el.matches(caption));
    const title = shaft?.querySelector('title')?.textContent;
    const labels = [...svg.querySelectorAll(caption)];
    const index = labels.indexOf(tag);
    const number = index < 0 ? '' : `${index+1} / ${labels.length} · `;
    const describe = () => { message.textContent = number + (title || tag?.textContent || id); };
    if (!shaft?.dataset.from || !shaft.dataset.to) return describe();
    const nodes = [...svg.querySelectorAll('[data-node]')];
    const {from:a, to:b} = shaft.dataset;
    const origin = nodes.find(n => n.dataset.node === a);
    const destination = nodes.find(n => n.dataset.node === b);
    if (!origin || !destination) return describe();
    selected = id;
    endpoints = [origin,destination];
    for (const el of endpoints) el.setAttribute('data-line-end', '');
    pivot = tag?.querySelector('text') || shaft;
    const name = node => {
      const key = node.dataset.node, label = node.getAttribute('aria-label');
      if (!label || key === label) return key;
      return nodes.some(n => n !== node && n.getAttribute('aria-label') === label)
        ? `${label} (${key})` : label;
    };
    from.textContent = name(origin);
    to.textContent = name(destination);
    const direction = shaft.dataset.direction;
    const both = direction === '↔';
    const directed = direction === '→';
    symbol.textContent = both ? '↔' : directed ? '→' : '—';
    symbol.setAttribute('aria-label', both ? 'both directions' : directed ? 'to' : 'connected to');
    // Preserve authored spaces and punctuation, including the spaces
    // otherwise lost between two soft-wrapped SVG text spans.
    line.textContent = shaft.dataset.caption || tag?.textContent || '';
    line.hidden = !line.textContent;
    // Some screen readers skip punctuation, including arrow symbols.
    const relation = both ? 'exchanges with' : directed ? '→ to' : 'connects to';
    message.textContent = number + from.textContent + ' ' + relation + ' ' + to.textContent +
      (line.textContent ? ' · ' + line.textContent : '');
    reader.hidden = false;
    update();
  }

  zoom.addEventListener('click', () => {
    if (restore) {
      restore();
      restore = undefined;
      update();
    } else {
      restore = connectionZoom(view, [...active,...endpoints], pivot)?.move();
      // A page-only return must not hide the focused button and fire
      // focusout before the shortcut takes focus.
      if (restore) update();
    }
    // An expanded canvas fills the window. Scrolling down to the
    // reader can leave an endpoint above the visible part of that
    // canvas. Return to the diagram only when the line needs it.
    if (clippedByPage()) {
      details.focus({preventScroll:true});
      controls.scrollIntoView({block:'start', inline:'nearest'});
    } else reveal();
  });
  viewport.addEventListener('scroll', () => {
    if (selected && !restore) update();
  }, {passive:true});
  const dismiss = () => {
    clear();
    viewport.focus({preventScroll:true});
  };
  close.addEventListener('click', dismiss);
  reader.addEventListener('keydown', e => {if (e.key === 'Escape') dismiss();});
  function blur(event) {
    if (event.relatedTarget === details || event.relatedTarget?.id === 'expand-diagram') return;
    if (!reader.contains(event.relatedTarget) && !viewport.contains(event.relatedTarget)) clear();
  }
  reader.addEventListener('focusout', blur);
  viewport.addEventListener('focusout', blur);
  viewport.addEventListener('focusin', event => {
    if (event.target !== viewport) show(event.target);
  });
  viewport.addEventListener('pointermove', event => {
    if (event.pointerType === 'touch' || selected) return;
    if (event.buttons) clear();
    else show(event.target);
  });
  viewport.addEventListener('pointerleave', event => {
    if (event.pointerType !== 'touch' && !selected) clear();
  });

  // A drag controller may capture the pointer on a label. Preserve the
  // original click target without taking capture away from the editor.
  let down;
  viewport.addEventListener('pointerdown', event => {
    down = event.pointerType === 'mouse' && event.button === 0 && !event.shiftKey &&
      !event.target.closest('a') && {target:event.target, x:event.clientX, y:event.clientY};
  });
  viewport.addEventListener('click', event => {
    const start = down;
    down = undefined;
    if (!start || event.detail > 1 || !viewport.contains(start.target) ||
        Math.hypot(event.clientX-start.x, event.clientY-start.y) >= 4) return;
    show(start.target, true, true);
    reveal();
  });
  viewport.addEventListener('keydown', event => {
    if (viewport.classList.contains('is-dragging')) return;
    if (event.key === 'Escape') return clear();
    if (event.target !== viewport || event.ctrlKey || event.altKey || event.metaKey) return;
    if (!event.shiftKey && event.key === 'Enter' && selected && !zoom.hidden) {
      event.preventDefault();
      zoom.click();
      return;
    }
    if (!event.shiftKey) return;
    const step = event.key === 'ArrowRight' ? 1 : event.key === 'ArrowLeft' ? -1 : 0;
    if (!step) return;
    const labels = [...viewport.querySelectorAll(caption)];
    if (!labels.length) return;
    event.preventDefault();
    const current = labels.findIndex(el => el.hasAttribute('data-highlighted'));
    const start = current < 0 && step < 0 ? 0 : current;
    const label = labels[(start + step + labels.length) % labels.length];
    show(label, true);
    // Pan just the diagram. Leave the user's page position unchanged.
    const rect = viewport.getBoundingClientRect(), r = label.getBoundingClientRect();
    const offset = (start, size, length) =>
      start < 0 || start + size > length ? start + (size - length) / 2 : 0;
    viewport.scrollBy(
      offset(r.left - rect.left - viewport.clientLeft, r.width, viewport.clientWidth),
      offset(r.top - rect.top - viewport.clientTop, r.height, viewport.clientHeight),
    );
  });
  return {
    clear, show,
    resize() { update(true); },
    get selected() { return selected; },
    manual() { restore = undefined; update(); },
    onTap(target, point) {
      if (target.closest('a')) return;
      // Give small words a larger touch target. Never take a hit away
      // from a shape, a painted line or a link. Resolve close races by
      // asking for a direct hit rather than guessing at a parallel arrow.
      if (point && !target.closest(parts + ', [data-node], [data-owner-node]')) {
        let nearest, first = 10, second = Infinity;
        for (const part of viewport.querySelectorAll(caption)) {
          if (part.closest('a')) continue;
          const r = part.getBoundingClientRect();
          const dx = Math.max(r.left - point.clientX, point.clientX - r.right, 0);
          const dy = Math.max(r.top - point.clientY, point.clientY - r.bottom, 0);
          const d = Math.hypot(dx, dy);
          if (d < first) {
            second = nearest ? first : second;
            nearest = part;
            first = d;
          } else second = Math.min(second, d);
        }
        if (nearest && second - first >= 3) target = nearest;
      }
      show(target, true, true);
      reveal();
    },
  };
}
