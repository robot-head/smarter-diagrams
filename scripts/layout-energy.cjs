// Compare complete SVGs from the same binary. The default run is a small
// sample. --review-set replays all batches discussed in docs/audit.md.
const assert = require('node:assert/strict');
const {spawnSync} = require('node:child_process');
const {createHash} = require('node:crypto');
const fs = require('node:fs');
const path = require('node:path');
const {parseArgs} = require('node:util');
const {gzipSync} = require('node:zlib');
const fingerprint = require('./layout-fingerprint.cjs');
const measure = require('./layout-audit-metrics.cjs');
const notes = require('../docs/layout-energy-notes.json');

const {values} = parseArgs({options: {
  'review-set': {type: 'boolean'},
  seeds: {type: 'string'},
  output: {type: 'string', default: 'artifacts/layout-energy'},
}});
const reviewSet = values['review-set'];
const seeds = values.seeds?.split(',').map(Number);
if (seeds && reviewSet) throw Error('Choose either --seeds or --review-set');
if (seeds && (seeds.some(s => !Number.isSafeInteger(s) || s < 1 || s > 0xffffffff)
    || new Set(seeds).size !== seeds.length)) {
  throw Error('--seeds expects distinct, nonzero 32-bit integers separated by commas');
}
const inputs = require('./layout-energy-cases.cjs')({reviewSet, seeds});
assert.equal(new Set(inputs.map(c => c.id)).size, inputs.length, 'Duplicate case IDs');
const hash = fingerprint();
const {probe} = require('./layout-binaries.cjs').build('layout-energy');
const images = new Map();
const cache = new Map();
const cases = [];
const tolerance = 0.01;

function summarize({svg, layout, energy: {total, components}}, id) {
  assert(Number.isFinite(total) && total >= 0, id);
  const sum = Object.values(components).reduce((s, t) => s + t, 0);
  assert(Math.abs(sum - total) < 1e-6, id);
  if (!images.has(svg)) images.set(svg, images.size);
  const {properCrossings, totalBends, wireLength} = measure(layout);
  const [, w, h] = svg.match(/viewBox="[^ ]+ [^ ]+ ([^ ]+) ([^"]+)"/);
  return {
    key: images.get(svg), cost: total, terms: components,
    w: Math.round(w), h: Math.round(h), wire: Math.round(wireLength),
    bends: totalBends, cross: properCrossings,
  };
}

function compare({id, source}) {
  const result = spawnSync(probe, [], {
    input: source, encoding: 'utf8', timeout: 30_000, maxBuffer: 8 * 1024 * 1024,
  });
  if (result.status !== 0) {
    throw Error(`${id} failed\n${source}\n${result.error || result.stderr || result.signal}`);
  }
  const {off, on} = JSON.parse(result.stdout);
  const pairSha256 = createHash('sha256').update(off.svg).update('\0').update(on.svg).digest('hex');
  return {off: summarize(off, id), on: summarize(on, id), pairSha256};
}

const guided = Object.keys(notes);
for (const input of inputs) {
  const {source, id} = input;
  if (!cache.has(source)) cache.set(source, compare(input));
  const {off, on, pairSha256} = cache.get(source);
  const note = notes[id];
  const review = note?.pairSha256 === pairSha256 ? note : undefined;
  if (note && !review) console.warn(`${id} changed. Inspect this pair before reusing the note.`);
  cases.push({...input, off, on, pairSha256, review, saved: off.cost - on.cost});
  if (cases.length % 100 === 0) console.log(`Compared ${cases.length} of ${inputs.length}`);
}
assert.equal(fingerprint(), hash, 'The compiler changed during the comparison');
const rank = c => c.review ? guided.indexOf(c.id) : guided.length;
cases.sort((a, b) => rank(a) - rank(b) || b.saved - a.saved || a.id.localeCompare(b.id, 'en'));
const totals = {
  examples: cases.length,
  distinct: cache.size,
  lower: cases.filter(d => d.saved > tolerance).length,
  higher: cases.filter(d => d.saved < -tolerance).length,
  unchanged: cases.filter(d => Math.abs(d.saved) <= tolerance).length,
};

// The single HTML file works offline. Embed identical drawings just once.
// The JSON sidecar allows a second tool to check the measurements.
const data = {cases, hash, totals, tolerance, images: [...images.keys()]};
const packed = gzipSync(JSON.stringify(data), {level: 9}).toString('base64');
const html = fs.readFileSync(path.join(__dirname, 'layout-energy.html'), 'utf8');
const out = path.resolve(values.output);
fs.mkdirSync(out, {recursive: true});
fs.writeFileSync(path.join(out, 'index.html'), html.replace('<!--payload-->', packed));
const report = {
  engineFingerprint: hash, totals, tolerance,
  examples: cases.map(({off, on, id, batch, pairSha256, saved}) =>
    ({id, batch, pairSha256, saved, off, on})),
};
fs.writeFileSync(path.join(out, 'results.json'), JSON.stringify(report, null, 2) + '\n');
console.log(totals, path.join(out, 'index.html'));
