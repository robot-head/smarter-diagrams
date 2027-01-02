// Exercise the same Wasm document, editor, touch handling and SVG export
// that ship in the viewer. Four independent arrows share the same caption.
const assert = require('node:assert/strict');
const fs = require('node:fs');
const path = require('node:path');

module.exports = async (browser, url) => {
  const page = await browser.newPage({
    viewport: {width: 410, height: 888}, hasTouch: true, isMobile: true, deviceScaleFactor: 2,
  });
  const errors = [];
  page.on('pageerror', error => errors.push(error.message));
  const source = fs.readFileSync(path.join(__dirname, '../tests/fixtures/viewport/repeated.diagram'), 'utf8');
  try {
    await page.route('**/examples/reader-test.diagram', route =>
      route.fulfill({contentType:'text/plain', body:source}));
    await page.goto(url + '?example=reader-test');
    const view = page.locator('#canvas');
    const panel = page.locator('.diagram-line-reader');
    const fit = page.getByRole('button', {name:'Fit diagram'});
    const zoom = panel.locator('.line-zoom');
    const target = 'p2->p9';
    const caption = id => view.locator('[data-label="' + id + '"] text');
    const active = view.locator('path.edge[data-highlighted]');
    const camera = () => view.evaluate(el =>
      [el.querySelector('svg').getScreenCTM().a, el.scrollLeft, el.scrollTop]);
    const sizes = () => view.evaluate(el => {
      const words = [...el.querySelectorAll('svg text')];
      return Math.min(...words.map(t => parseFloat(getComputedStyle(t).fontSize) * t.getScreenCTM().a));
    });
    await caption(target).waitFor();
    assert(await sizes() >= 9, 'readable phone opening');
    await page.addStyleTag({content:'#canvas[data-responsive]{width:378px;height:658px;max-height:none}'});
    await fit.tap();
    await page.waitForFunction(() => document.querySelector('#canvas [data-screen-type]'));
    assert(await sizes() >= 9, 'measured lettering at Fit');
    const overview = await camera();
    const state = await view.evaluate(el => {
      const svg=el.querySelector('svg');
      return {overflow: el.scrollWidth > el.clientWidth+1 || el.scrollHeight > el.clientHeight+1,
        matching: [...svg.querySelectorAll('path.edge[data-caption="flush cache"]')].map(e => e.dataset.edge)};
    });
    assert.equal(state.overflow, false);
    assert.equal(state.matching.length,4);
    for (const id of state.matching) {
      await caption(id).tap();
      assert.equal(await active.count(), 1);
      assert.equal(await active.getAttribute('data-edge'), id);
      assert.equal(await panel.locator('.line-words').textContent(), 'flush cache');
      assert.equal(await panel.locator('.line-direction').textContent(), '→');
      assert.equal(await view.locator('[data-line-end]').count(), 2);
      if (id === target) {
        assert.deepEqual(await panel.locator('.line-endpoints span').allTextContents(), ['Checks','→','Topic 1']);
        const info = await panel.evaluate(el => ({
          words:getComputedStyle(el.querySelector('.line-words')).fontSize,
          names:getComputedStyle(el.querySelector('.line-endpoints')).fontSize,
          fits:el.scrollWidth <= el.clientWidth+1 && el.getBoundingClientRect().right <= innerWidth,
        }));
        assert.deepEqual(info, {words:'18px',names:'16px',fits:true});
        await zoom.tap();
        assert.equal(await zoom.textContent(),'Back to diagram');
        const focused = await view.evaluate(el => {
          const b=el.getBoundingClientRect();
          const text=el.querySelector('[data-label][data-highlighted] text');
          const complete=[...el.querySelectorAll('[data-highlighted],[data-line-end]')].every(item=>{
            const r=item.getBoundingClientRect();
            return r.left>=b.left && r.top>=b.top && r.right<=b.right && r.bottom<=b.bottom;
          });
          return {complete, px:parseFloat(getComputedStyle(text).fontSize)*text.getScreenCTM().a};
        });
        assert(focused.complete && focused.px>=12);
        const exported=await view.evaluate(async el => {
          const {standaloneSvg}=await import('./svg-download.js');
          const svg=el.querySelector('svg');
          const download=new DOMParser().parseFromString(standaloneSvg(svg),'image/svg+xml').documentElement;
          return download.getAttribute('viewBox')===svg.dataset.nativeViewBox &&
            !download.querySelector('[data-line-end],[data-highlighted],[data-screen-type],text[transform]') &&
            svg.querySelectorAll('[data-screen-type]').length>0;
        });
        assert(exported,'the downloaded drawing retains the native frame and type');
        await zoom.tap();
        assert.deepEqual(await camera(),overview);
      }
      await panel.locator('.line-close').tap();
      assert.equal(await panel.isVisible(),false);
    }
    await view.focus();
    await page.keyboard.press('Shift+ArrowRight');
    assert.equal(await active.count(),1);
    await page.keyboard.press('Enter');
    assert.equal(await zoom.textContent(),'Back to diagram');
    await page.keyboard.press('Escape');
    assert.equal(await active.count(),0);
    assert.deepEqual(await camera(),overview);
    await caption(target).click();
    await view.locator('[data-node]').first().hover();
    assert.equal(await active.getAttribute('data-edge'),target);
    await fit.click();
    assert.equal(await panel.isVisible(),false);
    assert.equal(await page.locator('#source').inputValue(),source);
    // A phone can rotate while the camera follows a line. Keep its
    // endpoints on screen, then return to Fit in the new rectangle.
    await caption(target).tap();
    await zoom.tap();
    assert.equal(await zoom.textContent(),'Back to diagram');
    await page.addStyleTag({content:'#canvas[data-responsive]{height:278px}'});
    await page.waitForFunction(() => {
      const el = document.querySelector('#canvas'), box = el.getBoundingClientRect();
      const ink = [...el.querySelectorAll('[data-highlighted],[data-line-end]')];
      return box.height <= 280 && ink.length >= 3 && ink.every(item => {
        const r = item.getBoundingClientRect();
        return r.left>=box.left+8 && r.top>=box.top+8 && r.right<=box.right-8 && r.bottom<=box.bottom-8;
      });
    });
    assert.equal(await active.getAttribute('data-edge'),target);
    await zoom.tap();
    assert(await view.evaluate(el => el.scrollHeight<=el.clientHeight+1 && el.scrollWidth<=el.clientWidth+1));
    await panel.locator('.line-close').tap();
    // At 55% zoom the bottom five captions were cut off. The amount
    // recovered depends on glyph widths. Exercise the real system font
    // and a repeatable face from the pinned documentation dependency.
    const dense = fs.readFileSync(path.join(__dirname, '../tests/fixtures/viewport/readable-opening.diagram'), 'utf8');
    const inter = fs.readFileSync(path.join(path.dirname(require.resolve('vitepress/package.json')),
      'dist/client/theme-default/fonts/inter-roman-latin.woff2')).toString('base64');
    const measureFrame = () => view.evaluate(el => {
      const svg = el.querySelector('svg'), r = el.getBoundingClientRect();
      const clipped = [...svg.querySelectorAll('text')].filter(t => {
        const b = t.getBoundingClientRect();
        return b.left < r.left || b.right > r.right || b.top < r.top || b.bottom > r.bottom;
      }).map(t => t.closest('[data-label]')?.dataset.label ?? t.closest('[data-node]')?.dataset.node);
      return {clipped, scale:svg.getScreenCTM().a, width:el.scrollWidth - el.clientWidth,
        height:el.scrollHeight - el.clientHeight};
    });
    for (const font of [null, inter]) {
      await page.route('**/examples/reader-dense.diagram', async route => {
        // Set the frame and load the face before the first layout.
        await page.addStyleTag({content:'#canvas[data-responsive]{width:378px;height:658px;max-height:none}'});
        if (font) await page.evaluate(async data => {
          const face = new FontFace('Inter', 'url(data:font/woff2;base64,' + data + ')', {weight:'100 900'});
          document.fonts.add(await face.load());
        }, font);
        await route.fulfill({contentType:'text/plain', body:dense});
      }, {times:1});
      await page.goto(url + '?example=reader-dense');
      await caption('hub->dest9').waitFor();
      await page.waitForFunction(() => document.querySelector('#canvas [data-screen-type]'));
      const opening = await measureFrame();
      assert(await sizes() >= 9, 'preserve the opening type size');
      assert(opening.scale < .55 && opening.width + opening.height < 80, JSON.stringify(opening));
      // Wider system fonts can require panning to the final branch.
      // With Inter every caption and title must fit on opening.
      const lastBranch = font ? [] : ['dest9', 'hub->dest9'];
      assert(opening.clipped.every(id => lastBranch.includes(id)), JSON.stringify(opening));
      await fit.tap();
      const fitted = await measureFrame();
      assert(fitted.width <= 1 && fitted.height <= 1, JSON.stringify(fitted));
      assert.deepEqual(fitted.clipped, []);
      assert.equal(await page.locator('#source').inputValue(),dense);
    }
    // Node names are not identifiers. Keep duplicate names distinct
    // even when they contain punctuation or non-Latin characters.
    const links = [
      'first: "東京 & Office"', 'second: "東京 & Office"', 'third: Index',
      'first <-> second: "send & receive"', 'second -- third: "shared path"',
    ].join('\n');
    await page.route('**/examples/reader-links.diagram', route =>
      route.fulfill({contentType:'text/plain', body:links}));
    await page.goto(url + '?example=reader-links');
    const pair = view.locator('path.edge[data-direction="↔"]');
    await pair.waitFor({state: 'attached'});
    const live = page.locator('.diagram-caption-reader');
    await caption(await pair.getAttribute('data-edge')).tap();
    assert.deepEqual(await panel.locator('.line-endpoints span').allTextContents(),
      ['東京 & Office (first)', '↔', '東京 & Office (second)']);
    assert.equal(await panel.locator('.line-words').textContent(), 'send & receive');
    assert.match(await live.textContent(), /first\) exchanges with 東京 & Office \(second\).*send & receive/);
    const plain = view.locator('path.edge[data-direction="—"]');
    await caption(await plain.getAttribute('data-edge')).tap();
    assert.equal(await panel.locator('.line-direction').textContent(),'—');
    assert.match(await live.textContent(), /second\) connects to Index.*shared path/);
    await panel.locator('.line-close').tap();
    assert.equal(await live.textContent(),'');
    // A short editor window can put native lettering below 4 px in
    // Fit. A small opening shift can recover the last word, provided
    // the leftmost mark keeps its clearance.
    const offsets = await page.evaluate(async () => {
      const {DiagramViewport} = await import('./diagram-viewport.js');
      function sample(start) {
        const fixture = document.createElement('section');
        fixture.innerHTML = `<div style="width:300px;height:200px;border:0;padding:0!important;scrollbar-width:none">
          <svg viewBox="0 0 1200 400">
            <path data-edge="route" d="M ${start} 200 H 1140" stroke="black"/>
            <text class="connection-label" style="font:14px system-ui" text-anchor="middle"
              x="642" y="180">go</text>
          </svg>
        </div><div hidden></div>`;
        document.body.append(fixture);
        const host = fixture.firstElementChild, controls = fixture.lastElementChild;
        const viewer = new DiagramViewport(host, controls, 'Opening', () => true);
        viewer.observer.disconnect();
        try {
          viewer.attach(host.querySelector('svg'));
          const rect = host.getBoundingClientRect();
          const word = host.querySelector('text'), mark = host.querySelector('path');
          const initial = {shift:host.scrollLeft, px:14 * word.getScreenCTM().a,
            left:mark.getBoundingClientRect().left - rect.left,
            right:rect.right - word.getBoundingClientRect().right};
          controls.querySelector('[aria-label="Fit diagram"]').click();
          return {...initial, fitPx:14 * word.getScreenCTM().a, fitX:host.scrollLeft};
        } finally {
          clearTimeout(viewer.timer);
          fixture.remove();
        }
      }
      return [sample(60), sample(15)];
    });
    assert(offsets.every(p => p.fitPx > 4 && p.fitX === 0 && p.px >= 9), JSON.stringify(offsets));
    const [room, tight] = offsets;
    assert(room.shift > 0 && room.shift <= 16 && room.left >= 6 && room.right >= 6, JSON.stringify(room));
    assert(tight.shift === 0 && tight.left >= 6 && tight.right < 0, JSON.stringify(tight));
    // A browser can report the full parent text box for every tspan.
    // The last line of a long caption must still clear the anchor.
    const distances = await page.evaluate(async () => {
      const {fitType,resetType} = await import('./screen-fit.js');
      const fixture = document.createElement('div');
      fixture.innerHTML = `<svg viewBox="0 0 800 500" width="360" height="225">
        <g data-label="a">
          <path class="label-stem" d="M 400 235 L 400 232" stroke="black"/>
          <text class="connection-label" style="font-size:16px" text-anchor="middle"
           x="400" y="200" dominant-baseline="central"><tspan x="400" dy="-18">end customer</tspan>
           <tspan x="400" dy="18">authorisation</tspan>
           <tspan x="400" dy="18">required</tspan></text>
        </g>
      </svg>`;
      document.body.append(fixture);
      try {
        const svg = fixture.querySelector('svg'), text = svg.querySelector('text');
        const stem = svg.querySelector('path');
        const measure = () => {
          resetType(svg);
          fitType(svg, .45, [0,0,800,500]);
          return {grew: text.hasAttribute('data-screen-type'),
            gap: stem.getBoundingClientRect().top - text.getBoundingClientRect().bottom};
        };
        const normal = measure();
        for (const span of text.children) span.getBBox = () => text.getBBox();
        return [normal, measure()];
      } finally {
        fixture.remove();
      }
    });
    assert(distances.every(v => v.grew), 'use the room above the anchor');
    assert(Math.abs(distances[0].gap - distances[1].gap) < .1, JSON.stringify(distances));
    // Put a second shaft just to the left of the enlarged caption.
    // Give the word room to move away while its stem stays on the line.
    const clearance = await page.evaluate(async () => {
      const {fitType, resetType} = await import('./screen-fit.js');
      const fixture = document.createElement('div');
      fixture.innerHTML = `<svg viewBox="0 0 800 500" width="360" height="225">
        <path class="edge" data-edge="own" d="M 160 180 L 640 180" stroke="black"/>
        <g data-label="own">
          <path class="label-stem" d="M 400 180 L 400 184" stroke="black"/>
          <text class="connection-label" style="font-size:16px" text-anchor="middle"
            x="400" y="200" dominant-baseline="central">запрос</text>
        </g>
      </svg>`;
      document.body.append(fixture);
      try {
        const svg = fixture.firstElementChild, text = svg.querySelector('text');
        const stem = svg.querySelector('.label-stem');
        const zoom = svg.getScreenCTM().a;
        const measure = () => {
          resetType(svg);
          fitType(svg, zoom, [0,0,800,500]);
          const r = text.getBoundingClientRect();
          return {px: text.getScreenCTM().a * 16, left:r.left, gap:r.top-stem.getBoundingClientRect().bottom};
        };
        const first = measure();
        const x = (first.left - svg.getBoundingClientRect().left - 1.9) / zoom;
        const other = svg.querySelector('.edge').cloneNode(false);
        other.dataset.edge = 'other';
        other.setAttribute('d', `M ${x} 184 L ${x} 250`);
        svg.prepend(other);
        const next = measure();
        return {first, next, side: next.left-other.getBoundingClientRect().left};
      } finally {
        fixture.remove();
      }
    });
    assert(clearance.next.px >= 9 && Math.abs(clearance.first.px-clearance.next.px) < .01,
      JSON.stringify(clearance));
    assert(clearance.side > clearance.next.gap + .25, JSON.stringify(clearance));
    // A temporary trace beside a second label used to change its text
    // scale on the next Fit. Measure once with each "put" path selected.
    const mesh = fs.readFileSync(path.join(__dirname, '../tests/fixtures/viewport/highlight.diagram'), 'utf8');
    const samples = await view.evaluate(async (host,source) => {
      const {screenFit, fitType, resetType} = await import('./screen-fit.js');
      const {render_svg_with_options} = await import('./pkg/smarter_diagrams.js');
      const viewport = {width:360,height:640};
      const wrapper = host.cloneNode(false);
      wrapper.removeAttribute('id');
      wrapper.innerHTML = render_svg_with_options(source,JSON.stringify({viewport}));
      document.body.append(wrapper);
      try {
        const svg = wrapper.querySelector('svg');
        const {bounds,zoom} = screenFit(svg.getAttribute('viewBox').split(/\s+/).map(Number),viewport);
        svg.setAttribute('viewBox',bounds.join(' '));
        svg.style.width = bounds[2]*zoom+'px';
        svg.style.height = bounds[3]*zoom+'px';
        return [null,...svg.querySelectorAll('path.edge[data-caption="put"]')].map(path => {
          resetType(svg);
          path?.setAttribute('data-highlighted','');
          fitType(svg,zoom,bounds);
          path?.removeAttribute('data-highlighted');
          return [...svg.querySelectorAll('text')].map(t => t.getAttribute('transform'));
        });
      } finally {
        wrapper.remove();
      }
    },mesh);
    assert.equal(samples.length,3);
    assert(samples[0].some(Boolean));
    for (const trial of samples.slice(1)) assert.deepEqual(trial,samples[0]);
    // An automatic opening shift belongs to its current frame. Reusing
    // it as a manual pan on resize used to cut "handoff" at the left.
    const expandSource = fs.readFileSync(path.join(__dirname, '../tests/fixtures/viewport/expand.diagram'),'utf8');
    await page.route('**/examples/reader-expand.diagram', route =>
      route.fulfill({contentType:'text/plain', body:expandSource}));
    await page.setViewportSize({width:360,height:640});
    await page.goto(url + '?example=reader-expand');
    await caption('n2->n6').waitFor();
    const expand = page.locator('#expand-diagram');
    const move = page.getByRole('button', {name:'Move nodes'});
    const waitForFrame = () => page.evaluate(() => new Promise(done =>
      requestAnimationFrame(() => requestAnimationFrame(() => done(true)))));
    const toggle = async () => {
      await expand.tap();
      await waitForFrame();
    };
    const leftGap = () => caption('n2->n6').evaluate(t =>
      t.getBoundingClientRect().left - t.closest('#canvas').getBoundingClientRect().left);
    const mounted = await view.locator('svg').elementHandle();
    await waitForFrame();
    const original = await camera();
    assert(await leftGap() >= 6);
    await toggle();
    assert.equal(await expand.innerText(),'Back to editor');
    assert(await leftGap() >= 6);
    assert(await sizes() >= 9);
    assert(await view.evaluate(el => el.clientWidth === innerWidth && el.clientHeight > 550));
    await toggle();
    assert.deepEqual(await camera(),original);
    await move.tap();
    await toggle();
    assert(!await move.isVisible());
    assert(!await view.evaluate(el => el.classList.contains('touch-edit')));
    await view.focus();
    await page.keyboard.press('Shift+ArrowRight');
    assert.equal(await active.count(),1);
    const pinned = await active.getAttribute('data-edge');
    await toggle();
    assert.equal(await active.getAttribute('data-edge'),pinned);
    await toggle();
    assert.equal(await active.getAttribute('data-edge'),pinned);
    assert.equal(await view.locator('[data-line-end]').count(),2);
    await page.keyboard.press('Escape');
    assert.equal(await active.count(),0);
    assert.equal(await expand.innerText(),'Back to editor');
    await page.keyboard.press('Escape');
    assert.equal(await expand.innerText(),'Expand');
    assert.equal(await move.getAttribute('aria-pressed'),'true');
    assert(await view.evaluate(el => el.classList.contains('touch-edit')));
    await move.tap();
    await page.getByRole('button',{name:'Zoom in'}).tap();
    const manual = await camera();
    await toggle();
    for (const size of [{width:844,height:390},{width:320,height:640}]) {
      await page.setViewportSize(size);
      await waitForFrame();
      assert(await expand.isVisible());
      assert.equal((await camera())[0],manual[0]);
      assert(await expand.evaluate(b => b.offsetWidth>=44 && b.offsetHeight>=44 &&
        document.documentElement.scrollWidth<=innerWidth));
    }
    await toggle();
    assert(await expand.evaluate(b => b.offsetHeight===44 && document.documentElement.scrollWidth<=innerWidth));
    assert.equal((await camera())[0],manual[0]);
    assert(await mounted.evaluate(svg => svg.isConnected),'temporary camera changes preserve the drawing');
    assert.equal(await page.locator('#source').inputValue(),expandSource);
    // A tall expanded canvas can leave the entire line reader below
    // the screen. Keep the selected words and a way to reach it in view.
    await toggle();
    await page.setViewportSize({width:640,height:360});
    await waitForFrame();
    const canvasSize = () => view.evaluate(el => [el.clientWidth,el.clientHeight]);
    const sizeBeforeSelection = await canvasSize();
    await view.focus();
    await page.keyboard.press('Shift+ArrowRight');
    await waitForFrame();
    assert(await panel.evaluate(el => el.getBoundingClientRect().top >= innerHeight));
    const details = page.getByRole('button',{name:/Line details/});
    assert(await details.isVisible(), 'expanded view offers a shortcut to offscreen line details');
    assert(await details.evaluate(el => el.offsetHeight >= 24 && el.getBoundingClientRect().bottom <= innerHeight));
    assert((await details.innerText()).includes(await panel.locator('.line-words').innerText()));
    const cameraBeforeDetails = await camera();
    await details.tap();
    await waitForFrame();
    assert(await panel.evaluate(el => el.getBoundingClientRect().bottom <= innerHeight && el.contains(document.activeElement)));
    assert.deepEqual(await canvasSize(),sizeBeforeSelection);
    assert.deepEqual(await camera(),cameraBeforeDetails);
    const completeLine = () => view.evaluate(el => {
      const marks = [...el.querySelectorAll('[data-highlighted], [data-line-end]')];
      return marks.length > 0 && marks.every(mark => {
        const r = mark.getBoundingClientRect();
        return r.top >= 0 && r.bottom <= innerHeight && r.left >= 0 && r.right <= innerWidth;
      });
    });
    if (await zoom.isVisible()) {
      await zoom.tap();
      await waitForFrame();
      assert(await completeLine(), 'framing a connection accounts for page scroll in the expanded editor');
    }
    await page.keyboard.press('Escape');
    assert(!await details.isVisible());
    assert.equal(await expand.innerText(),'Back to editor');

    // "accept" is already large enough at Fit. Reaching the reader
    // scrolls the API diamond partly off screen. Offer a way back
    // without losing the selection or changing the diagram camera.
    const shortSource = fs.readFileSync(path.join(__dirname, '../tests/fixtures/viewport/line-details.diagram'),'utf8');
    await page.route('**/examples/line-details.diagram', route =>
      route.fulfill({contentType:'text/plain', body:shortSource}));
    await page.setViewportSize({width:360,height:640});
    await page.goto(url + '?example=line-details');
    const accept = caption('n5->n3');
    await accept.waitFor();
    await toggle();
    await page.getByRole('button',{name:'Fit diagram'}).tap();
    await waitForFrame();
    const shortFit = await camera();
    await accept.tap();
    assert(await completeLine());
    assert(await accept.evaluate(t => {
      const style = getComputedStyle(t);
      return style.textDecorationLine === 'none' && style.stroke === style.fill;
    }), 'a pinned caption thickens the letters without adding a line under them');
    await details.tap();
    assert(!await completeLine());
    assert.equal(await zoom.innerText(),'Show whole line');
    await zoom.tap();
    await waitForFrame();
    assert(await completeLine());
    assert.equal(await view.locator('[data-line-end]').count(),2);
    assert.deepEqual(await camera(),shortFit);
    await page.keyboard.press('Escape');
    assert(!await details.isVisible());
    assert.deepEqual(errors,[]);
    console.log('Touch, keyboard and pointer selection, line zoom, Expand, Fit and clean SVG export passed.');
  } finally {
    await page.close();
  }
};
