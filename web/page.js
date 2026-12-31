const $ = id => document.getElementById(id);
const worker = new Worker(`worker.js${location.search}`);
const send = (type, more = {}, transfer = []) => worker.postMessage({ type, ...more }, transfer);
const say = message => { $('status').textContent = message; };
const screens = [$('main'), $('outer')].map(canvas => canvas.getContext('2d'));
const index = {};
const held = new Set();

const keyboard = {
  '*': 'star', '#': 'hash', ArrowUp: 'up', ArrowDown: 'down', ArrowLeft: 'left', ArrowRight: 'right',
  Enter: 'select', q: 'left-soft', e: 'right-soft', s: 'send', Escape: 'end', PageUp: 'volume-up',
  PageDown: 'volume-down', f: 'fold',
};

// The texts, and their files as the page can show or save them.
let conversation = [];
const files = new Map();
function showFile({ name, size: bytes, key }) {
  const figure = document.createElement('figure'), file = files.get(key);
  if (!bytes) figure.textContent = `${name}: no longer kept, as newer ones needed the room`;
  if (!file) return figure;
  const link = document.createElement('a');
  if (file.shown) figure.append(Object.assign(document.createElement('img'), { src: file.url, alt: name, onload: toLast }));
  // Browsers play some kinds of tunes.
  if (file.type.startsWith('audio/') && document.createElement('audio').canPlayType(file.type)) {
    figure.append(Object.assign(document.createElement('audio'), { src: file.url, controls: true, preload: 'metadata', title: name }));
  }
  Object.assign(link, { href: file.url, download: name, textContent: `Save ${name} (${size(bytes)})` });
  figure.append(link);
  return figure;
}
const toLast = () => { $('conversation').scrollTop = $('conversation').scrollHeight; };
function showTexts() {
  const list = $('conversation');
  list.hidden = $('clear-texts').hidden = !conversation.length;
  list.replaceChildren(...conversation.map(({ sent, who, time, fate, words, files: attached }) => {
    const row = document.createElement('li'), head = document.createElement('p'), body = document.createElement('p');
    const other = document.createElement('button');
    other.type = 'button';
    other.textContent = who;
    other.title = 'Write from this number';
    other.onclick = () => {
      $('text-from').value = who;
      fromChanged();
      $('text-words').focus();
    };
    const when = new Date(time * 1000).toLocaleString([], { timeZone: 'UTC', dateStyle: 'short', timeStyle: 'short' });
    head.append(sent ? 'To ' : 'From ', other, ` ${when}${['. Waiting for the phone', '', '. Not delivered'][fate]}`);
    body.textContent = words;
    row.className = sent ? 'sent' : '';
    row.append(head, ...attached.map(showFile), body);
    return row;
  }));
  toLast();
}

function press(name, down) {
  if (!(name in index) || held.has(name) === down) return;
  down ? held.add(name) : held.delete(name);
  send('key', { index: index[name], down });
  document.querySelector(`[data-name="${name}"]`).classList.toggle('down', down);
}

const size = bytes => bytes >= 1 << 20 ? `${(bytes / (1 << 20)).toFixed(bytes < 10 << 20 ? 1 : 0)} MB` : `${Math.ceil(bytes / 1024)} KB`;
let hasCard = false, hasSim = false, sliding = false, strengthening = false, network = {};

