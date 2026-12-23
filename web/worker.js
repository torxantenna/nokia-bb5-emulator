// Runs the emulator away from the page, and keeps the firmware, the phone and its memory card in
// IndexedDB. Nothing is sent anywhere.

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
// The card is stored in pieces of 64 KB, without those that are all zeros.
const PIECE = 65536;
const PIECES = IDBKeyRange.bound(['card', 0], ['card', Infinity]);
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

// The card's files, for the page, when they are not as they were.
let listed = null;
function list() {
  const place = wasm.card_place();
  const ok = place && wasm.card_list();
  const lines = place ? text() : '';
  const now = `${place} ${ok} ${lines}`;
  if (now === listed) return;
  listed = now;
  postMessage({ type: 'card', place, bytes: wasm.card_bytes(), files: ok ? lines : '', problem: ok ? '' : lines });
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
  list();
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

// Put a phone together, with the card if it is to have it, and continue from a saved one or switch it on.
function start(saved, card = wasm.card_place() === 1) {
  stop();
  running = false;
  if (!wasm.start(pass(zip), zip.length)) throw Error(text());
  const version = text();
  let note = '';
  const loaded = saved ? wasm.load(pass(saved), saved.length, card) : 0;
  if (loaded === 2) note = `${text()}.`;
  if (saved && !loaded) {
    note = `The saved phone was not used: ${text()}.`;
    saved = null;
    wasm.start(pass(zip), zip.length);
  }
  if (!saved) {
    if (card) wasm.card_fit();
    wasm.switch_on();
  }
  listed = null;
  seen.fill(-1);
  last.time = 0;
  running = true;
  state = 0;
  postMessage({ type: 'started', version, continued: !!saved, note });
  list();
  step();
}

// Store the phone together with its card, as a phone goes on only with its card as it was. One at a
// time, as the card says only once what has changed.
let before = Promise.resolve();
let replaced = false;
function store() {
  before = before.catch(() => {}).then(async () => {
    const files = await database;
    // Going back to a crashed phone would be no use.
    if (!running || state === 2) return false;
    const transaction = files.transaction('files', 'readwrite');
    const to = transaction.objectStore('files');
    const all = replaced;
    replaced = false;
    try {
      wasm.save();
      to.put(output().slice(), 'phone');
      const place = wasm.card_place();
      if (place) to.put({ bytes: wasm.card_bytes(), inside: place === 1 }, 'card');
      if (all) to.delete(PIECES);
      wasm.card_changes();
      for (const piece of new Uint32Array(output().slice().buffer)) {
        wasm.card_chunk(piece);
        if (wasm.output_length()) to.put(output().slice(), ['card', piece]);
        else to.delete(['card', piece]);
      }
      await new Promise((done, failed) => {
        transaction.oncomplete = done;
        transaction.onerror = transaction.onabort = () => failed(transaction.error);
      });
    } catch (error) {
      replaced ||= all;
      wasm.card_not_stored();
      throw error;
    }
    return true;
  });
  return before;
}

// Get the stored card. Returns whether it was in the phone.
async function stored_card() {
  const card = await get('card');
  if (!card) return false;
  if (!wasm.card_arriving(card.bytes)) throw Error(text());
  const AT_ONCE = 256;
  for (let from = 0; from * PIECE < card.bytes; from += AT_ONCE) {
    const range = IDBKeyRange.bound(['card', from], ['card', from + AT_ONCE], false, true);
    const [keys, pieces] = await Promise.all([stored('readonly', files => files.getAllKeys(range)), stored('readonly', files => files.getAll(range))]);
    keys.forEach(([, piece], i) => wasm.card_piece(piece * PIECE, pass(pieces[i]), pieces[i].length));
  }
  wasm.card_arrived(1);
  return card.inside;
}

// After a change to the card: the phone starts again with it, or without.
async function changed(message, inside) {
  stop();
  wasm.card_move(inside);
  actions.resume();
  list();
  await store();
  postMessage({ type: 'note', message });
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
    if (await store() && !quiet) postMessage({ type: 'note', message: 'Saved. The phone will continue from here next time.' });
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
  async 'new-card'() {
    if (!wasm.card_blank()) throw Error(text());
    replaced = true;
    await changed('The phone starts again with a new memory card.', 1);
  },
  'move-card': ({ inside }) => changed(inside ? 'The phone starts again with its memory card.' : 'The phone starts again without its memory card.', inside),
  // Files are { name, time, bytes }, with the time in seconds since 1970, local time.
  async 'add-files'({ files }) {
    if (!wasm.card_place()) {
      if (!wasm.card_blank()) throw Error(text());
      wasm.card_move(1);
      replaced = true;
    }
    const inside = wasm.card_place() === 1;
    let count = 0, problem = '';
    for (const { name, time, bytes } of files) {
      const path = new TextEncoder().encode(name), data = new Uint8Array(bytes);
      if (wasm.card_add(pass(path), path.length, pass(data), data.length, time)) count++;
      else problem ||= ` Not added: ${text()}.`;
    }
    const added = `${count} ${count === 1 ? 'file' : 'files'} added to the memory card.`;
    if (inside) return changed(`${added}${problem} The phone starts again.`, 1);
    list();
    await store();
    postMessage({ type: 'note', message: added + problem });
  },
  async 'open-card'({ file }) {
    if (!wasm.card_arriving(file.size)) throw Error(`${file.name}: ${text()}.`);
    for (let at = 0; at < file.size; at += 16 * PIECE) {
      const bytes = new Uint8Array(await file.slice(at, at + 16 * PIECE).arrayBuffer());
      wasm.card_piece(at, pass(bytes), bytes.length);
    }
    wasm.card_arrived(0);
    replaced = true;
    await changed(`The phone starts again with the memory card ${file.name}.`, 1);
  },
  'export-card'() {
    const zeros = new Uint8Array(PIECE), pieces = [], bytes = wasm.card_bytes();
    for (let at = 0; at < bytes; at += PIECE) {
      wasm.card_chunk(at / PIECE);
      const piece = wasm.output_length() ? output().slice() : zeros;
      pieces.push(piece.subarray(0, Math.min(PIECE, bytes - at)));
    }
    postMessage({ type: 'file', name: 'memory card.img', file: new Blob(pieces) });
  },
  'read-file'({ path }) {
    const bytes = new TextEncoder().encode(path);
    if (!wasm.card_read(pass(bytes), bytes.length)) throw Error(text());
    postMessage({ type: 'file', name: path.split('/').pop(), file: new Blob([output().slice()]) });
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
  const inside = await stored_card();
  if (zip) start(await get('phone'), inside);
  else postMessage({ type: 'empty' });
})();
ready.catch(error => postMessage({ type: 'error', message: String(error.message || error) }));
