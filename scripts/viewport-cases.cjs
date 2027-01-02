// Reproduce the 226 sources used to evaluate the viewport solver.
// The fixed exclusion list removes repeats of the earlier review corpus.
const generate = require('./layout-energy-cases.cjs');
const seeds = [
  0xbd5211c0, 0xc8b34930, 0x24726f3b, 0x63e7c9af,
  0x69e0b252, 0x5562967d, 0x151027c5, 0x21aeaa8d,
  0x80288514, 0x4eddd59c, 0xd6e45ad6, 0x497cc506,
  0xd2a118f8, 0x2fc9c8ac, 0x90d13cec, 0xc90124da,
];
function novel({family, id}) {
  if (family === 'scoped') return id === '24726f3b-scoped' || id === '2fc9c8ac-scoped';
  return !['pyramid', 'grid', 'solo'].includes(family);
}
// A second generator exercises different topologies, including shuffled
// declarations, without applying any exclusions from the first cohort.
const cases = process.argv.includes('--workflows')
  ? generate.workflows(0x9700b556)
  : generate({seeds}).filter(novel);
process.stdout.write(JSON.stringify(cases.map(({id, source}) => ({id, source}))) + '\n');
