// Runs the emulator away from the page, and keeps the firmware, the phone, its memory card and its SIM card in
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

// The network and its call, when they are not as they were.
let network = null;
function line() {
  const can = wasm.network(), lines = text(), now = `${can} ${lines}`;
  if (now === network) return;
  network = now;
  const [on, strength, name, state] = lines.split('\n');
  postMessage({ type: 'network', on: on === '1', strength: +strength, name, state, can });
}

function shared() {
  wasm.shared();
  postMessage({ type: 'shared', files: text() });
}

// The conversation in texts, when it has changed.
let conversation = -1;
function texts() {
  const now = wasm.texts_changed();
  if (now === conversation) return;
  conversation = now;
  wasm.texts(clock());
  postMessage({ type: 'texts', texts: text().split('\x1e').slice(0, -1).map(line => {
    const [sent, who, time, fate, id, words, ...files] = line.split('\x1f');
    return { sent: sent === '1', who, time: +time, fate: +fate, id: +id, words, files: files.map(file => {
      const [name, size] = file.split('\x1d');
      return { name, size: +size };
    }) };
  }) });
}

let looks = -1;
function pictures() {
  const now = wasm.looks();
  if (now !== looks) postMessage({ type: 'looks', screen: now & 255, keypad: !!(now & 256), vibrating: !!(now & 512), charger: !!(now & 1024), camera: !!(now & 2048), microphone: !!(now & 4096), battery: now >> 16 });
  looks = now;
  line();
  texts();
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
let speaker = null, listener = null;
function sound() {
  wasm.sound();
  if (!speaker || !wasm.output_length()) return;
  const samples = output().slice();
  speaker.postMessage(samples.buffer, [samples.buffer]);
}

// The card's files and the SIM's contacts, for the page, when they are not as they were.
let listed = null, contacts = null;
function list() {
  list_contacts();
  const place = wasm.card_place();
  const ok = place && wasm.card_list();
  const lines = place ? text() : '';
  const now = `${place} ${ok} ${lines}`;
  if (now === listed) return;
  listed = now;
  postMessage({ type: 'card', place, bytes: wasm.card_bytes(), files: ok ? lines : '', problem: ok ? '' : lines });
}

function list_contacts() {
  const place = wasm.sim_place();
  wasm.sim_contacts();
  const lines = text(), now = `${place} ${lines}`;
  if (now === contacts) return;
  contacts = now;
  postMessage({ type: 'sim', place, lines });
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

// Put a phone together, with the cards it is to have, and continue from a saved one or switch it on.
// The date and time for a new phone: the computer's, or one given to the page as ?clock=YYYY-MM-DDTHH:MM.
function clock() {
  const fixed = new URLSearchParams(location.search).get('clock');
  const now = fixed ? new Date(`${fixed}Z`) : new Date();
  return fixed ? now.getTime() / 1000 : Math.floor(now.getTime() / 1000) - now.getTimezoneOffset() * 60;
}

function start(saved, card = wasm.card_place() === 1, sim = wasm.sim_place() === 1) {
  stop();
  running = false;
  if (!wasm.start(pass(zip), zip.length)) throw Error(text());
  const version = text();
  let note = '';
  const loaded = saved ? wasm.load(pass(saved), saved.length, card, sim) : 0;
  if (loaded === 2) note = `${text()}.`;
  if (saved && !loaded) {
    note = `The saved phone was not used: ${text()}.`;
    saved = null;
    wasm.start(pass(zip), zip.length);
  }
  if (!saved) {
    if (card) wasm.card_fit();
    // A new phone comes with a SIM card, unless there is one that was taken out.
    if (!wasm.sim_place()) {
      wasm.sim_new();
      sim = true;
    }
    if (sim) wasm.sim_fit();
    wasm.set_clock(clock());
    wasm.switch_on();
  }
  listed = contacts = null;
  seen.fill(-1);
  conversation = -1;
  last.time = 0;
  running = true;
  state = 0;
  postMessage({ type: 'started', version, continued: !!saved, note });
  list();
  step();
}

// Store the phone together with its cards, as a phone goes on only with them as they were. One at a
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
      const sim = wasm.sim_place();
      wasm.sim_bytes();
      if (sim) to.put({ bytes: output().slice(), inside: sim === 1 }, 'sim');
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

// Get the stored SIM card. Returns whether it was in the phone.
async function stored_sim() {
  const sim = await get('sim');
  if (!sim) return false;
  if (!wasm.sim_open(pass(sim.bytes), sim.bytes.length)) throw Error(text());
  return sim.inside;
}

// After a change to a card: the phone starts again with it, or without.
async function changed(message, inside, move = wasm.card_move) {
  stop();
  move(inside);
  actions.resume();
  list();
  await store();
  postMessage({ type: 'note', message });
}

async function contacts_changed(message) {
  if (wasm.sim_place() === 1) return changed(`${message} The phone starts again.`, 1, wasm.sim_move);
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
  // Files for the phone's browser, { path, bytes }, for as long as this page is open.
  share({ files }) {
    let problem = '';
    for (const { path, bytes } of files) {
      const name = new TextEncoder().encode(path);
      if (!wasm.share(pass(name), name.length, pass(new Uint8Array(bytes)), bytes.byteLength)) problem ||= `Not added: ${text()}.`;
    }
    shared();
    if (problem) postMessage({ type: 'note', message: problem });
  },
  unshare() {
    wasm.unshare();
    shared();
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
  'new-sim'() {
    wasm.sim_new();
    return changed('The phone starts again with a new SIM card.', 1, wasm.sim_move);
  },
  'move-sim': ({ inside }) => changed(inside ? 'The phone starts again with its SIM card.' : 'The phone starts again without its SIM card.', inside, wasm.sim_move),
  async 'add-contact'({ name, number }) {
    const [a, b] = [name, number].map(text => new TextEncoder().encode(text));
    if (!wasm.sim_add(pass(a), a.length, pass(b), b.length)) throw Error(`${name || 'The contact'} was not added: ${text()}.`);
    const stored = text();
    await contacts_changed(stored === name.trim() ? `${stored || number} added.` : `Added; the name is stored as ${stored}.`);
    postMessage({ type: 'contact-added' });
  },
  async 'remove-contact'({ place, name }) {
    wasm.sim_remove(place);
    await contacts_changed(`${name} removed.`);
  },
  async 'import-contacts'({ file }) {
    const added = wasm.sim_import(pass(new Uint8Array(file)), file.byteLength);
    const report = text();
    if (added) await contacts_changed(report);
    else postMessage({ type: 'note', message: report });
  },
  'export-contacts'() {
    wasm.sim_export();
    postMessage({ type: 'file', name: 'SIM contacts.vcf', file: new Blob([output().slice()], { type: 'text/vcard' }) });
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
  // Without pixels, the camera sees a drawn landscape.
  view({ width = 0, height = 0, pixels = new ArrayBuffer(0) }) {
    wasm.show_camera(width, height, pass(new Uint8Array(pixels)));
    postMessage({ type: 'viewed' });
  },
  // Mono at 48 kHz, played to the microphone each time the phone records. Without samples it hears silence.
  clip({ samples = new ArrayBuffer(0) }) {
    if (listener) listener.onmessage = null;
    listener = null;
    wasm.play_to_microphone(pass(new Uint8Array(samples)), samples.byteLength);
  },
  // The page's microphone.
  listen({ port, rate }) {
    actions.clip({});
    listener = port;
    port.onmessage = ({ data }) => (looks & 4096) && wasm.hear(pass(new Uint8Array(data)), data.byteLength, rate);
  },
  charger: ({ plugged }) => wasm.charger(plugged ? 1 : 0),
  battery: ({ percent }) => wasm.battery(percent),
  network({ on, strength, name }) {
    const bytes = new TextEncoder().encode(name);
    wasm.network_set(on ? 1 : 0, strength, pass(bytes), bytes.length);
    network = null;
  },
  ring({ number }) {
    const bytes = new TextEncoder().encode(number);
    wasm.ring(pass(bytes), bytes.length);
  },
  text({ from, subject, words, files }) {
    const [who, about, what] = [from, subject, words].map(part => new TextEncoder().encode(part));
    for (const { name, bytes } of files) {
      const title = new TextEncoder().encode(name);
      wasm.text_enclose(pass(title), title.length, pass(new Uint8Array(bytes)), bytes.byteLength);
    }
    const sent = wasm.text(pass(who), who.length, pass(about), about.length, pass(what), what.length, clock());
    postMessage({ type: 'texted', problem: sent ? '' : text() });
  },
  // A file of a text, under the name that the page has for it.
  'text-file'({ id, place, key }) {
    const kind = wasm.text_file(id, place);
    // Only what is a picture or tune by its contents is shown as one.
    const type = ['', 'application/octet-stream', 'image/jpeg', 'image/png', 'image/gif',
      'audio/midi', 'audio/amr', 'audio/wav', 'audio/mpeg', 'audio/aac', 'audio/mp4'][kind];
    if (kind) postMessage({ type: 'text-file', key, file: new Blob([output().slice()], { type }) });
  },
  'clear-texts': () => wasm.clear_texts(),
  'far-end': ({ what }) => wasm.far_end(what),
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
    while (wasm.cycles() < cycles) {
      wasm.run_exactly(Math.min(cycles - wasm.cycles(), 96e6));
      sound();
    }
    seen.fill(-1);
    pictures();
    postMessage({ type: 'exact', cycles: wasm.cycles(), instructions: wasm.instructions(), ms: performance.now() - began,
      fingerprint: [1, 0].map(half => (wasm.fingerprint(half) >>> 0).toString(16).padStart(8, '0')).join('') });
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
  const card = await stored_card(), sim = await stored_sim();
  if (zip) start(await get('phone'), card, sim);
  else postMessage({ type: 'empty' });
})();
ready.catch(error => postMessage({ type: 'error', message: String(error.message || error) }));
