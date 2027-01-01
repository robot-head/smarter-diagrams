// A recent executable can be stale or lack a required feature. Ask Cargo
// for the current artifacts, including any target directory or triple.
const path = require('node:path');
const {spawnSync} = require('node:child_process');

function build(example) {
  const built = spawnSync('cargo', [
    'build', '--locked', '--all-features', '--bin', 'smarter-diagrams',
    ...(example ? ['--example', example] : []), '--message-format=json-render-diagnostics',
  ], {
    cwd: path.resolve(__dirname, '..'),
    encoding: 'utf8',
    timeout: 600000,
    maxBuffer: 16 * 1024 * 1024,
  });
  if (built.status !== 0) throw Error(built.stderr || built.error?.message || 'CLI build failed');
  const artifacts = built.stdout.trim().split('\n').map(line => JSON.parse(line))
    .filter(event => event.reason === 'compiler-artifact' && event.executable);
  const executable = name => {
    const file = artifacts.find(event => event.target.name === name)?.executable;
    if (!file) throw Error('Cargo did not report the executable for ' + name);
    return file;
  };
  return {binary: executable('smarter-diagrams'), probe: example && executable(example)};
}

function integrationBinary() {
  return process.env.SMARTER_DIAGRAMS_BIN || build().binary;
}

module.exports = {build, integrationBinary};
