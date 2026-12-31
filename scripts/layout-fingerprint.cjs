// Audit generation, confirmation and reviews must agree on every Rust module,
// including implementations below src/ subdirectories.
const fs = require('node:fs');
const path = require('node:path');
const {createHash} = require('node:crypto');

module.exports = function fingerprint() {
  const root = path.resolve(__dirname, '..');
  const hash = createHash('sha256');
  const modules = fs.readdirSync(path.join(root, 'src'), {recursive: true})
    .filter(name => name.endsWith('.rs'))
    .map(name => 'src/' + name.split(path.sep).join('/')).sort();
  for (const file of ['Cargo.toml', 'Cargo.lock', ...modules]) {
    hash.update(file).update(fs.readFileSync(path.join(root, file)));
  }
  return hash.digest('hex');
};
