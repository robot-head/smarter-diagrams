// Keep the PRNG local, so reproducing a diagram only needs its seed.
// Generate the input first. Measurements and visual judgements stay separate.
const concepts = {
  tree: 'An uneven hierarchy',
  merge: 'The reverse of a branching hierarchy',
  split: 'Dispatch and collect, with mixed caption lengths',
  forest: 'Independent short pipelines and disconnected nodes',
  cycle: 'A directed cycle with a return to the first node',
  dag: 'A forward pipeline with shortcuts',
  scoped: 'Three owned pipelines with feedback and cross-scope traffic',
  fans: 'A single source reaching many destinations',
  spider: 'Multiple producers and consumers at one central hub',
  loop: 'A cycle with local retry loops',
  parallel: 'A pipeline with repeated sends between neighbors',
  state: 'Forward and backward transitions across a cycle',
  pyramid: 'A complete four-level hierarchy',
  ingest: 'Collection, transformation and redistribution',
  join: 'Two split/join stages sharing a transfer node',
  grid: 'A directed rectangular grid with right and down edges',
  solo: 'Independent nodes',
  mixer: 'A connected graph with extra arbitrary transitions',
};
const nodes = ['Browser', 'Gateway', 'Auth', 'Checkout', 'Ledger', 'API', 'Worker', 'Cache',
  'Events', 'Billing', 'Search', 'Policy', 'Reports', 'Index', 'Audit'];
const captions = ['audit', 'check', 'read', 'write', 'events', 'input', 'accept', 'notify',
  'retry', 'apply', '', '', '', 'validate access', 'update metadata', 'handoff'];
const shapes = ['rect', 'rect', 'queue', 'database', 'rect', 'rect', 'cache', 'rect', 'rect', 'diamond'];
const plain = new Set(['grid', 'pyramid', 'ingest', 'fans', 'scoped', 'solo', 'join']);

function generate(seed) {
  let state = seed;
  const index = n => {
    state ^= state << 13;
    state ^= state >>> 17;
    state ^= state << 5;
    return Math.floor(n * ((state >>> 0) / 4294967296));
  };
  const pick = values => values[index(values.length)];
  const tag = seed.toString(16);
  return Object.entries(concepts).map(([family, description]) => {
    const randomSize = 7 + index(7);
    const n = family === 'loop' ? 4 + index(4) :
      ({join: 10, grid: 12, pyramid: 15, scoped: 10, ingest: 11}[family] ?? randomSize);
    const lines = Array.from({length: n}, (_, i) => {
      const shape = pick(shapes);
      const suffix = plain.has(family) || shape === 'rect' ? '' : ' [shape: ' + shape + ']';
      return `n${i}: ${nodes[i]}${suffix}`;
    });
    const edges = [], seen = new Set();
    const edge = (a, b, text = pick(captions)) => {
      const pair = `n${a} -> n${b}`;
      if (family !== 'parallel' && seen.has(pair)) return;
      seen.add(pair);
      edges.push(pair + (text ? ': ' + text : ''));
    };
    switch (family) {
      case 'scoped': {
        const group = (name, start, verb) =>
          `${name} { ${lines.slice(start, start + 3).join('; ')}; n${start} -> n${start+1} -> n${start+2}: ${verb} }`;
        lines.splice(1, n-1, group('west: Ingress', 1, 'pass'), group('east: Storage', 4, 'call'),
          group('out: Delivery', 7, 'send'), 'n0 -> west.n1: start', 'west.n3 -> east.n4: fetch',
          `west.n${1+index(3)} -> out.n${7+index(3)}: trigger`,
          `east.n${4+index(3)} -> out.n${7+index(3)}: result`, 'out.n9 -> west.n2: retry');
        break;
      }
      case 'tree':
      case 'merge':
      case 'pyramid':
        for (let i = 1; i < n; i++) {
          if (family === 'merge') edge(i, index(i));
          else if (family === 'tree') edge(index(i), i);
          else edge((i-1) >> 1, i, '');
        }
        break;
      case 'split':
        for (let i = 1; i < n-1; i++) { edge(0, i); edge(i, n-1); }
        break;
      case 'forest':
        for (let i = 1; i < n-1; i++) if (i % 3) edge(i-1, i);
        break;
      case 'cycle':
      case 'dag':
      case 'state':
      case 'loop':
      case 'parallel':
        for (let i = 1; i < n; i++) edge(i-1, i);
        if (['cycle', 'loop', 'state'].includes(family)) edge(n-1, 0, 'retry');
        if (family === 'loop') for (let i = 0; i < n; i++) if (index(2) === 0) edge(i, i, 'poll');
        if (family === 'dag' || family === 'state') {
          for (let i = 0; i < n/2; i++) {
            const a = index(n-2), b = a + 2 + index(n-a-2);
            if (family === 'state' && index(100) >= 45) edge(b, a);
            else edge(a, b);
          }
        }
        if (family === 'parallel') {
          for (let i = 0; i < n/2; i++) { const a = index(n-1); edge(a, a+1); }
        }
        break;
      case 'fans':
      case 'spider':
        for (let i = 1; i < n; i++) {
          if (family === 'fans' || index(100) < 45) edge(0, i);
          else edge(i, 0);
        }
        break;
      case 'ingest':
        for (let i = 0; i < 4; i++) edge(i, 4);
        edge(4, 5, 'parse'); edge(5, 6, 'index');
        for (let i = 7; i < n; i++) edge(6, i);
        break;
      case 'join':
        edge(0, 1, 'login'); edge(1, 2, 'auth'); edge(1, 3, 'info');
        edge(2, 4); edge(3, 4); edge(4, 5); edge(4, 6); edge(4, 7);
        edge(5, 8); edge(6, 8); edge(7, 8); edge(8, 9);
        break;
      case 'grid':
        for (let i = 0; i < n; i++) {
          if (i % 4 < 3) edge(i, i+1, '');
          if (i+4 < n) edge(i, i+4, '');
        }
        break;
      case 'mixer':
        for (let i = 1; i < n; i++) edge(index(i), i);
        for (let i = 0; i < n * 0.7; i++) edge(index(n), index(n));
        break;
      case 'solo':
        break;
    }
    return {id: tag + '-' + family, concept: description + ' · seed 0x' + tag,
      source: lines.concat(edges).join('\n') + '\n'};
  });
}

