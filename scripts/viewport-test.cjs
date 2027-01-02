// Check the measured content rectangle against the real Rust/Wasm solver.
const assert = require('node:assert/strict');
const fs = require('node:fs');
const path = require('node:path');
const checkSvg = require('./check-rendered-svg.cjs');

module.exports = async (browser, url) => {
  const page = await browser.newPage({viewport: {width: 1480, height: 1040}});
  const errors = [];
  page.on('pageerror', e => errors.push(e.message));
  const source = name => fs.readFileSync(path.join(__dirname, '../tests/fixtures/viewport', name + '.diagram'), 'utf8');
  try {
    await page.clock.install();
    await page.goto(url);
    await page.waitForSelector('#canvas svg [data-node]');
    // Measure glyphs, lines and silhouettes after the solver exchanges
    // axes or changes a fork's orientation, including non-rectangular nodes.
    for (const name of ['nested', 'four-forks', 'return']) {
      const svg = await page.evaluate(async text => {
        const {render_svg_with_options} = await import('./pkg/smarter_diagrams.js');
        const viewport = {width: 360, height: 640};
        return render_svg_with_options(text, JSON.stringify({viewport}));
      }, source(name));
      assert.deepEqual(await page.evaluate(checkSvg,svg),[],name + ' viewport geometry');
    }
    const controls = page.locator('#canvas-controls');
    const fit = () => controls.getByRole('button', {name: 'Fit diagram'}).click();
    const render = async text => {
      await page.locator('#source').fill(text);
      await page.locator('#render').click();
      await fit();
    };
    await page.evaluate(async () => {
      const {WasmDocument} = await import('./pkg/smarter_diagrams.js');
      const {screenFit} = await import('./screen-fit.js');
      const {standaloneSvg} = await import('./svg-download.js');
      const original = WasmDocument.prototype.set_viewport;
      const seen = [];
      WasmDocument.prototype.set_viewport = function(width, height) {
        const before = this.revision(), src = this.source();
        const changed = original.call(this, width, height);
        seen.push({width, height, changed, saved: this.revision() === before && this.source() === src});
        // Exercise a host that replaces the entire SVG.
        if (changed && window.screenTest?.replaceSvg) v.replaceChildren();
        return changed;
      };
      const v = document.querySelector('#canvas');
      // Include asymmetric insets and a non-default border. Neither the
      // controls nor a reader's zoomed SVG should be part of the measurement.
      const css = document.createElement('style');
      document.head.append(css);
      window.screenTest = {
        seen,
        resize(width, height) {
          css.textContent = '#canvas[data-responsive]{box-sizing:border-box;min-height:0!important;' +
            'scrollbar-gutter:auto;padding:5px 9px 13px 15px!important;border:2px solid;' +
            'width:' + (width+28) + 'px;height:' + (height+22) + 'px;}';
        },
        measure() {
          const svg = v.querySelector('svg'), r = svg.getBoundingClientRect();
          const label = v.querySelector('.connection-label');
          const native = svg.dataset.nativeViewBox;
          const box = native.split(/\s+/).map(Number);
          const size = {width: v.clientWidth - 24, height: v.offsetHeight - 22};
          const fit = screenFit(box, size);
          const download = new DOMParser().parseFromString(standaloneSvg(svg),'image/svg+xml').documentElement;
          return {
            native, box: svg.getAttribute('viewBox').split(/\s+/).map(Number),
            expected: fit.bounds, download: download.getAttribute('viewBox'),
            edge: v.querySelector('[data-draggable-label][data-highlighted]')?.dataset.label,
            px: label && parseFloat(getComputedStyle(label).fontSize) * label.getScreenCTM().a,
            width: r.width, height: r.height, size, zoom: svg.getScreenCTM().a,
            overflow: v.scrollWidth > v.clientWidth + 1 || v.scrollHeight > v.clientHeight + 1,
            seen,
          };
        }
      };
    });
    const state = () => page.evaluate(() => window.screenTest.measure());
    const resize = async (width, height) => {
      await page.evaluate(([w,h]) => window.screenTest.resize(w,h), [width,height]);
      await page.waitForFunction(([w,h]) => {
        const last = window.screenTest.seen.at(-1);
        return last?.width === w && last?.height === h;
      }, [width,height]);
    };
    const check = (s,w,h) => {
      assert.deepEqual(s.size, {width:w, height:h});
      assert.equal(s.overflow, false);
      assert(s.width <= w + .05 && s.height <= h + .05);
      assert.deepEqual(s.box, s.expected);
      assert.equal(s.native, s.download);
      assert(s.seen.every(x => x.saved));
    };
    await fit();
    await resize(680,500);
    await render(source('parallel'));
    const parallel = await state();
    check(parallel,680,500);
    assert(parallel.px >= 13.5);
    assert.notEqual(parallel.native,parallel.box.join(' '));
    // Replacing the whole example with disjoint IDs should use a fresh cache.
    await render('start -> finish\n');
    await render(source('join').replace('n4: Ledger', 'n4: Ledger [link: "#ledger"]'));
    await page.locator('#canvas').focus();
    await page.keyboard.press('Shift+ArrowRight');
    const trace = (await state()).edge;
    assert(trace);
    await resize(360,640);
    const portrait = await state();
    check(portrait,360,640);
    assert.equal(portrait.edge,trace);
    assert(portrait.px > 11 && portrait.height > 600);
    assert.equal(portrait.seen.at(-1).changed,true);
    const count = portrait.seen.length;
    // Pace resize notifications with a virtual clock. On a loaded runner a
    // single real animation frame can outlast the entire debounce window.
    await page.clock.pauseAt(new Date((await page.evaluate(() => Date.now())) + 5000));
    for (const w of [380,340,362,361]) {
      await page.evaluate(width => new Promise(resolve => {
        const observer = new ResizeObserver(([entry]) => {
          if (entry.contentRect.width !== width) return;
          observer.disconnect();
          resolve();
        });
        observer.observe(document.querySelector('#canvas'));
        window.screenTest.resize(width,640);
      }),w);
      await page.clock.runFor(50);
    }
    assert.equal((await state()).seen.length,count);
    await page.clock.runFor(100);
    await page.clock.resume();
    const steady = await state();
    assert.equal(steady.seen.length,count+1);
    assert.equal(steady.seen.at(-1).width,361);
    assert.equal(steady.seen.at(-1).changed,false);
    assert.equal(steady.native,portrait.native);
    await controls.getByRole('button',{name:'Zoom in'}).click();
    const manual = await state();
    await page.evaluate(() => window.screenTest.resize(960,600));
    // Wait beyond the resize debounce, including while manual zoom is active.
    await page.waitForTimeout(260);
    const locked = await state();
    assert.equal(locked.native,manual.native);
    assert.equal(locked.zoom,manual.zoom);
    assert.equal(locked.seen.length,manual.seen.length);
    await fit();
    const desktop = await state();
    check(desktop,960,600);
    assert.notEqual(desktop.native,portrait.native);
    await resize(360,640);
    const back = await state();
    check(back,360,640);
    assert.equal(back.native,portrait.native);
    await page.waitForTimeout(260);
    assert.equal((await state()).seen.length,back.seen.length);
    // The focusable element is the anchor wrapping the node. Force a
    // replacement SVG and verify that keyboard navigation can resume.
    const link = page.locator('#canvas a[href="#ledger"]');
    await link.focus();
    const oldLink = await link.elementHandle();
    await page.evaluate(() => {window.screenTest.replaceSvg = true;});
    await resize(960,600);
    assert.equal((await state()).seen.at(-1).changed,true);
    assert.equal(await oldLink.evaluate(el => el.isConnected),false);
    assert.equal(await link.evaluate(el => el === document.activeElement),true);
    await oldLink.dispose();
    // An unlabeled arrow has no separate caption to serve as its anchor.
    // Follow the same edge ID through a complete replacement of the SVG.
    await page.locator('#canvas').focus();
    const arrow = page.locator('#canvas path.edge[data-caption=""]');
    await arrow.scrollIntoViewIfNeeded();
    const point = await arrow.evaluate(path => {
      const p = path.getPointAtLength(path.getTotalLength()/2).matrixTransform(path.getScreenCTM());
      return {x:p.x, y:p.y};
    });
    await page.mouse.click(point.x,point.y);
    assert(await page.locator('.diagram-line-reader').isVisible());
    assert.equal(await arrow.getAttribute('data-highlighted'),'');
    await resize(360,640);
    assert.equal((await state()).seen.at(-1).changed,true);
    assert.equal(await arrow.getAttribute('data-highlighted'),'');
    assert.equal(await page.locator('#canvas [data-line-end]').count(),2);
    await page.locator('.line-close').click();
    await page.evaluate(async source => {
      await import('./embed.js');
      const el = document.createElement('smarter-diagram');
      el.id = 'responsive-embed';
      el.setAttribute('fit','');
      el.setAttribute('theme','dark');
      el.textContent = source;
      el.style.cssText = 'width:360px;height:640px';
      document.body.append(el);
    }, source('join')
      .replace('n4: Ledger', 'n4: Ledger [link: "#ledger"]')
      .replace('n1 -> n2: auth', 'n1 -> n2: auth [link: "#ledger"]'));
    const embed = page.locator('#responsive-embed');
    const diagram = embed.locator('svg');
    await diagram.waitFor();
    const dimensions = () => diagram.evaluate(svg => {
      const {width, height} = svg.getBoundingClientRect();
      return {width,height};
    });
    const small = await dimensions();
    assert(small.width <= 360.05 && small.height > 600 && small.height <= 640.05);
    // Both an arrow and a node use the same destination. Restore the
    // anchor around the caption, even though the shaft comes first.
    const captionLink = embed.locator('a[href="#ledger"]').filter({has: page.locator('[data-label]')});
    await captionLink.focus();
    await embed.evaluate(el => {el.style.cssText = 'width:960px;height:600px';});
    await page.waitForFunction(() => {
      const svg = document.querySelector('#responsive-embed').shadowRoot.querySelector('svg');
      return svg && svg.getBoundingClientRect().width > 780;
    });
    const big = await dimensions();
    assert(big.width <= 960.05 && big.height <= 600.05);
    assert.equal(await captionLink.evaluate(el => el === el.getRootNode().activeElement),true);
    await embed.evaluate(el => el.removeAttribute('fit'));
    await page.waitForFunction(() => {
      const el = document.querySelector('#responsive-embed');
      return el.dataset.sdReady && el.shadowRoot.querySelector('svg').getAttribute('width') === '100%';
    });
    await embed.evaluate(el => el.remove());
    assert.deepEqual(errors, []);
    console.log('Measured Fit, responsive geometry, caption trace, resize stability, zoom and SVG margins passed.');
  } finally {
    await page.close();
  }
};
