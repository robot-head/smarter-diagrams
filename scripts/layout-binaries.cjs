// Build the renderer and the geometry probe together. Use Cargo's artifact
// paths so target-dir overrides and target triples work for every audit.
const path = require('node:path');
const {spawnSync} = require('node:child_process');

module.exports = function buildAuditBinaries() {
  const built = spawnSync('cargo', [
    'build', '--locked', '--all-features', '--bin', 'smarter-diagrams',
    '--example', 'layout-audit', '--message-format=json-render-diagnostics',
  ], {
    cwd: path.resolve(__dirname, '..'),
    encoding: 'utf8',
    timeout: 600000,
    maxBuffer: 16 * 1024 * 1024,
  });
  if (built.status !== 0) throw Error(built.stderr || built.error?.message || 'Audit build failed');
  const artifacts = built.stdout.trim().split('\n').map(line => JSON.parse(line))
    .filter(event => event.reason === 'compiler-artifact' && event.executable);
  const executable = name => {
    const file = artifacts.find(event => event.target.name === name)?.executable;
    if (!file) throw Error('Cargo did not report the executable for ' + name);
    return file;
  };
  return {binary: executable('smarter-diagrams'), probe: executable('layout-audit')};
};