// The visual audit used two batches of this generator and eight new seeds
// from the exploration grammar. Retain the order and all repeated inputs.
const batches = {
  initial: [
    0x93bacd15, 0x5c134da6, 0x28098c74, 0x1e67e67d, 0xd1d91f02, 0x07d893bd,
    0x19be0cdb, 0x1006d2a6, 0x559daa73, 0xea77f423, 0x1d47b158, 0x99c79dd8,
    0x1d8d8a7a, 0xfcd657a0, 0x99d1a5c5, 0xd8e3fa75, 0x7b49826a, 0x551de03c,
    0x3986a15a, 0x63e84d1f, 0xfca6647c, 0x3b303233, 0x94a637b9, 0x5d96c045,
    0x7cf9a4cd, 0x763bb16a, 0x24699ebb, 0x5521f303, 0x1b0b71e1, 0xc405ae4c,
    0x8d238769, 0xc127dcea, 0x60399db2, 0x1c1a65ea, 0x8ab4ffe5, 0xea8fa3cb,
  ],
  fresh: [
    0xf9a61041, 0x0588e4fb, 0xf5185d4f, 0x3c7d0c84, 0x4790d23e, 0x03ed3e96,
    0xff392d79, 0x2ced0093, 0x3f23eef7, 0xa70d7d2a, 0xbd84449f, 0x38383995,
    0x524d644e, 0xb617f560, 0x0650ebdd, 0x15b39110,
  ],
  exploration: [
    0x145f81bd, 0x10255470, 0x5b939bfe, 0xf87863e8, 0x89b1bd9d, 0x3dc1c9de,
    0xa90ab385, 0x9cb86f33,
  ],
};
module.exports = ({seeds, reviewSet = false} = {}) => {
  if (reviewSet && seeds) throw Error('Choose either --review-set or --seeds');
  const selected = reviewSet ? [...batches.initial, ...batches.fresh]
    : seeds ?? [0x93bacd15, 0x28098c74, 0x1e67e67d];
  const cases = selected.flatMap(generate);
  const tags = selected.map(s => '0x' + s.toString(16));
  if (reviewSet) {
    const explore = require('./layout-exploration-cases.cjs')({seeds:batches.exploration});
    // Exclude hand-authored examples from the seeded run.
    const prefixes = new Set(explore.seeds.map(tag => tag.slice(2)));
    cases.push(...explore.cases.filter(c => prefixes.has(c.id.split('-')[0])));
    tags.push(...explore.seeds);
  }
  return {seeds: tags, cases};
};