const handle = {
  controls({ lines }) {
    let height = 0;
    lines.trimEnd().split('\n').forEach((line, i) => {
      const [name, label, x, y, w, h] = line.split('\t');
      index[name] = i;
      const button = document.createElement('button');
      button.dataset.name = name;
      button.textContent = label;
      button.title = name.replace('-', ' ');
      Object.assign(button.style, { left: `${x}px`, top: `${y}px`, width: `${w}px`, height: `${h}px` });
      button.onpointerdown = event => {
        button.setPointerCapture(event.pointerId);
        press(name, true);
      };
      button.onpointerup = button.onpointercancel = () => press(name, false);
      height = Math.max(height, +y + +h);
      $('keys').append(button);
    });
    $('keys').style.height = `${height}px`;
  },
  empty: () => say('Open a zip with RM-289 firmware to start.'),
  started({ version, continued, note }) {
    $('tools').hidden = $('battery').hidden = $('network').hidden = $('internet').hidden = $('camera').hidden = $('microphone').hidden = $('card').hidden = $('sim').hidden = false;
    say(`${note} Firmware ${version}. ${continued ? 'Continued from your saved phone.' : 'Switched on as a new phone; it is ready in about 45 seconds.'}`.trim());
  },
  picture({ display, pixels }) {
    const { width, height } = screens[display].canvas;
    screens[display].putImageData(new ImageData(new Uint8ClampedArray(pixels.buffer), width, height), 0, 0);
  },
  looks({ screen, keypad, vibrating, charger, battery, camera, microphone }) {
    $('microphone').classList.toggle('listening', microphone);
    looking = camera;
    $('battery-state').textContent = `${battery} %${charger ? ', charger plugged in' : ''}`;
    if (!sliding) $('battery-level').value = battery;
    $('charger').textContent = charger ? 'Unplug charger' : 'Plug charger in';
    $('charger').onclick = () => send('charger', { plugged: !charger });
    document.body.style.setProperty('--light', `${screen}%`);
    $('keys').classList.toggle('lit', keypad);
    const phone = document.querySelector('.phone');
    // A telephone with this page open shakes itself; it stops by itself if the page falls silent.
    if (vibrating !== phone.classList.contains('shaking')) navigator.vibrate?.(vibrating ? 5000 : 0);
    phone.classList.toggle('shaking', vibrating);
  },
  network({ on, strength, name, state, can }) {
    network = { on, strength, name };
    $('network-state').textContent = state;
    $('network-on').textContent = on ? 'Turn network off' : 'Turn network on';
    $('network-settings').hidden = !on;
    if (!strengthening) $('network-strength').value = strength;
    if (document.activeElement !== $('network-name')) $('network-name').value = name;
    $('ring').hidden = !(can & 8);
    $('texts').hidden = !(can & 16);
    $('far-end').hidden = !(can & 7);
    $('answer').hidden = !(can & 1);
    $('busy').hidden = !(can & 2);
    $('hang-up').hidden = !(can & 4);
  },
  'text-file'({ key, file }) {
    if (!files.has(key)) return;
    files.set(key, { url: URL.createObjectURL(file), type: file.type, shown: file.type.startsWith('image/') });
    showTexts();
  },
  texts({ texts }) {
    conversation = texts;
    // Fetch the files that are new, and forget those that are gone.
    const keys = new Set();
    for (const text of texts) text.files.forEach((file, place) => {
      if (!file.size) return;
      file.key = [text.id, place, text.time, file.size, file.name].join('/');
      keys.add(file.key);
      if (files.has(file.key)) return;
      files.set(file.key, null);
      send('text-file', { id: text.id, place, key: file.key });
    });
    for (const [key, file] of files) {
      if (keys.has(key)) continue;
      if (file) URL.revokeObjectURL(file.url);
      files.delete(key);
    }
    showTexts();
  },
  texted({ problem }) {
    $('text-problem').textContent = problem;
    $('text-problem').hidden = !problem;
    if (problem) return;
    $('text-words').value = '';
    $('text-subject').value = '';
    attach(null);
    attachTune(null);
  },
  state: ({ message }) => say(message || 'The phone is on.'),
  note: ({ message }) => say(message),
  error: ({ message }) => say(message),
  speed({ real, mips }) {
    $('speed').textContent = `${Math.round(real * 100)} % of the phone's speed, ${Math.round(mips)} million instructions a second`;
  },
  trace({ lines }) {
    const log = $('trace');
    const follow = log.scrollTop + log.clientHeight >= log.scrollHeight - 4;
    log.textContent = (log.textContent + lines).slice(-60000);
    if (follow) log.scrollTop = log.scrollHeight;
  },
  card({ place, bytes, files, problem }) {
    const [space, ...lines] = files.trimEnd().split('\n');
    const [free, all] = space.split('\t');
    $('card-state').textContent = [
      'No card. The phone takes cards of up to 2 GB; adding files makes one of 256 MB.',
      `In the phone, ${size(bytes)}.`,
      `Taken out, ${size(bytes)}.`,
    ][place] + (problem ? ` Its files cannot be shown: ${problem}.` : place ? ` ${size(free)} of ${size(all)} free.` : '');
    $('move-card').hidden = $('export-card').hidden = !place;
    $('move-card').textContent = place === 1 ? 'Take card out' : 'Put card in';
    $('move-card').onclick = () => send('move-card', { inside: place === 1 ? 0 : 1 });
    hasCard = !!place;
    $('files').hidden = !lines.length;
    $('files').replaceChildren(...lines.filter(line => !line.startsWith('\t')).map(line => {
      const [bytes, path] = line.split('\t');
      const row = document.createElement('li'), button = document.createElement('button'), name = document.createElement('span');
      name.textContent = path;
      button.append(name, ` ${size(bytes)}`);
      button.title = `Save ${path} on this computer`;
      button.onclick = () => send('read-file', { path });
      row.append(button);
      return row;
    }));
  },
  shared({ files }) {
    const lines = files.trimEnd().split('\n').filter(Boolean);
    $('internet-state').textContent = lines.length ? "Press the phone's WEB key, then choose Your files." : "Press the phone's WEB key for its start page.";
    $('shared').hidden = $('unshare').hidden = !lines.length;
    $('shared').replaceChildren(...lines.map(line => {
      const [bytes, path] = line.split('\t');
      const row = document.createElement('li'), name = document.createElement('span');
      name.textContent = path;
      row.append(name, ` ${size(bytes)}`);
      return row;
    }));
  },
  sim({ place, lines }) {
    const contacts = lines ? lines.trimEnd().split('\n').map(line => line.split('\t')) : [];
    contacts.sort((a, b) => a[1].localeCompare(b[1]));
    $('sim-state').textContent = [
      'No SIM card.',
      `In the phone, ${contacts.length} of 250 contacts.`,
      `Taken out, ${contacts.length} of 250 contacts.`,
    ][place];
    hasSim = !!place;
    $('contact').hidden = $('import-contacts-label').hidden = $('move-sim').hidden = !place;
    $('contacts').hidden = $('export-contacts').hidden = !contacts.length;
    $('move-sim').textContent = place === 1 ? 'Take SIM out' : 'Put SIM in';
    $('move-sim').onclick = () => send('move-sim', { inside: place === 1 ? 0 : 1 });
    $('contacts').replaceChildren(...contacts.map(([at, name, number]) => {
      const row = document.createElement('li'), button = document.createElement('button'), label = document.createElement('span'), digits = document.createElement('span');
      label.textContent = name;
      digits.textContent = number;
      button.textContent = 'Remove';
      button.title = `Remove ${name || number}`;
      button.onclick = () => confirm(`Remove ${name || number} from the SIM card?`) && send('remove-contact', { place: +at, name: name || number });
      row.append(label, digits, button);
      return row;
    }));
  },
  viewed: () => { arrived = true; },
  'contact-added': () => $('contact').reset(),
  file({ name, file }) {
    const link = document.createElement('a');
    link.href = URL.createObjectURL(file);
    link.download = name;
    link.click();
    setTimeout(() => URL.revokeObjectURL(link.href), 60000);
  },
  exact: result => { window.exact = result; },
};
worker.onmessage = ({ data }) => handle[data.type](data);

