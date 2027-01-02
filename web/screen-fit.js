// Match Viewport::fit in the engine. Only the print margins of an ordinary
// diagram SVG may be cropped. A stack or an arbitrary SVG owns its viewBox.
export function screenFit([x, y, w, h], {width, height}, adaptive = true) {
  function extent(span, room, padding) {
    const safe = room - 2 * Math.min(12, room * .04);
    return Math.min(span / room, Math.max(0, span - padding) / safe);
  }
  const inverse = adaptive
    ? Math.max(1, extent(w, width, 96), extent(h, height, 64))
    : Math.max(1, w / width, h / height);
  const bw = Math.min(w, width * inverse), bh = Math.min(h, height * inverse);
  return {zoom: 1 / inverse, bounds: [x + (w - bw) / 2, y + (h - bh) / 2, bw, bh]};
}

// A single destination can be shared by many nodes and arrows. Save
// the focused part by its diagram ID, including the paint layer for an
// edge drawn in both an ordinary view and a highlighted flow.
export function rememberLink(host) {
  const link = host.querySelector('svg a:focus');
  if (!link) return;
  for (const name of ['data-node', 'data-owner-node', 'data-label', 'data-edge']) {
    const part = link.querySelector(`[${name}]`);
    if (!part) continue;
    const selector = `svg a [${name}="${CSS.escape(part.getAttribute(name))}"]`;
    const index = [...host.querySelectorAll(selector)].indexOf(part);
    return () => host.querySelectorAll(selector)[index]?.closest('a')?.focus({preventScroll: true});
  }
}

// Measured browser typography is a reversible display adjustment. Never
// change the source, port locations, label offsets, or downloaded lettering.
export function resetType(svg) {
  for (const el of svg.querySelectorAll('[data-screen-type]')) {
    el.removeAttribute('transform');
    el.removeAttribute('data-screen-type');
  }
}

// Leave a little room for rounding the SVG viewport to device pixels.
const minimumType = 9.03, preferredType = 9.25, maxEnlargement = 1.36;
const typeThreshold = svg => svg.closest('.diagram-expanded') ? preferredType : 9;
const expand = (r, d) => ({
  left: r.left - d, right: r.right + d, top: r.top - d, bottom: r.bottom + d,
});
function box(el) {
  const {x, y, width, height} = el.getBBox();
  return {left: x, right: x + width, top: y, bottom: y + height};
}
const touches = (a, b) => a.left < b.right && b.left < a.right && a.top < b.bottom && b.top < a.bottom;
const inside = (a, b) => a.left <= b.left && a.top <= b.top && a.right >= b.right && a.bottom >= b.bottom;

// A point on a curve is no farther from its midpoint than half the arc
// length. Reject whole intervals at a time, including on rounded bends.
function hits(path, r, start, end) {
  const mid = (start + end) / 2;
  const {x, y} = path.getPointAtLength(mid);
  const distance = Math.max(r.left - x, x - r.right, r.top - y, y - r.bottom);
  if (distance > mid - start) return false;
  return distance <= 0 || end - start <= 1 ||
    hits(path, r, start, mid) || hits(path, r, mid, end);
}

