const assert = require('node:assert/strict');
const fs = require('node:fs');
const path = require('node:path');
const checkSvg = require('./check-rendered-svg.cjs');

const fixture = name => fs.readFileSync(
  path.resolve(__dirname, '../tests/fixtures/stack-' + name + '.diagram'), 'utf8'
);

// Cross all four neighboring links in declaration order, then skip
// the middle plane. Only the middle row needs to change direction.
const reversed = ['strata [app, services, hardware]'];
for (const [i, layer] of ['app', 'services', 'hardware'].entries()) {
  for (let j = 0; j < 4; j++) {
    reversed.push(`p${i}${j} [stratum: ${layer}]`);
    if (j) reversed.push(`p${i}${j-1} -> p${i}${j}: sync`);
    if (i) reversed.push(`p${i-1}${3-j} -> p${i}${j}: store detail`);
  }
}
reversed.push('p00 -> p23: audit');

function crowdedFace(side) {
  const source = ['strata [dispatch, services]', 'hub [stratum: dispatch]',
    `events -> hub.${side}: accept`, `hub.${side} -> queue: send`];
  for (let i = 0; i < 6; i++) {
    source.push(`s${i}: "Service ${i+1}" [stratum: services]`);
    source.push(i % 3 ? `hub.${side} -> s${i}: read` : `s${i} -> hub.${side}: refresh`);
  }
  return source.join('\n');
}

const cases = {
  north: crowdedFace('N'),
  south: crowdedFace('S'),
  west: crowdedFace('W'),
  east: crowdedFace('E'),
  arrivals: fixture('arrivals'),
  corners: fixture('corners'),
  facing: fixture('facing'),
  heading: fixture('heading'),
  nested: fixture('nested'),
  // The dispatch row extends to the left. All three links can turn
  // around the short right side if the hub exchanges anonymous slots.
  uneven: `strata [services, dispatch]
hub: "Operations" [stratum: dispatch]
approval: "Approval" [stratum: dispatch]
approval -> hub.S: release
a: "Delivery service" [stratum: services, shape: queue]
b: "Client" [stratum: services]
c: "Server" [stratum: services, shape: cache]
hub.S -> a: "create invoice"
b -> hub.S: close
c -> hub.S: "status report"`,
  bypass: fixture('bypass'),
  ports: fixture('ports'),
  regions: fixture('regions'),
  reversed: reversed.join('\n'),
  positions: 'strata [app, data]\na [stratum: app]\nb [stratum: data]\na.S(pos: 10) -> b.W(pos: 7): store',
  flow: `strata [app, store]
a [stratum: app]
b [stratum: app]
c [stratum: store]
d [stratum: store]
a -> b: init
b -> c: invoke
c -> d: save
flow request "API call" {
 a -> b -> c -> d
}`,
  empty: 'strata [one, two, three, four]\na [stratum: one]\nb [stratum: four]\na -> b: request',
  table: 'strata [app, hardware]\napi -> orders: insert\norders [shape: sql_table, stratum: hardware] {\n port id: int [side: W]\n}',
  shared: `strata [app, hardware]
api [stratum: app] {
  port call [side: E]
}
host [stratum: hardware] {
  port request [side: W]
}
api#call -> host#request: store
host#request -> api#call: respond`,
  long: `strata [app, storage]
api -> worker: launch
queue [shape: queue, stratum: storage]
api -> queue: "read all important events from the session store and deliver them in the correct order to the nearest available host or redirect the request to the queue"
worker -> queue: next task`,
};

module.exports = async function stackRegressions(page) {
  for (const [name, source] of Object.entries(cases)) {
    for (const angle of [0, .4, Math.PI/4]) {
      const fan = ['north', 'south', 'east', 'west', 'arrivals', 'corners', 'heading', 'facing', 'uneven'].includes(name);
      const result = await page.evaluate(async ({source, angle, fan}) => {
        const {stack_json} = await import('./pkg-runtime/smarter_diagrams.js');
        const {svg, vias, planes} = JSON.parse(stack_json(source, angle));
        const doc = new DOMParser().parseFromString(svg, 'image/svg+xml');
        const captions = [...doc.querySelectorAll('[data-label]')].map(el => el.dataset.label);
        const missing = vias.filter(v => !captions.includes(v.edge));
        // Check the rounded SVG as well as the original polylines tested
        // in Rust. Nearly parallel dashed paths can look like a single
        // line for hundreds of pixels without ever crossing.
        if (fan) {
          const earlier = [];
          for (const path of doc.querySelectorAll('path.edge')) {
            const id = path.dataset.edge;
            if (!vias.some(v => v.edge === id)) continue;
            const length = path.getTotalLength();
            const points = [];
            for (let d = 0; d < length; d += 4) {
              const {x, y} = path.getPointAtLength(d);
              const close = earlier.find(p => (x - p.x) ** 2 + (y - p.y) ** 2 < 8 ** 2);
              if (close) throw Error(`${id} within 8 px of ${close.id} at ${angle} radians`);
              points.push({x, y, id});
            }
            earlier.push(...points);
          }
        }
        const ports = new Map(planes.flatMap(p => Object.entries(p.layout.ports)));
        const misplaced = [];
        let reserved = 0;
        for (const head of doc.querySelectorAll('[data-arrowhead]')) {
          const {edge, arrowhead} = head.dataset;
          if (!vias.some(v => v.edge === edge)) continue;
          const key = edge + (arrowhead === 'end' ? ':target' : ':source');
          const slot = ports.get(key);
          if (!slot) continue;
          reserved++;
          const tip = head.getPointAtLength(0);
          if (Math.hypot(tip.x - slot.point.x, tip.y - slot.point.y) > .02) misplaced.push(key);
        }
        const order = planes.map(p => Object.entries(p.layout.nodes).sort(([,a],[,b]) => a.x-b.x).map(([id]) => id));
        return {svg, missing, misplaced, reserved, order, count: doc.querySelectorAll('[data-plane-label]').length};
      }, {source, angle, fan});
      const context = `${name} stack at ${angle} radians`;
      assert.deepEqual(result.missing, [], context);
      assert.deepEqual(result.misplaced, [], context);
      if (name === 'uneven') assert.equal(result.reserved, 2, context);
      assert.equal(result.count, result.order.length, context);
      assert.deepEqual(await page.evaluate(checkSvg, result.svg), [], context);
      if (name === 'regions') {
        assert.deepEqual(result.order[0], ['app0', 'app2', 'app1'], context);
        assert.deepEqual(result.order[2], ['b0', 'w0', 'b1', 'w1'], context);
      }
      if (name === 'flow') {
        for (const text of ['1 · init', '2 · invoke', '3 · save']) {
          assert(result.svg.includes(text), text + " is missing in " + context);
        }
      }
      if (name === 'reversed') {
        assert.deepEqual(result.order[1], ['p13','p12','p11','p10'], context);
        assert.equal(result.order[0][0], 'p00', context);
        assert.equal(result.order[2][0], 'p20', context);
      }
    }
  }
};
