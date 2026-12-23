// Runs the emulator away from the page, and keeps firmware and saved phones in IndexedDB. Nothing
// is sent anywhere.

let wasm, zip, running = false, timer = 0;
const seen = [-1, -1];

const output = () => new Uint8Array(wasm.memory.buffer, wasm.output(), wasm.output_length());
const text = () => new TextDecoder().decode(output());
const pass = bytes => {
  const at = wasm.allocate(bytes.length);
  new Uint8Array(wasm.memory.buffer, at, bytes.length).set(bytes);
  return at;
};

const database = new Promise((done, failed) => {
  const request = indexedDB.open('bb5', 1);
  request.onupgradeneeded = () => request.result.createObjectStore('files');
  request.onsuccess = () => done(request.result);
  request.onerror = () => failed(request.error);
});
const stored = async (mode, act) => {
  const transaction = (await database).transaction('files', mode);
  const request = act(transaction.objectStore('files'));
  return new Promise((done, failed) => {
    transaction.oncomplete = () => done(request.result);
    transaction.onerror = transaction.onabort = () => failed(transaction.error);
  });
};
const get = name => stored('readonly', files => files.get(name));
const put = (name, bytes) => stored('readwrite', files => files.put(bytes, name));
const remove = name => stored('readwrite', files => files.delete(name));

function pictures() {
  for (const display of [0, 1]) {
    const now = wasm.picture(display);
    if (now === seen[display]) continue;
    seen[display] = now;
    wasm.draw(display);
    const pixels = output().slice();
    postMessage({ type: 'picture', display, pixels }, [pixels.buffer]);
  }
}

// Where sound goes, once the page has somewhere to play it.
let speaker = null;
function sound() {
  wasm.sound();
  if (!speaker || !wasm.output_length()) return;
  const samples = output().slice();
  speaker.postMessage(samples.buffer, [samples.buffer]);
}

let last = { time: 0, cycles: 0, instructions: 0 };
function speed() {
  const time = performance.now();
  if (time - last.time < 1000) return;
  const [cycles, instructions] = [wasm.cycles(), wasm.instructions()];
  const seconds = (time - last.time) / 1000;
  if (last.time) {
    postMessage({
      type: 'speed',
      real: (cycles - last.cycles) / 96e6 / seconds,
      mips: (instructions - last.instructions) / 1e6 / seconds,
    });
  }
  last = { time, cycles, instructions };
  wasm.trace();
  const lines = text();
  if (lines) postMessage({ type: 'trace', lines });
}

// Timers wait for at least 4 ms, which a phone that is behind cannot spare.
const { port1, port2 } = new MessageChannel();
let turn = 0;
port1.onmessage = ({ data }) => data === turn && step();

let state = 0;
function step() {
  const began = performance.now();
  const now = wasm.run(12);
  if (now !== state) postMessage({ type: 'state', state: now, message: now ? text() : '' });
  state = now;
  pictures();
  sound();
  speed();
  // A crashed phone stays as it is. One that is off waits for its key.
  if (!running || state === 2) return;
  if (performance.now() - began > 11) port2.postMessage(++turn);
  else timer = setTimeout(step, state === 1 ? 50 : 1);
}

function stop() {
  clearTimeout(timer);
  turn++;
}

// Put a phone together, and continue from a saved one or switch it on.
function start(saved) {
  stop();
  running = false;
  if (!wasm.start(pass(zip), zip.length)) throw Error(text());
  const version = text();
  let note = '';
  const loaded = saved ? wasm.load(pass(saved), saved.length) : 0;
  if (loaded === 2) note = `${text()}.`;
  if (saved && !loaded) {
    note = `The saved phone was not used: ${text()}.`;
    saved = null;
    wasm.start(pass(zip), zip.length);
  }
  if (!saved) wasm.switch_on();
  seen.fill(-1);
  last.time = 0;
  running = true;
  state = 0;
  postMessage({ type: 'started', version, continued: !!saved, note });
  step();
}

const actions = {
  async open({ file }) {
    zip = new Uint8Array(file);
    start();
    await put('firmware', zip);
    await remove('phone');
  },
  speaker({ port }) {
    speaker = port;
  },
  key: ({ index, down }) => wasm.key(index, down),
  async save({ quiet }) {
    // Going back to a crashed phone would be no use.
    if (!running || state === 2) return;
    wasm.save();
    await put('phone', output().slice());
    if (!quiet) postMessage({ type: 'note', message: 'Saved. The phone will continue from here next time.' });
  },
  restart() {
    if (!wasm.cycles()) return;
    stop();
    wasm.restart();
    actions.resume();
  },
  async erase() {
    await remove('phone');
    start();
  },
  // For the test: run to an exact time, so that the result can be compared with a native run.
  exact({ cycles }) {
    stop();
    running = false;
    const began = performance.now();
    while (wasm.cycles() < cycles) wasm.run_exactly(Math.min(cycles - wasm.cycles(), 96e6));
    seen.fill(-1);
    pictures();
    postMessage({ type: 'exact', cycles: wasm.cycles(), instructions: wasm.instructions(), ms: performance.now() - began });
  },
  resume() {
    stop();
    running = true;
    // Unlike any real state, so that the page hears of it.
    state = -1;
    last.time = 0;
    step();
  },
};

onmessage = async ({ data }) => {
  try {
    await ready;
    await actions[data.type](data);
  } catch (error) {
    postMessage({ type: 'error', message: String(error.message || error) });
  }
};

const ready = (async () => {
  const response = await fetch('pkg/bb5.wasm');
  if (!response.ok) throw Error('pkg/bb5.wasm is missing. Run web/build.sh first.');
  const module = await WebAssembly.instantiate(await response.arrayBuffer(), { env: { now: () => performance.now() } });
  wasm = module.instance.exports;
  wasm.controls();
  postMessage({ type: 'controls', lines: text() });
  zip = await get('firmware');
  if (zip) start(await get('phone'));
  else postMessage({ type: 'empty' });
})();
ready.catch(error => postMessage({ type: 'error', message: String(error.message || error) }));