// SVG getBBox includes the entire font line box, even on a line with
// no descenders. For the centered plain text we emit, measure the ink of
// the first and last line. Keep the advance width and a rounding allowance.
// Use SVG bounds throughout if the browser cannot measure the same font.
function lettering(text, context) {
  const b = box(text);
  if (!context || text.getAttribute('dominant-baseline') !== 'central') return b;
  const {font, direction} = getComputedStyle(text);
  if (direction !== 'ltr' || !font || !/^[\x20-\x7e\n]+$/.test(text.textContent)) return b;
  context.font = font;
  const lines = text.children.length ? [...text.children] : [text];
  const line = t => {
    const m = context.measureText(t.textContent);
    const r = box(t);
    // Compare advance with advance. SVG bounds can extend several
    // units beyond the final letter at phone scale.
    const advance = t.getComputedTextLength?.();
    if (!advance || !m.width || !t.getStartPositionOfChar ||
        Math.abs(m.width - advance) > Math.max(2, Math.min(4, .065 * m.width))) return r;
    let center = (r.top + r.bottom) / 2;
    // Some SVG implementations report the entire parent text box
    // for each tspan. Locate that line from its first character or
    // keep the conservative full box if we cannot measure it.
    if (lines.length > 1 && r.top <= b.top + .001 && r.bottom >= b.bottom - .001) {
      const glyph = t.getExtentOfChar?.(0);
      if (!glyph?.height) return r;
      center = glyph.y + glyph.height / 2;
    }
    const baseline = center + (m.fontBoundingBoxAscent - m.fontBoundingBoxDescent) / 2;
    const x = t.getStartPositionOfChar(0).x;
    const factor = advance / m.width;
    const left = Math.min(x, x - m.actualBoundingBoxLeft * factor);
    const right = Math.max(x + advance, x + m.actualBoundingBoxRight * factor);
    return {left: Math.max(r.left, left), right: Math.min(r.right, right),
      top: baseline - m.actualBoundingBoxAscent - .5, bottom: baseline + m.actualBoundingBoxDescent + .5};
  };
  const pieces = lines.map(line);
  const top = pieces[0].top, bottom = pieces.at(-1).bottom;
  const left = Math.min(...pieces.map(r => r.left)), right = Math.max(...pieces.map(r => r.right));
  return Number.isFinite(left + right + top + bottom) && bottom > top && right > left
    ? {left, right, top, bottom} : b;
}

function plan(el, b, factor, margin) {
  const cx = (b.left + b.right) / 2, cy = (b.top + b.bottom) / 2;
  const w = (b.right - b.left) * factor / 2, h = (b.bottom - b.top) * factor / 2;
  const label = el.closest('[data-label]');
  const node = el.closest('[data-node]');
  if (factor === 1) return {el, bounds: b};
  let dx = 0, dy = 0;
  const stem = label?.querySelector('.label-stem');
  if (stem) {
    const start = stem.getPointAtLength(0), end = stem.getPointAtLength(stem.getTotalLength());
    const shift = (tip, origin, center, size) => {
      const sign = Math.sign(tip - origin);
      return sign * Math.max(0, size + 1.65 * margin + .8 - (center - tip) * sign);
    };
    if (Math.abs(end.x - start.x) > Math.abs(end.y - start.y)) {
      dx = shift(end.x, start.x, cx, w);
    } else {
      dy = shift(end.y, start.y, cy, h);
    }
  }
  const gap = label?.querySelector('rect');
  if (gap) {
    const r = box(gap);
    dx = (r.left + r.right) / 2 - cx;
    dy = (r.top + r.bottom) / 2 - cy;
  }
  if (node?.dataset.shape === 'database') {
    const cap = node.querySelector('ellipse');
    if (cap) dy = Math.max(0, box(cap).bottom + margin * 1.6 + .5 - cy + h);
  } else if (['cache','diamond','decision'].includes(node?.dataset.shape)) {
    const outline = box(node.querySelector('[data-silhouette]'));
    dx = (outline.left + outline.right) / 2 - cx;
    dy = (outline.top + outline.bottom) / 2 - cy;
  } else if (node?.dataset.shape === 'queue') {
    dx = Math.max(0, box(node).left + 36.5 - cx + w);
  }
  const bounds = {left: cx + dx - w, right: cx + dx + w, top: cy + dy - h, bottom: cy + dy + h};
  const transform = `translate(${cx + dx} ${cy + dy}) scale(${factor}) translate(${-cx} ${-cy})`;
  return {el, bounds, label, node, transform, move: Math.max(Math.abs(dx), Math.abs(dy))};
}