$('file').onchange = async ({ target }) => {
  const [file] = target.files;
  target.value = '';
  if (!file) return;
  say('Reading the firmware…');
  const bytes = await file.arrayBuffer();
  send('open', { file: bytes }, [bytes]);
};
$('add-files').onchange = async ({ target }) => {
  const chosen = [...target.files];
  target.value = '';
  if (!chosen.length) return;
  say('Adding files…');
  try {
    const files = await Promise.all(chosen.map(async file => ({
      name: file.name,
      time: file.lastModified / 1000 - new Date(file.lastModified).getTimezoneOffset() * 60,
      bytes: await file.arrayBuffer(),
    })));
    send('add-files', { files }, files.map(file => file.bytes));
  } catch (error) {
    say(`The files could not be read: ${error.message}`);
  }
};
$('share-files').onchange = $('share-folder').onchange = async ({ target }) => {
  // Without the name of the chosen folder, and without hidden files.
  const path = file => file.webkitRelativePath.split('/').slice(1).join('/') || file.name;
  const chosen = [...target.files].filter(file => !path(file).split('/').some(part => part.startsWith('.')));
  target.value = '';
  try {
    const files = await Promise.all(chosen.map(async file => ({ path: path(file), bytes: await file.arrayBuffer() })));
    send('share', { files }, files.map(file => file.bytes));
  } catch (error) {
    say(`The files could not be read: ${error.message}`);
  }
};
$('unshare').onclick = () => send('unshare');
// What the phone's camera sees. The view is as high and wide as the sensor, or in the same shape.
let webcam = null, looking = false, arrived = true;
function show(source, wide, high, width) {
  const height = width * 5 / 4, scale = Math.max(width / wide, height / high);
  const canvas = Object.assign(document.createElement('canvas'), { width, height });
  const context = canvas.getContext('2d', { willReadFrequently: true });
  context.fillStyle = '#fff';
  context.fillRect(0, 0, width, height);
  context.drawImage(source, (width - wide * scale) / 2, (height - high * scale) / 2, wide * scale, high * scale);
  const pixels = context.getImageData(0, 0, width, height).data.buffer;
  arrived = false;
  send('view', { width, height, pixels }, [pixels]);
}
function seeing(message, landscape = false) {
  webcam?.getTracks().forEach(track => track.stop());
  webcam = null;
  $('webcam').hidden = false;
  $('landscape').hidden = landscape;
  $('camera-state').textContent = message;
}
$('camera-picture').onchange = async ({ target }) => {
  const [file] = target.files;
  target.value = '';
  if (!file) return;
  try {
    const picture = await createImageBitmap(file);
    seeing(`The phone's camera sees ${file.name}.`);
    show(picture, picture.width, picture.height, 1024);
  } catch {
    say(`${file.name} is not a picture this browser can show.`);
  }
};
$('landscape').onclick = () => {
  seeing('The phone\'s camera sees a drawn landscape.', true);
  send('view');
};
$('webcam').onclick = async () => {
  try {
    if (!navigator.mediaDevices) throw Error('the browser allows it only for pages from this computer or over HTTPS');
    const stream = await navigator.mediaDevices.getUserMedia({ video: { facingMode: 'environment', width: { ideal: 1280 }, height: { ideal: 960 } } });
    seeing('The phone\'s camera sees what your webcam sees.');
    webcam = stream;
    $('webcam').hidden = true;
    const video = Object.assign(document.createElement('video'), { srcObject: stream, muted: true, playsInline: true });
    stream.getVideoTracks()[0].onended = () => webcam === stream && $('landscape').click();
    await video.play();
    const timer = setInterval(() => {
      if (webcam !== stream) return clearInterval(timer);
      // Pictures are fetched only while the phone looks.
      if (looking && arrived && video.videoWidth) show(video, video.videoWidth, video.videoHeight, 768);
    }, 66);
  } catch (error) {
    say(`No webcam: ${error.message}.`);
  }
};
// What the phone's microphone hears. The worker passes sound on only while the phone records.
let hearing = null;
function hear(message, silence = false) {
  hearing?.stream.getTracks().forEach(track => track.stop());
  hearing?.context.close();
  hearing = null;
  $('use-microphone').hidden = false;
  $('silence').hidden = silence;
  $('microphone-state').textContent = message;
}
$('silence').onclick = () => {
  hear('The phone\'s microphone hears silence.', true);
  send('clip');
};
$('microphone-file').onchange = async ({ target }) => {
  const [file] = target.files;
  target.value = '';
  if (!file) return;
  try {
    // Decoding brings the sound to 48 kHz as well.
    const sound = await new OfflineAudioContext(1, 1, 48000).decodeAudioData(await file.arrayBuffer());
    const samples = new Float32Array(sound.length);
    for (let i = 0; i < sound.numberOfChannels; i++) sound.getChannelData(i).forEach((v, at) => { samples[at] += v / sound.numberOfChannels; });
    hear(`The phone's microphone hears ${file.name} when it records.`);
    send('clip', { samples: samples.buffer }, [samples.buffer]);
  } catch {
    say(`${file.name} is not a sound this browser can play.`);
  }
};
$('use-microphone').onclick = async () => {
  let stream;
  try {
    if (!navigator.mediaDevices) throw Error('the browser allows it only for pages from this computer or over HTTPS');
    stream = await navigator.mediaDevices.getUserMedia({ audio: true });
    const context = new AudioContext();
    await context.audioWorklet.addModule('sound.js');
    const node = new AudioWorkletNode(context, 'listener', { numberOfOutputs: 0 });
    const { port1, port2 } = new MessageChannel();
    node.port.postMessage({ port: port1 }, [port1]);
    context.createMediaStreamSource(stream).connect(node);
    hear('The phone\'s microphone hears what yours hears when it records.');
    hearing = { stream, context, node };
    $('use-microphone').hidden = true;
    stream.getAudioTracks()[0].onended = () => hearing?.stream === stream && $('silence').click();
    send('listen', { port: port2, rate: context.sampleRate }, [port2]);
  } catch (error) {
    stream?.getTracks().forEach(track => track.stop());
    say(`No microphone: ${error.message}.`);
  }
};
$('contact').onsubmit = event => {
  event.preventDefault();
  send('add-contact', { name: $('contact-name').value, number: $('contact-number').value });
};
$('import-contacts').onchange = async ({ target }) => {
  const [file] = target.files;
  target.value = '';
  if (!file) return;
  const bytes = await file.arrayBuffer();
  send('import-contacts', { file: bytes }, [bytes]);
};
$('export-contacts').onclick = () => send('export-contacts');
$('new-sim').onclick = () => (!hasSim || confirm('Replace the SIM card, with its contacts and messages?')) && send('new-sim');
const replace = () => !hasCard || confirm('Replace the memory card and everything on it?');
$('new-card').onclick = () => replace() && send('new-card');
$('open-card').onchange = ({ target }) => {
  const [file] = target.files;
  target.value = '';
  if (file && replace()) {
    say('Reading the memory card…');
    send('open-card', { file });
  }
};
$('export-card').onclick = () => send('export-card');
$('battery-level').oninput = ({ target }) => {
  sliding = true;
  send('battery', { percent: +target.value });
};
$('battery-level').onchange = () => { sliding = false; };
const setNetwork = change => {
  network = { ...network, ...change };
  send('network', network);
};
$('network-on').onclick = () => setNetwork({ on: !network.on });
$('network-strength').oninput = ({ target }) => {
  strengthening = true;
  setNetwork({ strength: +target.value });
};
$('network-strength').onchange = () => { strengthening = false; };
$('network-settings').onsubmit = event => {
  event.preventDefault();
  $('network-name').blur();
};
$('network-name').onchange = ({ target }) => setNetwork({ name: target.value });
$('ring').onsubmit = event => {
  event.preventDefault();
  send('ring', { number: $('ring-number').value });
};
$('text').onsubmit = event => {
  event.preventDefault();
  send('text', { from: $('text-from').value, subject: $('text-subject').value, words: $('text-words').value, files: [attached, tune].filter(Boolean) });
};
// Email has a subject, and more room.
function fromChanged() {
  const mail = $('text-from').value.includes('@');
  $('text-mail').hidden = !mail;
  $('text-words').maxLength = mail ? 10000 : 1530;
}
$('text-from').oninput = fromChanged;
// A picture for the phone, whose screen has 240x320 dots and which gets about 2 KB a second.
let attached = null, tune = null;
const ROOM = 600 << 10;
function attachedChanged() {
  const bytes = [attached, tune].reduce((sum, file) => sum + (file?.bytes.byteLength ?? 0), 0), seconds = bytes / 1950 + 10;
  $('text-words').required = !bytes;
  $('text-problem').hidden = true;
  $('text-takes').hidden = !bytes;
  $('text-takes').textContent = `The phone needs about ${seconds < 90 ? `${Math.ceil(seconds / 10) * 10} seconds` : `${Math.round(seconds / 60)} minutes`} to fetch this.`;
}
function attachTune(file, bytes) {
  tune = file && { name: file.name, bytes };
  $('text-tune-attached').hidden = !file;
  $('text-tune-attached').firstElementChild.textContent = file ? `${file.name} (${size(file.size)})` : '';
  attachedChanged();
}
function attach(blob, bytes = null) {
  const [image] = $('text-attached').children;
  if (image.src) URL.revokeObjectURL(image.src);
  attached = bytes && { name: '', bytes };
  if (blob) image.src = URL.createObjectURL(blob);
  else image.removeAttribute('src');
  $('text-attached').hidden = !blob;
  attachedChanged();
}
async function fit(file) {
  const picture = await createImageBitmap(file);
  // Small GIFs stay as they are, as they may move.
  if (file.size <= 100 << 10 && picture.width <= 640 && await file.slice(0, 4).text() === 'GIF8') return file;
  const scale = Math.min(1, 640 / picture.width, 640 / picture.height);
  const [width, height] = [picture.width, picture.height].map(n => Math.max(1, Math.round(n * scale)));
  const canvas = Object.assign(document.createElement('canvas'), { width, height });
  const context = canvas.getContext('2d');
  context.fillStyle = '#fff';
  context.fillRect(0, 0, width, height);
  context.imageSmoothingQuality = 'high';
  context.drawImage(picture, 0, 0, width, height);
  let blob;
  for (const quality of [0.8, 0.6, 0.4, 0.2]) {
    blob = await new Promise(done => canvas.toBlob(done, 'image/jpeg', quality));
    if (blob.size <= 100 << 10) break;
  }
  return blob;
}
$('text-picture').onchange = async ({ target }) => {
  const [file] = target.files;
  target.value = '';
  if (!file) return;
  try {
    const blob = await fit(file);
    attach(blob, await blob.arrayBuffer());
  } catch {
    say(`${file.name} is not a picture this browser can show.`);
  }
};
$('text-attached').lastElementChild.onclick = () => attach(null);
$('text-tune').onchange = async ({ target }) => {
  const [file] = target.files;
  target.value = '';
  if (!file) return;
  if (file.size > ROOM) say(`${file.name} is too large: a message to the phone has room for 600 KB. Larger files can go on its memory card.`);
  else attachTune(file, await file.arrayBuffer());
};
$('text-tune-attached').lastElementChild.onclick = () => attachTune(null);
$('clear-texts').onclick = () => send('clear-texts');
$('answer').onclick = () => send('far-end', { what: 1 });
$('busy').onclick = () => send('far-end', { what: 2 });
$('hang-up').onclick = () => send('far-end', { what: 4 });
$('save').onclick = () => { say('Saving…'); send('save'); };
document.addEventListener('visibilitychange', () => document.hidden && send('save', { quiet: true }));
// Browsers allow sound only after the page has been used, so it starts with the first key or click.
let audio = null, muted = localStorage.getItem('muted') === 'yes';
const showMute = () => { $('mute').textContent = muted ? 'Turn sound on' : 'Turn sound off'; };
async function startSound() {
  if (audio || muted) return;
  try {
    audio = new AudioContext({ sampleRate: 48000 });
    await audio.audioWorklet.addModule('sound.js');
    const node = new AudioWorkletNode(audio, 'speaker', { numberOfInputs: 0, outputChannelCount: [2] });
    const { port1, port2 } = new MessageChannel();
    node.port.postMessage({ port: port1 }, [port1]);
    node.connect(audio.destination);
    window.speakerNode = node;
    send('speaker', { port: port2 }, [port2]);
  } catch (error) {
    say(`No sound: ${error.message}`);
  }
}
addEventListener('pointerdown', startSound);
addEventListener('keydown', startSound);
$('mute').onclick = () => {
  muted = !muted;
  localStorage.setItem('muted', muted ? 'yes' : 'no');
  showMute();
  if (audio) muted ? audio.suspend() : audio.resume();
  else startSound();
};
showMute();
$('restart').onclick = () => { say('Restarting…'); send('restart'); };
$('erase').onclick = () => {
  if (confirm('Erase everything stored on this phone and start it as new?')) send('erase');
};

const named = ({ key }) => /^[0-9]$/.test(key) ? key : keyboard[key.length === 1 ? key.toLowerCase() : key];
addEventListener('keydown', event => {
  const name = named(event);
  if (!name || event.ctrlKey || event.metaKey || event.altKey || event.target.closest('section button, section input, section textarea, #conversation, summary')) return;
  event.preventDefault();
  press(name, true);
});
// Else the next key, meant for the phone, would press the page's button again or move its slider.
addEventListener('click', event => event.detail && event.target.closest('#tools button, #charger, #network button, .level')?.blur());
addEventListener('keyup', event => named(event) && press(named(event), false));
// A key let go while the page has no focus would stay down.
addEventListener('blur', () => [...held].forEach(name => press(name, false)));
