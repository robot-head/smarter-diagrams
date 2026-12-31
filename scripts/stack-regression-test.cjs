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
      const result = await page.evaluate(async ({source, angle}) => {
        const {stack_json} = await import('./pkg-runtime/smarter_diagrams.js');
        const {svg, vias, planes} = JSON.parse(stack_json(source, angle));
        const doc = new DOMParser().parseFromString(svg, 'image/svg+xml');
        const captions = [...doc.querySelectorAll('[data-label]')].map(el => el.dataset.label);
        const missing = vias.filter(v => !captions.includes(v.edge));
        const order = planes.map(p => Object.entries(p.layout.nodes).sort(([,a],[,b]) => a.x-b.x).map(([id]) => id));
        return {svg, missing, order, count: doc.querySelectorAll('[data-plane-label]').length};
      }, {source, angle});
      const context = `${name} stack at ${angle} radians`;
      assert.deepEqual(result.missing, [], context);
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
