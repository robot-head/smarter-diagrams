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
