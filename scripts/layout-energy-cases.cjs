// Fixed inputs for comparing optional search with the initial layout.
// Keep the order of the random choices stable so the sources can be replayed.
const samples = require('./layout-sample-cases.cjs');

const stress = [
  0x183f8cbd, 0x1909abf4, 0x1dd2b129, 0x4b2fa5ad, 0x4b5b9c34, 0x613b18ce,
  0x71cc66c8, 0x85e66c00, 0x861d418e, 0x93871ef0, 0x9fde3aea, 0xa4216544,
  0xa596453a, 0xb1b8f648, 0x0bc62418, 0xbdae19a3, 0xc4ed054a, 0xd0aa4495,
  0xd5607faf, 0xd57c1210, 0xd5b519ae, 0xe6ca70b6, 0xeb9b6ab3, 0xff61d03c,
];
const fresh = [
  0xc4788dfd, 0x95f2184e, 0xf07ed4da, 0xa82438a2, 0x13290f11, 0x284994f5, 0x21430fad, 0x88e10aec,
];
const dense = new Set(['dag', 'fans', 'loop', 'mixer', 'parallel', 'scoped', 'split', 'state']);

// Independent of the sample generator. Vary silhouettes and text widths,
// permute the declarations in one third of cases and retain repeated labels.
function workflows(seed) {
  const families = ['flow', 'ring', 'wheel', 'bypass', 'fork', 'mesh',
    'tree', 'tier', 'ladder', 'islands', 'crosslink', 'nested'];
  const names = ['Receiver', 'Schedule work', 'Issue token', 'Review', 'Local storage',
    'Open case', 'Check limits', 'Workers', 'Cold archive', 'Build index', 'Queue',
    'Send receipt', 'Report'];
  const captions = ['', '', '', 'on success', 'new item', 'notify', 'allow',
    'accept', 'put', 'retrieve', 'needs review', 'on failure'];
  const shapes = ['rect', 'rect', 'rect', 'queue', 'diamond', 'cache', 'database'];
  let state = seed;
  const next = () => {
    state = (Math.imul(1664525, state) + 1013904223) >>> 0;
    return state / 2 ** 32;
  };
  const index = n => Math.floor(next() * n);
  const pick = a => a[index(a.length)];
  const cases = [];
  for (let iteration = 0; iteration < 12; iteration++) {
    for (const family of families) {
      let n = 7 + index(7);
      if (family === 'ladder') n = 8 + 2 * index(3);
      if (family === 'wheel') n = 6 + index(6);
      if (family === 'fork') n = 3 * (2 + index(3)) + 1;
      const nodes = Array.from({length: n}, (_, i) => `u${i}: ${names[i]} [shape: ${pick(shapes)}]`);
      const edges = new Map();
      function add(a, b, caption) {
        const pair = `u${a} -> u${b}`;
        if (edges.has(pair)) return;
        caption ??= pick(captions);
        edges.set(pair, pair + (caption ? ': ' + caption : ''));
      }
      function chain(start, end) {
        for (let i = start + 1; i < end; i++) add(i - 1, i);
      }
      switch (family) {
        case 'flow':
        case 'bypass': {
          chain(0, n);
          const back = family === 'flow';
          for (let i = 0; i < (back ? 4 : 5); i++) {
            const a = index(n - 3), b = a + 2 + index(n - 2 - a);
            if (back) add(b, a, pick(['retry', 'undo', 'failed']));
            else add(a, b, pick(['skip', 'jump', 'on failure']));
          }
          break;
        }
        case 'nested':
          chain(0, n);
          for (let i = 0; i < Math.floor((n - 1) / 2); i++) {
            add(i, n - 1 - i, pick(['resume', 'follow up', 'replay']));
          }
          break;
        case 'ring':
          chain(0, n);
          add(n - 1, 0, 'repeat');
          for (let i = 0; i < 3; i++) add(index(n), index(n));
          break;
        case 'wheel':
          chain(1, n);
          add(n - 1, 1, 'next');
          for (let i = 1; i < n; i++) add(0, i, pick(['alert', 'send', '']));
          break;
        case 'fork':
          for (let i = 0; i < n - 1; i += 3) {
            add(i, i + 1, 'yes');
            add(i, i + 2, 'no');
            add(i + 1, i + 3);
            add(i + 2, i + 3);
          }
          break;
        case 'mesh': {
          const sources = 2 + index(3);
          for (let i = 0; i < sources; i++) {
            for (let j = sources; j < n; j++) {
              if (i === (j - sources) % sources || j === sources || next() < 0.5) add(i, j);
            }
          }
          break;
        }
        case 'tree':
        case 'crosslink':
          for (let i = 1; i < n; i++) add(index(i), i);
          if (family === 'crosslink') {
            for (let i = 0; i < n * 0.65; i++) add(index(n), index(n));
          }
          break;
        case 'tier':
          for (let i = 1; i < 4; i++) {
            add(0, i);
            add(i, i + 3);
          }
          for (let i = 4; i < n - 1; i++) {
            add(1 + index(3), i);
            add(i, n - 1);
          }
          break;
        case 'ladder':
          chain(0, n / 2);
          chain(n / 2, n);
          for (let i = 0; i < n / 2; i++) add(i, i + n / 2);
          break;
        case 'islands':
          chain(0, 3);
          chain(3, n - 2);
          add(n - 3, 3, 'retry');
          if (iteration % 2) add(n - 2, n - 1);
          break;
      }
      if (iteration % 3 === 1) {
        for (let i = n - 1; i > 0; i--) {
          const j = index(i + 1);
          [nodes[i], nodes[j]] = [nodes[j], nodes[i]];
        }
      }
      const id = [seed.toString(16), family, String(iteration + 1).padStart(2, '0')].join('-');
      cases.push({id, family, batch: 'workflows', source: [...nodes, ...edges.values()].join('\n') + '\n'});
    }
  }
  return cases;
}

module.exports = ({reviewSet, seeds}) => {
  function select(batch, options) {
    return samples(options).cases.map(({id, source}) =>
      ({id, source, family: id.slice(id.indexOf('-') + 1), batch}));
  }
  if (!reviewSet) return select('samples', {seeds: seeds ?? [0x5d96c045, 0x63e84d1f, 0x3986a15a]});
  return [
    ...select('main', {reviewSet: true}),
    ...select('stress', {seeds: stress}).filter(c => dense.has(c.family)),
    ...select('fresh', {seeds: fresh}),
    ...workflows(0x7164abcd),
    ...workflows(0x917dc0de),
  ];
};
module.exports.workflows = workflows;