// Only plain generated drawings have the untransformed, common coordinate
// system needed for this test. Rich records and stacked views keep their type.
export function fitType(svg, zoom, bounds, protect, openingFloor = 0) {
  const all = selector => [...svg.querySelectorAll(selector)];
  const words = all('text');
  if (!words.length || words.length > 160 ||
      words.some(t => !t.matches('.connection-label, .node-title') || t.closest('[transform]')) ||
      svg.querySelector('path.flow, [data-plane], [data-zone]')) return;
  const fonts = words.map(t => parseFloat(getComputedStyle(t).fontSize));
  const current = Math.min(...fonts) * zoom;
  // Small editor windows can put even the native Fit below 4 px.
  // Try the measured pass if the available enlargement can clear it.
  // In an expanded view keep the previous reading target. Otherwise
  // a larger canvas can make a 9.25 px label smaller as it crosses 9.
  if (current >= typeThreshold(svg) || current * maxEnlargement < 4 || !Number.isFinite(current)) return;
  const bodies = all('[data-node]').map(node => {
    const shape = node.querySelector('[data-silhouette]');
    const icons = [...node.querySelectorAll('circle,ellipse,path:not([data-silhouette])')];
    return {node, shape, rect: shape && expand(box(shape), .5), icons: icons.map(box)};
  });
  if (bodies.some(b => !b.shape || typeof b.shape.isPointInFill !== 'function')) return;
  const marks = all('[data-arrowhead],.label-stem,.label-anchor,[data-callout]').map(el =>
    expand(box(el), el.matches('path') ? .8 : 0));
  const gaps = all('[data-label] > rect').map(el => [el.parentNode, box(el)]);
  const wires = all('path.edge').map(path => {
    // A temporary highlight widens the stroke. Refit against the
    // original width, so the previous selection cannot shrink the
    // next label when the phone returns to its starting orientation.
    const native = path.hasAttribute('data-highlighted') && path.style.strokeWidth;
    return {
      path, length: path.getTotalLength(), bounds: box(path),
      padding: parseFloat(native || getComputedStyle(path).strokeWidth) / 2 + .5,
    };
  });
  if (wires.length > 128 || wires.some(w => !Number.isFinite(w.length) || w.length > 32768)) return;
  const [x,y,w,h] = bounds;
  const frame = expand({left:x, top:y, right:x+w, bottom:y+h}, -Math.min(8 / zoom, 24));
  const context = document.createElement('canvas').getContext('2d');
  const boxes = words.map(t => lettering(t, context));
  function adjust(p, margin, accept, steps = [.3, .45, .65, .9, 1.1, 1.25, 1.45, 1.6]) {
    for (const n of steps) {
      for (const [x, y] of [[0,-1], [0,1], [-1,0], [1,0]]) {
        const dx = x * n * margin, dy = y * n * margin, b = p.bounds;
        const shifted = {
          ...p, move: p.move + n * margin,
          bounds: {left:b.left+dx, right:b.right+dx, top:b.top+dy, bottom:b.bottom+dy},
          transform: `translate(${dx} ${dy}) ${p.transform}`,
        };
        if (accept(shifted)) return shifted;
      }
    }
  }
  // Prefer the native title hierarchy. If a title already clears
  // the floor, try spending the remaining space on captions alone.
  function candidate(goal, bonus, fallback) {
    // A panning camera can already be closer than Fit. Reserve a
    // screen pixel at the scale where the words will actually appear.
    const margin = 1 / (zoom * Math.max(1, openingFloor / goal));
    const targets = words.map((t, i) => {
      const size = goal + (t.matches('.node-title') ? bonus : 0);
      return plan(t, boxes[i], Math.max(1, size / (fonts[i] * zoom)), margin);
    });
    const proposed = fallback ? [...fallback.proposed] : targets;
    const accepts = ({el, node, label, bounds: r, move, transform}) => {
      if (!transform) return true;
      const ink = expand(r, margin);
      if (move > 3 / zoom || !inside(frame, r) ||
          proposed.some(p => p.el !== el && touches(p.bounds, ink)) ||
          marks.some(m => touches(ink, m)) ||
          gaps.some(([g, b]) => g === label ? !inside(b, r) : touches(b, ink))) return false;
      for (const body of bodies) {
        if (node === body.node) {
          // A straight vertical outline runs alongside the entire
          // outer letter. Allow for its stroke and pixel rounding.
          const extra = body.node.dataset.shape === 'rect' ? .75 : 0;
          for (const u of [ink.left - extra, ink.right + extra]) for (const v of [ink.top, ink.bottom]) {
            if (!body.shape.isPointInFill(new DOMPoint(u, v))) return false;
          }
          // Keep the cap stroke and the internal marks of a queue clear.
          const padded = expand(ink, .5 + margin * .5);
          if (body.icons.some(b => touches(b, padded))) return false;
        } else if (touches(ink, body.rect) &&
            (body.node.dataset.shape !== 'container' || !inside(expand(body.rect, -1), ink))) return false;
      }
      for (const wire of wires) {
        const padded = expand(ink, wire.padding);
        if (!touches(padded, wire.bounds)) continue;
        if (label?.dataset.knockout === 'true' && label.dataset.label === wire.path.dataset.edge) {
          // The knockout mask extends two units past the backing and
          // has five-unit corner radii. Only the four strips and the
          // four corner squares can contain visible ink from this line.
          const b = expand(box(label.querySelector('rect')), 1.95);
          const outside = [{...ink, right:b.left}, {...ink, left:b.right},
            {...ink, bottom:b.top}, {...ink, top:b.bottom}];
          for (const x of [b.left,b.right-5]) for (const y of [b.top,b.bottom-5]) {
            outside.push({left:Math.max(x,ink.left), right:Math.min(x+5,ink.right),
              top:Math.max(y,ink.top), bottom:Math.min(y+5,ink.bottom)});
          }
          if (outside.some(s => s.left < s.right && s.top < s.bottom &&
              hits(wire.path, expand(s, wire.padding), 0, wire.length))) return false;
        } else if (hits(wire.path, padded, 0, wire.length)) return false;
      }
      return true;
    };
    // A tiny shift inside a tapered face, or away from the terminal
    // stroke of another line, can unlock the same size for all words.
    // Every move must clear the previous moves and the remaining plans.
    const clear = targets.every((p, i) => {
      if (accepts(p)) {
        proposed[i] = p;
        return true;
      }
      if (p.label?.dataset.knockout === 'true') return !!fallback;
      const shifted = adjust(p, margin, accepts);
      if (!shifted) return !!fallback;
      proposed[i] = shifted;
      return true;
    });
    if (clear) return {goal: fallback?.goal ?? goal, proposed, margin, accepts};
  }
  // A phrase can clear every stroke but sit closer to an unrelated
  // line than to its own attachment mark. Use any remaining room to
  // separate them, without shrinking the lettering or moving the mark.
  function separate({proposed, margin, accepts}) {
    for (const [i, p] of proposed.entries()) {
      if (!p.transform) continue;
      const stem = p.label?.querySelector('.label-stem');
      if (!stem) continue;
      const s = box(stem);
      const distinct = ({bounds:b}) => {
        const gap = Math.hypot(Math.max(0, s.left-b.right, b.left-s.right),
          Math.max(0, s.top-b.bottom, b.top-s.bottom));
        const guard = expand(b, gap + .5 * margin);
        return !wires.some(w => w.path.dataset.edge !== p.label.dataset.label &&
          touches(guard, w.bounds) && hits(w.path, guard, 0, w.length));
      };
      if (!distinct(p)) {
        const shifted = adjust(p, margin, q => distinct(q) && accepts(q), [.25, .5, .75, 1, 1.25, 1.5]);
        if (shifted) proposed[i] = shifted;
      }
    }
  }
  function display(trial) {
    if (!trial) return false;
    separate(trial);
    for (const {el,transform} of trial.proposed) {
      if (!transform) continue;
      el.dataset.screenType = '';
      el.setAttribute('transform', transform);
    }
    if (!protect || protect(trial.goal)) return true;
    resetType(svg);
    return false;
  }
  const limit = current * maxEnlargement;
  if (display(candidate(Math.min(preferredType, limit), .25))) return true;
  if (limit > minimumType && display(candidate(minimumType, .25))) return true;
  // Bisect the remaining range. Shifting a label can change its neighbors.
  // Only apply a placement that passed all checks at its actual size.
  let lo = current, hi = Math.min(limit, minimumType), best;
  if (display(candidate(hi, 0))) return true;
  for (let i = 0; i < 9 && hi - lo > .005; ++i) {
    const mid = (lo + hi) / 2;
    const trial = candidate(mid, 0);
    if (trial) { best = trial; lo = mid; }
    else hi = mid;
  }
  // A long title in a narrow face should not force every caption to
  // stay small. In whole-diagram Fit allow a second, nearby size. Each
  // word can keep its validated position if enlargement is unsafe.
  // Keep the opening size uniform when the camera can zoom instead.
  if (best && !protect && lo < 9) {
    const aim = Math.min(preferredType, limit, lo * 1.1);
    if (aim - lo > .15 && display(candidate(aim, 0, best))) return true;
  }
  return display(best);
}

