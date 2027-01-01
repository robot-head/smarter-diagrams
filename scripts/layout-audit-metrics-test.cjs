// Keep the independent audit sensitive to shared shafts and misleading labels.
const assert = require('node:assert/strict');
const measure = require('./layout-audit-metrics.cjs');
const path = (edge, ...coords) => ({edge, points: coords.map(([x, y]) => ({x, y}))});
const ports = {out: {point: {x: 0, y: 0}}};
const a = path('a', [0, 0], [16, 0], [40, 0], [40, 60]);
const b = path('b', [80, 60], [80, 0], [0, 0]);
const portKeys = {a: ['out', 'inA'], b: ['inB', 'out']};
const bundle = {ports, routes: {a,b}, labels: []};
assert.equal(measure(bundle).wireLength, 240);
assert.equal(measure(bundle).totalBends, 2);
assert.equal(measure(bundle).overlappingRoutePairs, 1);
assert.equal(measure(bundle, portKeys).overlappingRoutePairs, 0);
assert.equal(measure(bundle, portKeys).sharedPortPairs, 1);
const meeting = path('c', [40, -60], [40, 0], [80, 0]);
const fork = path('c', [40, -60], [40, 0], [0, 0]);
const elbowMetrics = c => measure({...bundle, routes:{a,c}});
assert.equal(elbowMetrics(meeting).properCrossings, 0);
assert.equal(elbowMetrics(meeting).touchingElbowPairs, 1);
assert.equal(elbowMetrics(fork).touchingElbowPairs, 0);
assert.equal(measure(bundle, {...portKeys, b:['inB','other']}).overlappingRoutePairs, 1);
const rejoins = path('b', [40, 50], [40, 10], [80, 10], [80, 0], [0, 0]);
assert.equal(measure({...bundle, routes:{a, b:rejoins}}, portKeys).overlappingRoutePairs, 1);
const same = {a:path('a', [0, 0], [80, 0]), b:path('b', [80, 0], [0, 0])};
assert.equal(measure({...bundle, routes:same}, portKeys).overlappingRoutePairs, 1);

const label = {feature:'a', horizontal:true, anchor:{x:20, y:0}, bounds:{x:20, y:40, w:95, h:24}};
const other = path('b', [0, 20], [80, 20]);
const diagram = {routes: {a, b: other}, labels: [label]};
assert.deepEqual(measure(diagram).captionWarnings.map(w => w.reason), [
  'Intervening route', 'Distant label on short run',
]);
label.bounds = {x:20, y:-18, w:95, h:24};
assert.deepEqual(measure(diagram).captionWarnings, []);
