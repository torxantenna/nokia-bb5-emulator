const $ = id => document.getElementById(id);
const worker = new Worker('worker.js');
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

function press(name, down) {
  if (!(name in index) || held.has(name) === down) return;
  down ? held.add(name) : held.delete(name);
  send('key', { index: index[name], down });
  document.querySelector(`[data-name="${name}"]`).classList.toggle('down', down);
}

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
    $('tools').hidden = false;
    say(`${note} Firmware ${version}. ${continued ? 'Continued from your saved phone.' : 'Switched on as a new phone; the first question comes in about 20 seconds.'}`.trim());
  },
  picture({ display, pixels }) {
    const { width, height } = screens[display].canvas;
    screens[display].putImageData(new ImageData(new Uint8ClampedArray(pixels.buffer), width, height), 0, 0);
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
  if (!name || event.ctrlKey || event.metaKey || event.altKey || event.target.closest('section button, section input, summary')) return;
  event.preventDefault();
  press(name, true);
});
addEventListener('keyup', event => named(event) && press(named(event), false));
// A key let go while the page has no focus would stay down.
addEventListener('blur', () => [...held].forEach(name => press(name, false)));