// A coarse-pointer opening may already pan. Keep each complete feature
// visible, with up to six pixels of its original clearance on each side.
// Fit always bypasses this path and remains a true whole-diagram view.
export function openingScale(view, fitZoom) {
  const v = view.viewport, svg = view.target;
  const words = [...svg.querySelectorAll('text')];
  if (!words.length || words.length > 256 || !v.clientWidth || !v.clientHeight) return;
  const sizes = words.map(t => parseFloat(getComputedStyle(t).fontSize));
  const size = Math.min(...sizes);
  if (!(size > 0)) return;
  // A larger face often has room to give some zoom back. Reclaim
  // clipped words first, leaving the whole drawing alone when it fits.
  const reclaim = size * view.zoom > preferredType && view.zoom > fitZoom;
  // Stop zooming as soon as the type clears the reading threshold.
  // A few tenths more here can clip a title on the far edge.
  const threshold = typeThreshold(svg);
  const tryType = fitZoom < view.zoom && size * fitZoom < threshold && size * fitZoom * maxEnlargement >= 4;
  if (!tryType && !reclaim && size * view.zoom >= 9) return;
  const spans = () => [v.scrollWidth - v.clientWidth, v.scrollHeight - v.clientHeight];
  const old = spans();
  const rect = v.getBoundingClientRect();
  const left = rect.left + v.clientLeft, top = rect.top + v.clientTop;
  const gaps = el => {
    const r = el.getBoundingClientRect();
    return [r.left - left, r.top - top, left + v.clientWidth - r.right, top + v.clientHeight - r.bottom];
  };
  const keep = [];
  for (const el of svg.querySelectorAll('text,[data-node],[data-owner-node],[data-label],[data-edge],[data-callout-for]')) {
    const space = gaps(el);
    if (space.every(x => x >= 0)) keep.push([el, space.map(x => Math.min(6, x))]);
  }
  const retained = () => keep.every(([el, before]) => gaps(el).every((g,i) => g >= before[i] - .001));
  // Use spare space at the leading edge only if a clipped phrase
  // can be shown in full, with six pixels clear on both sides.
  function revealWords(bounds) {
    const m = svg.getScreenCTM();
    const [w,h] = spans();
    const sx = v.scrollLeft, sy = v.scrollTop;
    const freeX = Math.max(0, Math.min(w - sx, m.e + bounds.x * m.a - left - 6));
    const freeY = Math.max(0, Math.min(h - sy, m.f + bounds.y * m.d - top - 6));
    if (freeX < 6 && freeY < 6) return;
    let x = 0, y = 0;
    for (const word of words) {
      const [l,t,r,b] = gaps(word);
      if (l < 0 || t < 0 || (r >= 0 && b >= 0)) continue;
      const dx = Math.max(x, Math.ceil(6 - r)), dy = Math.max(y, Math.ceil(6 - b));
      if (dx > freeX || dy > freeY || sx + sy + dx + dy > 16) continue;
      x = dx;
      y = dy;
    }
    if (x || y) {
      v.scrollBy(x, y);
      if (!retained()) v.scrollTo(sx, sy);
    }
  }
  // A few pixels of empty print margin can be the only reason
  // the phone needs to pan. Trim both sides equally, preserving
  // six screen pixels around the ink as well as the opening checks.
  function trim() {
    if (view.zoom <= fitZoom || !spans().some(d => d > 1)) return;
    const prev = view.bounds, [x, y, w, h] = prev;
    const b = svg.getBBox(), room = view.contentSize();
    const take = (span, size, margin) => Math.max(0, Math.min(
      (span - size / view.zoom) / 2, margin - 6.25 / view.zoom, 6 / view.zoom));
    const dx = take(w, room.width, Math.min(b.x - x, x + w - b.x - b.width));
    const dy = take(h, room.height, Math.min(b.y - y, y + h - b.y - b.height));
    if (!dx && !dy) return revealWords(b);
    const adjust = bounds => {
      view.bounds = bounds;
      svg.setAttribute('viewBox', bounds.join(' '));
      view.apply();
    };
    const sx = v.scrollLeft, sy = v.scrollTop;
    adjust([x + dx, y + dy, w - 2 * dx, h - 2 * dy]);
    if (!retained()) {
      adjust(prev);
      v.scrollTo(sx, sy);
    }
    revealWords(b);
  }
  const original = view.zoom;
  // Measure the letters at Fit. Account for any extra zoom in the
  // clearance checks and verify the result in the actual opening view.
  if (tryType) {
    view.zoom = fitZoom;
    view.apply();
    if (fitType(svg, fitZoom, view.bounds, goal => {
      // Prefer the larger type in an expanded view when the extra
      // zoom fits inside the blank margin that trim() can recover.
      const target = fitZoom * Math.max(1, threshold / goal);
      const fits = threshold === preferredType && target <= original &&
        target * view.bounds[2] <= v.clientWidth + 12 && target * view.bounds[3] <= v.clientHeight + 12;
      const zoom = fits ? target : fitZoom * Math.max(1, minimumType / goal);
      if (zoom > original) return false;
      view.zoom = zoom;
      view.apply();
      if (retained()) return true;
      view.zoom = fitZoom;
      view.apply();
      return false;
    }, minimumType)) return trim();
    view.zoom = original;
    view.apply();
    if (!reclaim && size * original >= 9) return;
  }
  view.zoom = reclaim ? Math.max(fitZoom, preferredType / size) : Math.min(1, minimumType / size);
  view.apply();
  const preserve = () => {
    const next = spans();
    if (next.some((n,i) => n > 1 && old[i] <= 1) || next[0]+next[1]-old[0]-old[1] > 16) return false;
    let x = 0, y = 0;
    for (const [el, before] of keep) {
      const after = gaps(el);
      x = Math.max(x, Math.ceil(before[2] - after[2]));
      y = Math.max(y, Math.ceil(before[3] - after[3]));
    }
    v.scrollTo(x, y);
    return v.scrollLeft + v.scrollTop <= 16 && retained();
  };
  if (preserve()) return trim();
  view.zoom = original;
  view.apply();
  v.scrollTo(0, 0);
  if (!reclaim && original > fitZoom) {
    fitType(svg, original, view.bounds, () => {
      if (preserve()) return true;
      v.scrollTo(0, 0);
      return false;
    });
  }
}
