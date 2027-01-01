// Compile the optional runtime Wasm bundle using scripts/build-wasm.sh runtime.
import init, { WasmSimulation } from './pkg-runtime/smarter_diagrams.js';

let simulation, timer, generation;
let commands = Promise.resolve();

function closeSimulation() {
  clearInterval(timer);
  timer = undefined;
  simulation?.free();
  simulation = undefined;
}

function fail(error) {
  closeSimulation();
  self.postMessage({type: 'error', generation, message: String(error)});
}

function tick() {
  try {
    simulation.tick();
    self.postMessage({type: 'frame', generation, state: JSON.parse(simulation.state())});
  } catch (error) {
    fail(error);
  }
}

async function execute(data) {
  if (data.type === 'open') {
    closeSimulation();
    generation = data.generation;
    await init();
    simulation = new WasmSimulation(data.source);
    for (const edge of data.cuts || []) simulation.sever(edge, true);
    timer = setInterval(tick, 1000 / 60);
    return;
  }
  // Commands can already be in flight when a source edit or failed
  // constructor releases the previous simulation.
  if (!simulation || (data.generation != null && data.generation !== generation)) return;
  if (data.type === 'rate') simulation.set_rate(data.node, data.rate);
  else if (data.type === 'sever') simulation.sever(data.edge, data.severed);
  else if (data.type === 'stop') closeSimulation();
}

self.onmessage = ({data}) => {
  commands = commands.then(() => execute(data)).catch(fail);
};
