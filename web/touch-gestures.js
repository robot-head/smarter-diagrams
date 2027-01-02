// One-finger panning and two-finger diagram zoom share the same camera.
export function touchGestures(viewport, {getZoom, setZoom, enabled = () => true, onTap}) {
  const points = new Map();
  let baseline, tap;
  const distance = p => Math.hypot(p[1].x - p[0].x, p[1].y - p[0].y);
  function reset() {
    baseline = {
      points: [...points.values()],
      left: viewport.scrollLeft, top: viewport.scrollTop, zoom: getZoom(),
    };
  }
  const nearStart = event => tap && Math.hypot(event.clientX - tap.x, event.clientY - tap.y) < 6;
  viewport.addEventListener('pointerdown', event => {
    if (event.pointerType !== 'touch' || !enabled()) return;
    const point = {x: event.clientX, y: event.clientY};
    // Captured releases target the viewport. Remember what the user
    // actually touched and cancel the tap if another finger joins.
    tap = !points.size && event.isPrimary ? {...point, target: event.target} : undefined;
    points.set(event.pointerId, point);
    reset();
    viewport.setPointerCapture(event.pointerId);
  });
  viewport.addEventListener('pointermove', event => {
    if (!points.has(event.pointerId)) return;
    event.preventDefault();
    if (!nearStart(event)) tap = undefined;
    points.set(event.pointerId, {x: event.clientX, y: event.clientY});
    const p = [...points.values()];
    if (p.length > 1 && baseline.points.length > 1) {
      const before = distance(baseline.points);
      if (before > 0) setZoom(baseline.zoom * distance(p) / before);
    } else if (p.length === 1) {
      viewport.scrollTo(baseline.left + baseline.points[0].x - p[0].x,
        baseline.top + baseline.points[0].y - p[0].y);
    }
  }, {passive: false});
  function end(event) {
    if (!points.delete(event.pointerId)) return;
    const target = event.type === 'pointerup' && enabled() && nearStart(event) && tap.target;
    tap = undefined;
    reset();
    if (target && viewport.contains(target)) onTap?.(target, event);
  }
  for (const type of ['pointerup', 'pointercancel', 'lostpointercapture']) {
    viewport.addEventListener(type, end);
  }
}
