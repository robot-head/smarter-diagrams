const { chromium } = require('playwright');
const assert = require('node:assert/strict');
const fs = require('node:fs');
const browserOptions = require('./browser-options.cjs');
const checkSvg = require('./check-rendered-svg.cjs');
(async () => {
  const browser = await chromium.launch(browserOptions(process.env.DIAGRAM_TEST_URL || 'http://127.0.0.1:8765/web/', true));
  const page = await browser.newPage({ viewport: { width: 1360, height: 900 } });
  fs.mkdirSync('artifacts', { recursive: true });
  const errors = [];
  page.on('pageerror', error => errors.push(error.message));
  await page.goto(process.env.DIAGRAM_TEST_URL || 'http://127.0.0.1:8765/web/');
  await page.waitForFunction(() => document.querySelector('#status').textContent.includes('revision'));
  assert.equal(await page.locator('[data-node]').count(), 4);
  const original = await page.locator('#source').inputValue();
  const energy = page.locator('#layout-energy');
  const readEnergy = () => energy.evaluate(panel => {
    const total = panel.querySelector('#energy-total');
    const parts = [...panel.querySelectorAll('data[data-term]')];
    return {
      total: Number(total.value),
      terms: Object.fromEntries(parts.map(p => [p.dataset.term, Number(p.value)])),
    };
  });
  assert.equal(await energy.getAttribute('open'), null);
  assert.equal(await energy.locator('#energy-total').textContent(), '');
  await energy.locator('summary').click();
  await energy.locator('#energy-total[value]').waitFor();
  const initialScore = await readEnergy();
  assert(initialScore.total > 0);
  assert.deepEqual(Object.keys(initialScore.terms), ['wire', 'bends', 'detours', 'direction', 'crossings', 'captions', 'frame', 'movement']);
  const termTotal = Object.values(initialScore.terms).reduce((a, b) => a + b, 0);
  assert(Math.abs(initialScore.total - termTotal) < 1e-6);
  const palette = () => page.locator('#canvas > svg').getAttribute('data-explicit-theme');
  await page.selectOption('#theme-preset', 'solarized-dark');
  assert.equal(await palette(), 'solarized-dark');
  const box = await page.locator('[data-node="gateway"]').boundingBox();
  await page.mouse.move(box.x + box.width / 2, box.y + box.height / 2);
  await page.locator('#canvas [data-node="db"].context-node').waitFor();
  assert.equal(await palette(), 'solarized-dark', 'hover');
  await page.mouse.down(); await page.mouse.move(box.x + box.width / 2, box.y + box.height / 2 + 100);
  await page.evaluate(() => new Promise(done => requestAnimationFrame(() => requestAnimationFrame(done))));
  assert.equal(await palette(), 'solarized-dark', 'drag preview');
  await page.mouse.up();
  await page.waitForFunction(() => document.querySelector('#source').value.includes('@pin'));
  assert.equal(await palette(), 'solarized-dark', 'drag release');
  const movedScore = await readEnergy();
  assert.notEqual(movedScore.total, initialScore.total);
  await page.click('#undo'); assert.equal(await page.locator('#source').inputValue(), original);
  assert.deepEqual(await readEnergy(), initialScore);
  await page.click('#redo'); assert.match(await page.locator('#source').inputValue(), /@pin/);
  assert.deepEqual(await readEnergy(), movedScore);
  await energy.locator('summary').click();
  await page.click('#next'); await page.waitForFunction(() => document.querySelector('#status').textContent.includes('step 1/'));
  await page.click('#next'); await page.waitForFunction(() => document.querySelector('#status').textContent.includes('step 2/'));
  assert.equal(await palette(), 'solarized-dark', 'flow playback');
  await page.selectOption('#theme-preset', 'auto');
  assert.equal(await palette(), null);
  assert.equal(await page.locator('#canvas > svg').evaluate(svg => svg.style.getPropertyValue('--sd-overload')), '');
  assert.equal(await page.locator('#canvas > svg').evaluate(svg => svg.style.background), '');
  await page.click('#simulate');
  await page.waitForFunction(() => document.querySelector('#metrics').textContent.includes('saturation'));
  await page.locator('#load').fill('180'); await page.locator('#load').dispatchEvent('input');
  await page.waitForFunction(()=>document.querySelector('#canvas [data-node="worker"]')?.dataset.saturation==='100');
  assert.match(await page.locator('#canvas [data-node="worker"] [data-simulation-overlay]').textContent(),/100% full/);
  assert.equal(await page.locator('#canvas [data-node="worker"] [data-silhouette]').evaluate(el=>getComputedStyle(el).stroke),'rgb(165, 59, 36)');
  await page.screenshot({path:'artifacts/simulation-overloaded.png',fullPage:true});
  const cut=await page.evaluate(() => {const arrow=document.querySelector('[data-arrowhead]');const id=arrow.dataset.edge;arrow.dispatchEvent(new MouseEvent('click',{bubbles:true,shiftKey:true}));return id;});
  assert.match(await page.locator('#status').textContent(), /Cut:/);
  assert(await page.locator('#canvas [data-edge]').evaluateAll((parts,id)=>parts.filter(p=>p.dataset.edge===id).every(p=>(p.dataset.arrowhead?getComputedStyle(p).fill:getComputedStyle(p).stroke)==='rgb(179, 51, 54)'),cut),'cut shafts and heads must share their state color');
  await page.click('#simulate');
  assert.match(await page.locator('#status').textContent(), /step 2\/3/);
  assert.equal(await page.locator('#metrics').textContent(), '');
  assert.equal(await page.locator('#canvas [data-simulation-overlay]').count(), 0);
  // Invalid simulation settings can still describe a valid diagram.
  // Opening it must release the worker and permit a corrected restart.
  const valid = await page.locator('#source').inputValue();
  await page.locator('#source').fill('client @sim(service_rate: invalid)\nclient -> worker\n');
  await page.click('#simulate');
  await page.waitForFunction(() => document.querySelector('#status').textContent.includes('invalid @sim service_rate'));
  assert.equal(await page.locator('#simulate').getAttribute('aria-pressed'), 'false');
  assert(await page.locator('#simulation-legend').isHidden());
  await page.click('#undo');
  assert.equal(await page.locator('#source').inputValue(), valid);
  await page.click('#simulate');
  await page.waitForFunction(() => document.querySelector('#metrics').textContent.includes('saturation'));
  await page.click('#simulate');
  assert.match(await page.locator('#status').textContent(), /revision/);
  const api = await page.evaluate(async () => {
    const { WasmDocument, render_svg } = await import(new URL('./pkg/smarter_diagrams.js',location.href).href);
    const d = new WasmDocument('a\nb\n');
    d.edit(d.revision(), JSON.stringify([{ PinNode: { node: 'a', pin: { AbsoluteGrid: { x: 0, y: 0 } }, size_lock: null } }]));
    const source = d.source(); const undo = d.undo(); const restored = d.source(); d.free();
    const u=new WasmDocument('α -> β\n');u.replace_source(u.revision(),'α -> γ: λ\n');const unicode=u.source();u.free();
    return { source, undo, restored, unicode, svg: render_svg('x -> y: hello\n') };
  });
  assert.match(api.source, /@pin/); assert(api.undo); assert.equal(api.restored, 'a\nb\n'); assert.match(api.svg, /<svg/);assert.equal(api.unicode,'α -> γ: λ\n');
  assert(!api.svg.includes('<marker'), 'Wasm must use the joined arrow geometry');
  assert(api.svg.includes('data-arrowhead="end"'), 'Wasm arrowhead missing');
  for (const port of api.svg.split('<circle data-port=').slice(1)) assert(port.split('>')[0].includes('fill="transparent"'), 'Wasm port dot covers the arrow tip');
  assert.deepEqual(await page.evaluate(checkSvg,api.svg),[],'Wasm rendering geometry');
  const flows = await page.evaluate(async () => {
    const { render_svg } = await import(new URL('./pkg/smarter_diagrams.js', location.href).href);
    return render_svg(`http: Client
api: API
queue: Jobs [shape: queue]
worker: Worker
db: Database
http -> api: request
api -> queue: enqueue
queue -> worker: consume
worker -> db: write
worker -> api: ack
db -> http: result
flow purchase { http -> api -> queue -> worker -> db }
flow status { worker -> api -> queue }`);
  });
  assert.deepEqual(await page.evaluate(checkSvg, flows), [], 'overlapping flow badges');
  const gaps = await page.evaluate(markup => {
    const doc = new DOMParser().parseFromString(markup, 'image/svg+xml');
    return [...doc.querySelectorAll('[data-label]:has(.label-anchor) rect')].map(rect => {
      const dot = rect.parentElement.querySelector('.label-anchor');
      const x = dot.cx.baseVal.value - rect.x.baseVal.value;
      const y = dot.cy.baseVal.value - rect.y.baseVal.value;
      return Math.hypot(Math.max(0, -x, x - rect.width.baseVal.value),
                        Math.max(0, -y, y - rect.height.baseVal.value));
    });
  }, flows);
  assert(gaps.length >= 2 && gaps.every(gap => gap >= 5.98),
    'leave visible stem between each adjacent flow badge and its shaft: ' + gaps);
  const reports = await page.evaluate(async () => {
    const { WasmDocument } = await import(new URL('./pkg/smarter_diagrams.js', location.href).href);
    const source = 'a @pin(grid: 0,0)\nb @pin(grid: 30,0)\na.E -> b.W: send\n';
    const doc = WasmDocument.new_with_options(source, JSON.stringify({ weights: { length: 3 } }));
    try {
      const before = JSON.parse(doc.energy_json());
      doc.replace_source(doc.revision(), source.replace('30,0', '34,0'));
      const revision = doc.revision();
      const after = JSON.parse(doc.energy_json());
      const readOnly = revision === doc.revision() && doc.undo();
      return { before, after, readOnly, restored: JSON.parse(doc.energy_json()) };
    } finally {
      doc.free();
    }
  });
  assert(reports.readOnly);
  assert.deepEqual(reports.before, reports.restored);
  assert.equal(reports.before.components.movement, 0);
  assert(reports.after.components.movement > 0);
  assert.equal(reports.after.components.wire - reports.before.components.wire, 12);
  const sum = Object.values(reports.after.components).reduce((x, y) => x + y, 0);
  assert(Math.abs(reports.after.total - sum) < 1e-6);
  const themeCheck = await page.evaluate(async () => {
    const w = await import(new URL('./pkg/smarter_diagrams.js', location.href).href);
    const themes = JSON.parse(w.available_themes_json());
    const source = 'in: Events [shape: queue]\nin -> out: read';
    const doc = new w.WasmDocument(source);
    try {
      const mismatches = ['', ' auto ', 'AUTO', ...themes.map(t => t.id)].filter(id =>
        doc.svg_themed(id) !== w.render_svg_themed(source, id));
      const before = doc.revision();
      doc.set_theme('solarized-dark');
      try { doc.set_theme('unknown preset'); return {invalid: 'accepted'}; } catch {}
      if (doc.svg() !== doc.svg_themed('solarized-dark')) return {invalid: 'changed palette'};
      doc.set_theme('auto');
      if (doc.revision() !== before || doc.undo() || doc.svg() !== w.render_svg(source))
        return {invalid: 'changed document'};
      return { mismatches, auto: doc.svg_themed(' auto ') === w.render_svg(source),
        menu: themes.length > 0 && themes.every(t => t.id && t.label && typeof t.dark === 'boolean') };
    } finally {
      doc.free();
    }
  });
  assert.deepEqual(themeCheck, { mismatches: [], auto: true, menu: true });
  fs.mkdirSync('artifacts', { recursive: true }); await page.screenshot({ path: 'artifacts/wasm-demo.png', fullPage: true });
  await page.goto(new URL('advanced.html', process.env.DIAGRAM_TEST_URL || 'http://127.0.0.1:8765/web/').href);
  await page.waitForFunction(() => document.querySelector('#status').textContent.includes('ready'));
  const mode=await page.locator('#status').textContent();
  console.log('Stratum renderer:',mode);
  assert.equal(await page.locator('#stack [data-node]').count(),3);
  assert.equal(await page.locator('#stack [data-arrowhead="end"]').count(),3);
  assert.equal(await page.locator('#stack [data-plane-background]').count(),2);
  assert((await page.locator('#stack').textContent()).includes('RPC'));
  assert((await page.locator('#stack').textContent()).includes('runs on'));
  const stackSvg=await page.evaluate(async()=>{const {stack_json}=await import(new URL('./pkg-runtime/smarter_diagrams.js',location.href).href);return JSON.parse(stack_json(document.querySelector('#strata').value,.4)).svg;});
  assert.deepEqual(await page.evaluate(checkSvg,stackSvg),[],'spatial presentation geometry');
  assert.equal(await page.locator('#diff [data-node]').count(),4);
  await page.locator('#tilt').fill('0.7');await page.locator('#tilt').dispatchEvent('input');
  await page.locator('#morph').fill('0');await page.locator('#morph').dispatchEvent('input');
  await page.waitForFunction(()=>document.querySelector('#diff [data-node="worker"]').getAttribute('opacity')==='0');
  assert.equal(await page.locator('#diff [data-node="worker"]').getAttribute('opacity'),'0');
  await page.locator('#morph').fill('1');await page.locator('#morph').dispatchEvent('input');
  await page.waitForFunction(()=>document.querySelector('#diff [data-node="worker"]').getAttribute('opacity')==='1');
  assert.equal(await page.locator('#diff [data-node="worker"]').getAttribute('opacity'),'1');
  await page.screenshot({path:'artifacts/spatial-tools.png',fullPage:true});
  await page.setViewportSize({width:375,height:812});
  await page.reload();await page.waitForFunction(()=>document.querySelector('#status').textContent.includes('ready'));
  assert(await page.locator('.source-panel').evaluateAll(panels=>panels.every(panel=>!panel.open)),'mobile source panels should start collapsed');
  await page.locator('#stack-controls').getByRole('button',{name:'Fit diagram',exact:true}).click();
  assert(await page.locator('#stack .stack-stage').evaluate(stage=>stage.getBoundingClientRect().width<=stage.parentElement.clientWidth+1));
  await page.locator('#stack-controls').getByRole('button',{name:'Actual size (100%)',exact:true}).click();
  assert.equal(await page.locator('#stack-controls output').textContent(),'100%');
  assert(await page.evaluate(()=>document.documentElement.scrollWidth<=innerWidth+1),'spatial viewer must contain mobile overflow');
  await page.screenshot({path:'artifacts/spatial-tools-mobile.png',fullPage:true});
  await require('./visual-regression-test.cjs')(browser,page,process.env.DIAGRAM_TEST_URL || 'http://127.0.0.1:8765/web/');
  await require('./node-drag-test.cjs')(browser,page,process.env.DIAGRAM_TEST_URL || 'http://127.0.0.1:8765/web/');
  await require('./drag-stability-test.cjs')(browser,process.env.DIAGRAM_TEST_URL || 'http://127.0.0.1:8765/web/');
  await require('./drop-continuity-test.cjs')(browser,process.env.DIAGRAM_TEST_URL || 'http://127.0.0.1:8765/web/');
  await require('./manual-label-test.cjs')(browser,process.env.DIAGRAM_TEST_URL || 'http://127.0.0.1:8765/web/');
  await require('./label-drag-test.cjs')(browser,process.env.DIAGRAM_TEST_URL || 'http://127.0.0.1:8765/web/');
  await require('./snapping-test.cjs')(browser,process.env.DIAGRAM_TEST_URL || 'http://127.0.0.1:8765/web/');
  await require('./presentation-test.cjs')(browser,process.env.DIAGRAM_TEST_URL || 'http://127.0.0.1:8765/web/');
  await require('./quality-corpus-test.cjs')(browser,process.env.DIAGRAM_TEST_URL || 'http://127.0.0.1:8765/web/');
  await require('./viewport-test.cjs')(browser,process.env.DIAGRAM_TEST_URL || 'http://127.0.0.1:8765/web/');
  await require('./connection-reader-test.cjs')(browser,process.env.DIAGRAM_TEST_URL || 'http://127.0.0.1:8765/web/');
  assert.deepEqual(errors, []); console.log('Browser: Wasm geometry, pointer edits, trace playback, visible overload/cut state, semantic strata, branch morph, and mobile source/zoom controls passed.');
  await browser.close();
})().catch(error => { console.error(error); process.exit(1); });
