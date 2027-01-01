// The review must work as a single HTML document without a static server.
const assert = require('node:assert/strict');
const {execFileSync} = require('node:child_process');
const fs = require('node:fs');
const path = require('node:path');
const {chromium} = require('playwright');
const inputs = require('./layout-energy-cases.cjs')({reviewSet: true});
const root = path.resolve(__dirname, '..');
const out = path.join(root, 'artifacts', 'layout-energy-test');

async function check() {
  assert.equal(new Set(inputs.map(d => d.id)).size, 1624);
  assert.equal(new Set(inputs.map(d => d.source)).size, 1418);
  for (const [id, fixture = id] of [
    ['7164abcd-fork-06', 'paired-forks'],
    ['7164abcd-tier-06', 'adjacent-branches'],
    ['917dc0de-mesh-03', 'mesh-stubs'],
    ['2ced0093-merge'],
    ['15b39110-tree'],
    ['3c7d0c84-parallel'],
    ['4b5b9c34-parallel'],
    ['bd84449f-parallel'],
    ['3f23eef7-parallel'],
    ['7164abcd-tier-07'],
  ]) {
    const source = fs.readFileSync(path.join(root, 'tests', 'fixtures', fixture + '.diagram'), 'utf8');
    assert.equal(inputs.find(d => d.id === id).source, source.replaceAll('\r\n', '\n'));
  }

  execFileSync(process.execPath, [
    path.join(__dirname, 'layout-energy.cjs'), '--seeds', '0x5d96c045', '--output', out,
  ], {cwd: root, stdio: 'inherit'});
  const report = JSON.parse(fs.readFileSync(path.join(out, 'results.json')));
  const id = '5d96c045-dag';
  const {off, on} = report.examples.find(d => d.id === id);
  assert(on.cost < off.cost && on.bends === 0);
  const browser = await chromium.launch(require('./browser-options.cjs')('http://127.0.0.1'));
  try {
    const page = await browser.newPage();
    const errors = [];
    page.on('pageerror', err => errors.push(err.message));
    await page.setContent(fs.readFileSync(path.join(out, 'index.html'), 'utf8'));
    await page.locator('#ready').waitFor();
    await page.locator('#choice').selectOption(id);
    assert.equal(await page.locator('#components tr').count(), Object.keys(on.terms).length);
    assert.equal(await page.locator('#choice option').count(), report.totals.examples);
    assert.match(await page.locator('#delta').innerText(), /less work/);
    await page.locator('.art img').evaluateAll(images => Promise.all(images.map(img => img.decode())));
    await page.locator('#range').selectOption('better');
    assert.equal(await page.locator('#choice option').count(), report.totals.lower);
    await page.setViewportSize({width: 320, height: 740});
    await page.locator('#new .art').click();
    await page.locator('#scale').click();
    assert(await page.locator('#bigView').evaluate(el => el.scrollWidth > el.clientWidth));
    await page.keyboard.press('Escape');
    await page.locator('#dialog').waitFor({state: 'hidden'});
    assert(await page.evaluate(() => document.body.scrollWidth <= innerWidth));
    assert.deepEqual(errors, []);
  } finally {
    await browser.close();
  }
}
check().catch(error => { console.error(error); process.exitCode = 1; });
