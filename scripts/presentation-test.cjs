const assert = require('node:assert/strict');
const checkSvg = require('./check-rendered-svg.cjs');
module.exports = async (browser, base) => {
  const page = await browser.newPage({viewport:{width:1360,height:1000}});
  await page.goto(base);
  await page.waitForFunction(()=>document.querySelector('#status').textContent.includes('revision'));
  // Negative control for the painted geometry audit. The same line
  // hits multiple features at different sampling steps.
  const collisions = await page.evaluate(checkSvg, `<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 210 100">
    <desc>Connections: probe</desc>
    <g data-node="probe" data-shape="rect"><rect data-silhouette="" x="24" y="25" width="20" height="30" fill="white" stroke="black"/></g>
    <path data-edge="probe" class="edge" stroke="black" d="M10 40 L175 40"/>
    <path data-arrowhead="end" data-edge="probe" fill="black" d="M185 40 L175 36 L175 44 Z"/>
    <g data-label="probe"><text x="75" y="44">overlap</text></g>
    <path data-plane-background="" d="M89 18 L89 67"/>
    <text data-plane-label="probe" x="144" y="44">heading</text>
  </svg>`);
  for (const diagnostic of ['plane border crosses label', 'connector enters label',
    'connector crosses plane heading', 'arrowhead crosses plane heading', 'connector enters node silhouette']) {
    assert(collisions.includes(diagnostic + ': probe'), diagnostic);
  }
  // A large drawing can use bigger lettering without changing the size
  // of captions in a neighboring SVG. Check actual ink at both zooms.
  const transfer = await page.evaluate(async () => {
    const {layout_json, render_svg} = await import(new URL('./pkg/smarter_diagrams.js', location.href));
    const source = [
      'Browser -> Ledger', 'Gateway -> Ledger: update metadata', 'Auth -> Ledger: input',
      'Checkout -> Ledger', 'Ledger -> API: parse', 'API -> Worker: index', 'Worker -> Cache: read',
      'Worker -> Events: apply', 'Worker -> Billing: input', 'Worker -> Search: notify',
    ].join('\n');
    const layout = JSON.parse(layout_json(source));
    const svg = render_svg(source);
    const host = document.createElement('div');
    host.style.cssText = 'position:absolute;visibility:hidden;left:-10000px';
    host.innerHTML = render_svg('a -> b: read') + svg;
    document.body.append(host);
    try {
      const [plain, large] = host.querySelectorAll('svg');
      const size = (root, cls) => parseFloat(getComputedStyle(root.querySelector(cls)).fontSize);
      const sizes = [plain, large].map(root => [size(root,'.connection-label'), size(root,'.node-title')]);
      const clipped = [];
      const view = large.viewBox.baseVal;
      for (const scale of [1, Math.min(720/view.width, 450/view.height)]) {
        large.style.width = view.width * scale + 'px';
        large.style.height = view.height * scale + 'px';
        for (const caption of large.querySelectorAll('[data-label]')) {
          const {feature, bounds: r} = layout.labels.find(l => l.feature === caption.dataset.label);
          const b = caption.querySelector('text').getBBox();
          if (b.x < r.x-r.w/2 || b.x+b.width > r.x+r.w/2 || b.y < r.y-r.h/2 || b.y+b.height > r.y+r.h/2) {
            clipped.push(feature);
          }
        }
      }
      return {svg, sizes, clipped, caption: layout.labels.find(l => l.feature === 'Gateway->Ledger').text};
    } finally { host.remove(); }
  });
  assert.deepEqual(transfer.sizes, [[15,16], [16,17]]);
  assert.deepEqual(transfer.clipped, []);
  assert.equal(transfer.caption, 'update\nmetadata');
  assert.deepEqual(await page.evaluate(checkSvg, transfer.svg), []);
  // Adding the sixth consumer in the editor should give the same two
  // columns as opening the completed source. Undo and redo preserve both.
  const fan = await page.evaluate(async () => {
    const {WasmDocument} = await import(new URL('./pkg/smarter_diagrams.js', location.href));
    const leaf = i => `c${i}: Consumer ${i+1}\nbus -> c${i}: event\n`;
    const source = 'bus: Event log [shape: queue]\n' + [0,1,2,3,4].map(leaf).join('');
    const doc = new WasmDocument(source);
    const host = document.createElement('div');
    host.style.cssText = 'position:absolute;visibility:hidden;left:-10000px';
    document.body.append(host);
    try {
      const before = doc.svg();
      doc.replace_source(doc.revision(), source + leaf(5));
      const after = doc.svg();
      host.innerHTML = after;
      const center = node => {
        const rect = node.getBoundingClientRect();
        return rect.left + rect.width / 2;
      };
      const hub = center(host.querySelector('[data-node="bus"]'));
      const leaves = [...host.querySelectorAll('[data-node^="c"]')].map(center);
      return {
        left: leaves.filter(x => x < hub).length,
        right: leaves.filter(x => x > hub).length,
        undo: doc.undo() && doc.svg() === before,
        redo: doc.redo() && doc.svg() === after,
      };
    } finally { host.remove(); doc.free(); }
  });
  assert.deepEqual(fan, {left:3, right:3, undo:true, redo:true});
  const mesh = 'a: Service A\nb: Service B\nc: Service C\nx: Store X [shape: database]\ny: Store Y [shape: database]\nz: Store Z [shape: database]\n' + ['a','b','c'].flatMap(a=>['x','y','z'].map(b=>`${a} -> ${b}: access\n`)).join('');
  await page.locator('#source').fill(mesh);await page.click('#render');
  await page.waitForFunction(()=>document.querySelectorAll('#canvas [data-node]').length===6);
  const result = await page.evaluate(async source=>{
    const {layout_json,WasmDocument}=await import(new URL('./pkg/smarter_diagrams.js',location.href));
    const l=JSON.parse(layout_json(source)),routes=Object.values(l.routes);
    const cross=(a,b,c,d)=>{
      if(Math.abs(a.y-b.y)<1e-6&&Math.abs(c.x-d.x)<1e-6)return c.x>Math.min(a.x,b.x)+1e-6&&c.x<Math.max(a.x,b.x)-1e-6&&a.y>Math.min(c.y,d.y)+1e-6&&a.y<Math.max(c.y,d.y)-1e-6;
      return Math.abs(a.x-b.x)<1e-6&&Math.abs(c.y-d.y)<1e-6?cross(c,d,a,b):false;
    };
    let crossings=0;for(let i=0;i<routes.length;i++)for(let j=i+1;j<routes.length;j++)for(const [k,p]of routes[i].points.entries())if(k)for(const [q,r]of routes[j].points.entries())if(q)crossings+=cross(routes[i].points[k-1],p,routes[j].points[q-1],r);
    const d=new WasmDocument(source),drag=d.begin_drag(),old=l.nodes.c;
    drag.update(JSON.stringify([{node:'c',position:{x:old.x,y:old.y+4}}]));d.commit_drag(drag);drag.free();const reopened=JSON.parse(layout_json(d.source()));d.free();
    const body=document.querySelector('#canvas [data-node="a"] [data-silhouette]').getBBox();
    const text=document.querySelector('#canvas [data-node="a"] text'),matrix=text.getScreenCTM();
    return {crossings,bodyHeight:body.height,nativeHeight:l.nodes.a.h,minimumStartingTextPx:parseFloat(getComputedStyle(text).fontSize)*matrix.a,reopened:reopened.nodes.c,old};
  },mesh);
  assert.equal(result.crossings,1,'the nonplanar three-by-three graph needs exactly one crossing');
  assert(Math.abs(result.bodyHeight-result.nativeHeight)<.01,'whole-source replacement must use fresh presentation');
  assert.equal(result.reopened.y,result.old.y+4);assert.equal(result.reopened.h,result.old.h);
  assert(result.minimumStartingTextPx>=10,'start at a readable detail scale');
  assert.deepEqual(await page.evaluate(checkSvg,await page.locator('#canvas svg').evaluate(svg=>svg.outerHTML)),[]);
  await page.locator('#canvas').screenshot({path:'artifacts/presentation-mesh-desktop.png'});
  await page.setViewportSize({width:375,height:900});
  assert(await page.evaluate(()=>document.documentElement.scrollWidth<=innerWidth+1));
  await page.locator('#canvas').screenshot({path:'artifacts/presentation-mesh-mobile.png'});
  await page.setViewportSize({width:1360,height:1000});
  const shortcuts='read -> validate -> normalize -> enrich -> filter -> aggregate -> encode -> store: data\nread -> filter: skip optional work\nnormalize -> store: cached result\n';
  await page.locator('#source').fill(shortcuts);await page.click('#render');
  await page.waitForFunction(()=>document.querySelectorAll('#canvas [data-node]').length===8);
  assert.deepEqual(await page.evaluate(checkSvg,await page.locator('#canvas svg').evaluate(svg=>svg.outerHTML)),[]);
  const shortcutCrossings=await page.evaluate(async source=>{
    const {layout_json}=await import(new URL('./pkg/smarter_diagrams.js',location.href));
    const routes=Object.values(JSON.parse(layout_json(source)).routes);
    const cross=(a,b,c,d)=>{
      if(Math.abs(a.y-b.y)<1e-6&&Math.abs(c.x-d.x)<1e-6)return c.x>Math.min(a.x,b.x)+1e-6&&c.x<Math.max(a.x,b.x)-1e-6&&a.y>Math.min(c.y,d.y)+1e-6&&a.y<Math.max(c.y,d.y)-1e-6;
      return Math.abs(a.x-b.x)<1e-6&&Math.abs(c.y-d.y)<1e-6?cross(c,d,a,b):false;
    };
    let count=0;for(let i=0;i<routes.length;i++)for(let j=i+1;j<routes.length;j++)for(let p=1;p<routes[i].points.length;p++)for(let q=1;q<routes[j].points.length;q++)count+=cross(routes[i].points[p-1],routes[i].points[p],routes[j].points[q-1],routes[j].points[q]);return count;
  },shortcuts);
  assert.equal(shortcutCrossings,0,'outside bypasses must not cross the main sequence');
  await page.locator('#canvas').screenshot({path:'artifacts/presentation-shortcuts-desktop.png'});
  await page.close();
  console.log('Presentation: one-crossing mesh, noncrossing shortcuts, editor replacement, readable initial scale, mobile containment, and Wasm drag/reopen passed.');
};
