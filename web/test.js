// Boots the firmware in Chromium and compares the result with a native run to the same cycle.
// BB5_FIRMWARE=firmware.zip node web/test.js [folder for screenshots]
// Needs web/pkg/bb5.wasm, target/release/bb5 and Playwright.
const { chromium } = require('playwright');
const { execFileSync } = require('child_process');
const { createHash } = require('crypto');
const fs = require('fs'), http = require('http'), os = require('os'), path = require('path');

const zip = process.env.BB5_FIRMWARE;
if (!zip) {
  console.log('SKIPPED: set BB5_FIRMWARE to a firmware zip to run this test.');
  process.exit(0);
}
const out = process.argv[2] || fs.mkdtempSync(path.join(os.tmpdir(), 'bb5-'));
fs.mkdirSync(out, { recursive: true });
const types = { '.html': 'text/html', '.js': 'text/javascript', '.css': 'text/css', '.wasm': 'application/wasm' };
const hash = bytes => createHash('sha256').update(bytes).digest('hex');
const check = (ok, what) => {
  console.log(`${ok ? 'ok    ' : 'FAILED'} ${what}`);
  if (!ok) process.exitCode = 1;
};
const SECONDS = 41;
const CYCLES = SECONDS * 96e6;

const server = http.createServer((request, response) => {
  const name = path.normalize(new URL(request.url, 'http://x').pathname).replace(/\/$/, '/index.html');
  fs.readFile(path.join(__dirname, name), (error, bytes) => {
    response.writeHead(error ? 404 : 200, { 'content-type': types[path.extname(name)] || 'text/plain' });
    response.end(bytes);
  });
});

const pixels = page => page.evaluate(() => {
  const { data } = document.getElementById('main').getContext('2d').getImageData(0, 0, 240, 320);
  return Array.from(data).filter((_, i) => i % 4 < 3);
});

(async () => {
  const bb5 = path.join(__dirname, '../target/release/bb5');
  const sim = path.join(out, 'test.sim'), contacts = path.join(out, 'people.vcf');
  fs.rmSync(sim, { force: true });
  execFileSync(bb5, ['sim', 'new', sim]);
  fs.writeFileSync(contacts, ['Ann Example:+15550100123', 'Анна Иванова:5550101', 'No Number:'].map(person => {
    const [name, number] = person.split(':');
    return `BEGIN:VCARD\r\nVERSION:3.0\r\nFN:${name}\r\n${number && `TEL:${number}\r\n`}END:VCARD\r\n`;
  }).join(''));
  const card = path.join(out, 'test card.img'), note = path.join(out, 'note.txt');
  fs.rmSync(card, { force: true });
  fs.writeFileSync(note, 'A note.\n'.repeat(5000));
  execFileSync(bb5, ['card', 'new', card, '16']);
  execFileSync(bb5, ['card', 'add', card, note]);
  // The native run writes its card back, so it gets a copy.
  fs.copyFileSync(card, `${card}.native`);
  const native = execFileSync(bb5,
    ['run', zip, '--quiet', '--clock', '2026-12-25 14:30', '--card', `${card}.native`, '--sim', sim, '--count', String(CYCLES), '--screens', path.join(out, 'native')],
    { encoding: 'utf8', maxBuffer: 1 << 28, stdio: ['ignore', 'pipe', 'ignore'] });
  const instructions = +native.match(/after (\d+) instructions/)[1];
  const fingerprint = native.match(/fingerprint (\w+)/)[1];
  const expected = fs.readFileSync(path.join(out, 'native-main.ppm')).subarray(-240 * 320 * 3);

  await new Promise(done => server.listen(0, '127.0.0.1', done));
  const browser = await chromium.launch({ args: ['--use-fake-device-for-media-stream', '--use-fake-ui-for-media-stream'] });
  try {
    const page = await browser.newPage({ viewport: { width: 1000, height: 860 }, deviceScaleFactor: 2 });
    const errors = [];
    page.on('pageerror', error => errors.push(String(error)));
    await page.goto(`http://127.0.0.1:${server.address().port}/?clock=2026-12-25T14:30`);
    await page.waitForFunction(() => document.getElementById('status').textContent.startsWith('Open a zip'));
    await page.screenshot({ path: path.join(out, 'empty.png') });
    await page.setInputFiles('#file', zip);
    await page.waitForFunction(() => document.getElementById('status').textContent.startsWith('Firmware'));
    // With a memory card, from the first instruction on.
    const status = text => page.waitForFunction(t => document.getElementById('status').textContent.includes(t), text, { timeout: 60000 });
    const files = () => page.locator('#files li').allTextContents();
    page.on('dialog', dialog => dialog.accept());
    await page.setInputFiles('#open-card', card);
    await status('test card.img');
    await page.click('#erase');
    await status('new phone');
    check(String(await files()) === 'note.txt 40 KB', 'the page lists the files on the card');
    const exact = async cycles => {
      await page.evaluate(cycles => { window.exact = null; send('exact', { cycles }); }, cycles);
      await page.waitForFunction(() => window.exact, null, { timeout: 600000 });
      return page.evaluate(() => window.exact);
    };
    const result = await exact(CYCLES);
    console.log(`       ${Math.round(result.instructions / result.ms / 1000)} million instructions a second`);
    check(result.cycles === CYCLES && result.instructions === instructions, `the same instructions as native after ${SECONDS} s (${result.instructions}, ${instructions})`);
    check(result.fingerprint === fingerprint, `the same memory and registers as native (${result.fingerprint}, ${fingerprint})`);
    check(hash(Buffer.from(await pixels(page))) === hash(expected), 'the same picture as native');
    await page.screenshot({ path: path.join(out, 'boot.png') });
    // A saved phone continues after a reload, from the same picture.
    await page.evaluate(() => send('resume'));
    await page.click('#save');
    await status('Saved');
    await page.reload();
    await status('Continued');
    // It ran on for a moment before it was saved, by at most a few seconds.
    const LATER = CYCLES + 5 * 96e6;
    const again = await exact(LATER);
    check(again.cycles === LATER && again.instructions > instructions, 'a saved phone continues after a reload');
    // The phone has its date and time, so it is at the idle screen, where OK opens the menu.
    const question = hash(Buffer.from(await pixels(page)));
    await page.keyboard.down('Enter');
    await exact(LATER + 96e6 * 0.1);
    await page.keyboard.up('Enter');
    await exact(LATER + 96e6 * 3);
    check(hash(Buffer.from(await pixels(page))) !== question, 'the OK key does something');
    const lit = () => page.evaluate(() => [document.body.style.getPropertyValue('--light'), document.getElementById('keys').className].join(' '));
    check(await lit() === '100% lit', 'which lights the screen and the keypad');
    await page.screenshot({ path: path.join(out, 'answered.png') });
    await exact(LATER + 96e6 * 28);
    check(await lit() === '55% ', 'and they go out by themselves');
    await page.fill('#battery-level', '40');
    await page.click('#charger');
    await exact(LATER + 96e6 * 33);
    check(await page.textContent('#battery-state') === '40 %, charger plugged in', 'the battery level and the charger can be set');
    check((await lit()).startsWith('100%'), 'and the phone lights up for its charger');
    await page.locator('#battery').screenshot({ path: path.join(out, 'battery.png') });
    await page.click('#charger');
    // The camera, first with a picture in front of it: red above, blue below.
    let at = LATER + 96e6 * 33;
    const tap = async (key, seconds = 1.3) => {
      await page.keyboard.down(key);
      await exact(at + 96e5);
      await page.keyboard.up(key);
      await exact(at += 96e6 * seconds);
    };
    // The network: a call in each direction, then no coverage, and a new name.
    const call = () => page.textContent('#network-state');
    // The name stands below the clock, which goes on.
    const lines = async (from, to) => hash(Buffer.from((await pixels(page)).slice(from * 240 * 3, to * 240 * 3)));
    await tap('Escape', 5);
    check(await call() === 'No call.' && await page.isHidden('#hang-up'), 'the phone has a network');
    const named = await lines(30, 44);
    await page.fill('#ring-number', '+1 555 0100');
    await page.click('#ring button');
    await exact(at += 96e6 * 5);
    check(await call() === 'Being called by +15550100.' && await page.isHidden('#answer') && await page.isHidden('#ring'), 'the page calls the phone');
    await page.screenshot({ path: path.join(out, 'called.png') });
    await tap('s', 2);
    check(await call() === 'In a call with +15550100.', 'the phone answers');
    await page.click('#hang-up');
    await exact(at += 96e6 * 4);
    check(await call() === 'No call.', 'and the page hangs up');
    for (const key of ['5', '5', '5', 's']) await tap(key, 0.6);
    await exact(at += 96e6 * 5);
    check(await call() === 'Calling 555, where it rings.' && await page.isVisible('#busy'), 'the phone calls the page');
    await page.screenshot({ path: path.join(out, 'calling.png') });
    await page.click('#answer');
    await exact(at += 96e6 * 2);
    check(await call() === 'In a call with 555.' && await page.isHidden('#answer'), 'which answers');
    await page.locator('#network').screenshot({ path: path.join(out, 'network.png') });
    await tap('Escape', 6);
    check(await call() === 'No call.', 'and the phone hangs up');
    // Texts in both directions; the first one looks like a part of the page, but must not become one.
    const texts = () => page.locator('#conversation li').evaluateAll(rows => rows.map(row => [row.className, row.querySelector('button').textContent, row.lastChild.textContent].join('|')));
    const markup = '<img src=x onerror="document.title=1"> <b>Hello</b> ☺';
    await page.fill('#text-from', 'Погода');
    await page.fill('#text-words', markup);
    await page.click('#text button:not([type])');
    await page.waitForFunction(() => !document.getElementById('text-problem').hidden);
    check((await texts()).length === 0 && await page.inputValue('#text-words') === markup, 'the page says why a text cannot go');
    await page.fill('#text-from', '+1 555 0100');
    await page.click('#text button:not([type])');
    await exact(at += 96e6 * 12);
    check(String(await texts()) === `|+1 555 0100|${markup}` && !(await page.textContent('#conversation')).includes('Waiting') && await page.locator('#conversation img, #conversation b').count() === 0, 'the phone takes a text');
    await page.screenshot({ path: path.join(out, 'text.png') });
    await page.evaluate(() => document.activeElement.blur());
    for (const key of ['Enter', 'Enter']) await tap(key, 3);
    await page.screenshot({ path: path.join(out, 'reply.png') });
    await tap('4', 2);
    await tap('Enter', 10);
    check((await texts())[1] === 'sent|+15550100|G', `and answers it ${(await texts())[1]}`);
    await page.locator('#network').screenshot({ path: path.join(out, 'texts.png') });
    await tap('Escape', 2);
    await tap('Escape', 5);
    // Email, whose subject the phone gives back in its answer.
    await page.fill('#text-from', 'anna@example.com');
    await page.fill('#text-subject', 'Plans (July)');
    await page.fill('#text-words', 'Hello');
    await page.click('#text button:not([type])');
    await exact(at += 96e6 * 12);
    await page.screenshot({ path: path.join(out, 'mail.png') });
    await page.evaluate(() => document.activeElement.blur());
    for (const key of ['Enter', 'Enter']) await tap(key, 3);
    await tap('4', 2);
    await tap('Enter', 10);
    check(String((await texts()).slice(2)) === '|anna@example.com|Plans [July]\nHello,sent|anna@example.com|RE: Plans [July]\nG', `the phone answers email ${(await texts()).slice(2)}`);
    await tap('Escape', 2);
    await tap('Escape', 5);
    await page.fill('#text-from', '+1 555 0100');
    check(await page.isHidden('#text-subject'), 'only email has a subject');
    // A picture for the phone: large, red above and blue below.
    const twoColours = await page.evaluate(async () => {
      const canvas = Object.assign(document.createElement('canvas'), { width: 1200, height: 900 }), context = canvas.getContext('2d');
      ['#f00', '#00f'].forEach((colour, i) => { context.fillStyle = colour; context.fillRect(0, i * 450, 1200, 450); });
      return canvas.toDataURL('image/png').split(',')[1];
    });
    await page.setInputFiles('#text-picture', { name: 'notes.txt', mimeType: 'text/plain', buffer: Buffer.from('words') });
    await status('notes.txt is not a picture');
    await page.setInputFiles('#text-picture', { name: 'photo.png', mimeType: 'image/png', buffer: Buffer.from(twoColours, 'base64') });
    await page.waitForSelector('#text-attached img');
    await page.click('#text button:not([type])');
    await page.waitForSelector('#text-attached', { state: 'hidden' });
    // Any longer, and the screen goes dark: the next key would only light it.
    await exact(at += 96e6 * 18);
    const pictures = () => page.locator('#conversation img').evaluateAll(all => Promise.all(all.map(async image => {
      await image.decode();
      return [image.naturalWidth, image.naturalHeight, image.closest('li').className].join(' ');
    })));
    check(String(await pictures()) === '640 480 ' && !(await page.textContent('#conversation')).includes('Waiting'), `the phone fetches a picture message ${await pictures()}`);
    await page.evaluate(() => document.activeElement.blur());
    await tap('Enter', 7);
    const colour = async y => [...(await pixels(page)).slice((y * 240 + 120) * 3, (y * 240 + 121) * 3)].map(v => v >> 7).join('');
    await page.locator('#main').screenshot({ path: path.join(out, 'picture.png') });
    check(await colour(90) === '100' && await colour(200) === '001', `and shows it ${await colour(90)} ${await colour(200)}`);
    // And one from it, with its camera.
    for (const key of ['Escape', 'Escape']) await tap(key, 1.5);
    for (const key of ['Enter', 'ArrowUp', 'Enter', 'Enter', 'Enter']) await tap(key, 3);
    for (const key of ['5', '5', '5', 'ArrowDown', '4']) await tap(key, 1);
    await tap('4', 3);
    await tap('ArrowDown', 2);
    await tap('Enter', 3);
    await tap('ArrowDown', 1);
    for (const key of ['Enter', 'Enter', 'Enter', 'Enter']) await tap(key, 7);
    await exact(at += 96e6 * 15);
    check((await texts())[5] === 'sent|555|H' && (await pictures())[1] === '360 480 sent', `a photo comes from the phone ${(await texts())[5]} ${(await pictures())[1]}`);
    const kept = page.waitForEvent('download');
    await page.click('#conversation .sent a');
    const keptPhoto = fs.readFileSync(await (await kept).path());
    check(keptPhoto.subarray(0, 3).toString('hex') === 'ffd8ff' && keptPhoto.length > 4000, 'and can be saved');
    await page.locator('#network').screenshot({ path: path.join(out, 'pictures.png') });
    await page.evaluate(() => document.activeElement.blur());
    await tap('Escape', 2);
    await tap('Escape', 5);
    check(await lines(30, 44) === named, 'and goes back to its idle screen');
    // A tune for it, half a second long.
    const tune = Buffer.alloc(44 + 8000);
    tune.write('RIFF'); tune.writeUInt32LE(8036, 4); tune.write('WAVEfmt ', 8);
    [[16, 4], [1, 2], [1, 2], [8000, 4], [16000, 4], [2, 2], [16, 2]].reduce((at, [n, size]) => tune.writeUIntLE(n, at, size), 16);
    tune.write('data', 36); tune.writeUInt32LE(8000, 40);
    for (let i = 0; i < 4000; i++) tune.writeInt16LE(Math.round(9000 * Math.sin(i * 2 * Math.PI * 440 / 8000)), 44 + 2 * i);
    await page.setInputFiles('#text-tune', { name: 'long.wav', mimeType: 'audio/wav', buffer: Buffer.concat([tune, Buffer.alloc(600 << 10)]) });
    await status('long.wav is too large');
    await page.setInputFiles('#text-tune', { name: 'notes.txt', mimeType: 'text/plain', buffer: Buffer.from('words') });
    await page.waitForSelector('#text-tune-attached span');
    await page.click('#text button:not([type])');
    await page.waitForFunction(() => /^Only pictures/.test(document.getElementById('text-problem').textContent));
    await page.click('#text-tune-attached button');
    check(await page.isHidden('#text-tune-attached') && await page.isHidden('#text-takes') && await page.isHidden('#text-problem'), 'the page refuses what is no tune, or too large');
    await page.setInputFiles('#text-tune', { name: 'My tune.wav', mimeType: 'audio/wav', buffer: tune });
    await page.waitForSelector('#text-tune-attached span');
    const takes = await page.textContent('#text-takes');
    await page.locator('#network').screenshot({ path: path.join(out, 'tune-to-send.png') });
    await page.click('#text button:not([type])');
    await page.waitForSelector('#text-tune-attached', { state: 'hidden' });
    await exact(at += 96e6 * 20);
    const row = page.locator('#conversation li').last();
    check(takes.includes('20 seconds') && await row.locator('audio').count() === 1 && (await row.textContent()).includes('Save My_tune.wav (8 KB)') && !(await page.textContent('#conversation')).includes('Waiting'), `the phone fetches a tune ${await row.textContent()}`);
    await page.locator('#network').screenshot({ path: path.join(out, 'tune.png') });
    await page.evaluate(() => document.activeElement.blur());
    await tap('Escape', 3);
    for (let i = 0; i < 3 && await lines(30, 44) !== named; i++) await tap('Escape', 3);
    await page.click('#network-on');
    await exact(at += 96e6 * 5);
    check(await call() === 'No coverage.' && await page.isHidden('#network-name') && await lines(30, 44) !== named, 'the network can be switched off');
    await page.click('#network-on');
    // The phone looks for it now and then.
    for (let i = 0; i < 12 && await lines(30, 44) !== named; i++) await exact(at += 96e6 * 5);
    check(await lines(30, 44) === named, 'and on again');
    await page.fill('#network-name', 'Test Net');
    await page.press('#network-name', 'Enter');
    await page.fill('#network-strength', '40');
    await page.evaluate(() => document.activeElement.blur());
    await exact(at += 96e6 * 12);
    // With its screen dark, the phone shows such news at the next key.
    await tap('Escape', 3);
    check(await lines(30, 44) !== named, 'and given another name');
    await page.screenshot({ path: path.join(out, 'renamed.png') });
    const flag = path.join(out, 'flag.png');
    fs.writeFileSync(flag, Buffer.from(await page.evaluate(() => {
      const canvas = Object.assign(document.createElement('canvas'), { width: 300, height: 300 });
      const context = canvas.getContext('2d');
      context.fillStyle = '#f00';
      context.fillRect(0, 0, 300, 150);
      context.fillStyle = '#00f';
      context.fillRect(0, 150, 300, 150);
      return canvas.toDataURL().split(',')[1];
    }), 'base64'));
    await page.setInputFiles('#camera-picture', flag);
    await page.waitForFunction(() => document.getElementById('camera-state').textContent.includes('flag.png'));
    // With a network, the first key only hides its name.
    await tap('Escape');
    for (const key of ['Enter', 'ArrowDown', 'ArrowLeft', 'Enter', 'ArrowDown', 'ArrowDown', 'Enter']) await tap(key);
    await tap('Enter', 4);
    check(await colour(100) === '100' && await colour(230) === '001', 'the camera sees a picture given to the page');
    await page.screenshot({ path: path.join(out, 'camera.png') });
    const seen = hash(Buffer.from(await pixels(page)));
    await page.click('#webcam');
    await page.waitForFunction(() => document.getElementById('camera-state').textContent.includes('webcam'));
    await page.evaluate(() => send('resume'));
    await page.waitForTimeout(4000);
    check(hash(Buffer.from(await pixels(page))) !== seen, 'and a webcam');
    await page.screenshot({ path: path.join(out, 'webcam.png') });
    await page.click('#landscape');
    check(await page.isVisible('#webcam'), 'which can be turned off again');
    // The voice recorder, first with a file: a tone of 1 kHz.
    at = (await exact(0)).cycles;
    await tap('Escape');
    await tap('Escape', 3);
    for (const key of ['Enter', 'ArrowDown', 'ArrowLeft', 'Enter', 'ArrowDown', 'ArrowDown', 'Enter', 'ArrowDown', 'ArrowDown', 'ArrowDown']) await tap(key);
    await tap('Enter', 3);
    const listening = () => page.evaluate(() => document.getElementById('microphone').classList.contains('listening'));
    const tone = path.join(out, 'tone.wav');
    const wave = Buffer.alloc(44 + 48000 * 8 * 2);
    wave.write('RIFF');
    wave.writeUInt32LE(wave.length - 8, 4);
    wave.write('WAVEfmt ', 8);
    [[16, 4], [1, 2], [1, 2], [48000, 4], [96000, 4], [2, 2], [16, 2]].reduce((to, [value, size]) => wave.writeUIntLE(value, to, size), 16);
    wave.write('data', 36);
    wave.writeUInt32LE(wave.length - 44, 40);
    for (let i = 0; i < 48000 * 8; i++) wave.writeInt16LE(12000 * Math.sin(i * Math.PI / 24), 44 + i * 2);
    fs.writeFileSync(tone, wave);
    await page.setInputFiles('#microphone-file', tone);
    await page.waitForFunction(() => document.getElementById('microphone-state').textContent.includes('tone.wav'));
    check(!await listening(), 'the phone does not listen before it records');
    // From here on the test gets the sound, in place of the page's loudspeaker.
    await page.evaluate(() => {
      const { port1, port2 } = new MessageChannel();
      port1.onmessage = ({ data }) => window.heard?.push(Array.from(new Int16Array(data), v => v / 32768));
      send('speaker', { port: port2 }, [port2]);
    });
    // How loud the phone plays its last recording, and how much of that is the tone.
    const played = async () => {
      await tap('q');
      await page.waitForTimeout(200);
      await page.evaluate(() => { window.heard = []; });
      await tap('Enter', 5);
      await page.waitForTimeout(200);
      return page.evaluate(() => {
        const sound = window.heard.flat().filter((_, i) => i % 2 === 0).slice(48000 * 1.5, 48000 * 3.5);
        let x = 0, y = 0, all = 0;
        sound.forEach((v, i) => {
          x += v * Math.cos(i * Math.PI / 24);
          y += v * Math.sin(i * Math.PI / 24);
          all += v * v;
        });
        return { loud: Math.sqrt(all / sound.length), tone: 2 * (x * x + y * y) / sound.length / all };
      });
    };
    await tap('Enter', 4);
    check(await listening(), 'the voice recorder listens');
    await page.screenshot({ path: path.join(out, 'recording.png') });
    await tap('Enter', 3);
    check(!await listening(), 'until it is stopped');
    const file = await played();
    check(file.tone > 0.9, `and the phone plays the tone it recorded (${JSON.stringify(file)})`);
    // Chromium's pretend microphone beeps once a second; it needs the phone to run by the clock.
    await tap('e');
    await tap('e', 3);
    await page.click('#use-microphone');
    await page.waitForFunction(() => document.getElementById('microphone-state').textContent.includes('yours'));
    await page.evaluate(() => document.activeElement.blur());
    await tap('Enter', 0.5);
    await page.evaluate(() => send('resume'));
    await page.waitForTimeout(5000);
    at = (await exact(0)).cycles;
    check(await listening(), 'the voice recorder listens again');
    await tap('Enter', 3);
    const beeps = await played();
    check(beeps.loud > 0.003 && beeps.tone < 0.9, `and what a microphone hears (${JSON.stringify(beeps)})`);
    await page.locator('#microphone').screenshot({ path: path.join(out, 'microphone.png') });
    await page.click('#silence');
    check(await page.isVisible('#use-microphone') && await page.isHidden('#silence'), 'which can be turned off again');
    // The phone's browser, with a file of the page's visitor.
    const site = path.join(out, 'site');
    fs.mkdirSync(path.join(site, 'sub'), { recursive: true });
    fs.writeFileSync(path.join(site, 'index.html'), '<html><body><table width="100%" bgcolor="#00ff00"><tr><td>Hello</td></tr></table></body></html>');
    fs.writeFileSync(path.join(site, 'sub', 'b.txt'), 'b');
    fs.writeFileSync(path.join(site, '.hidden'), 'no');
    await page.setInputFiles('#share-folder', site);
    await page.waitForFunction(() => document.querySelectorAll('#shared li').length === 2);
    check(String(await page.locator('#shared li').allTextContents()) === 'index.html 1 KB,sub/b.txt 1 KB', `the page lists the files for the phone's browser: ${await page.locator('#shared li').allTextContents()}`);
    await page.locator('#internet').screenshot({ path: path.join(out, 'internet.png') });
    await tap('Escape', 3);
    await page.evaluate(() => press('browser', true));
    await exact(at + 96e5);
    await page.evaluate(() => press('browser', false));
    await exact(at += 96e6 * 25);
    await page.locator('#main').screenshot({ path: path.join(out, 'start page.png') });
    await tap('Enter', 12);
    const green = (await pixels(page)).filter((_, i, all) => i % 3 === 0 && all[i] < 16 && all[i + 1] > 240 && all[i + 2] < 16).length;
    check(green > 2000, `the phone opens a file of this computer in its browser (${green})`);
    await page.locator('#main').screenshot({ path: path.join(out, 'own page.png') });
    await page.click('#unshare');
    await page.waitForFunction(() => document.getElementById('shared').hidden);
    await tap('Escape', 5);
    // The Restart button keeps the flash and starts at the beginning.
    await page.click('#restart');
    await status('The phone is on');
    const idle = hash(Buffer.from(await pixels(page)));
    await exact(at + 96e6 * 40);
    check(hash(Buffer.from(await pixels(page))) !== idle, 'the phone restarts');
    await page.screenshot({ path: path.join(out, 'restarted.png') });
    // Files from the computer, and back.
    const photo = path.join(out, 'answered.png');
    const game = path.join(out, 'game.jar');
    fs.writeFileSync(game, 'not a real program');
    await page.setInputFiles('#add-files', [photo, game]);
    await status('2 files added');
    await page.reload();
    await status('Continued');
    check((await files()).some(name => name.startsWith('Images/answered.png')), 'an added file is there after a reload');
    check((await files()).some(name => name.startsWith('Games/game.jar')), 'and a program went to the games');
    const download = page.waitForEvent('download');
    await page.click('#files button:has-text("answered.png")');
    check(fs.readFileSync(await (await download).path()).equals(fs.readFileSync(photo)), 'and comes back as it was');
    await page.click('#move-card');
    await status('without');
    const image = page.waitForEvent('download');
    await page.click('#export-card');
    fs.copyFileSync(await (await image).path(), `${card}.saved`);
    check(execFileSync(bb5, ['card', 'list', `${card}.saved`], { encoding: 'utf8' }).includes('answered.png'), 'the saved card image can be read');
    await page.screenshot({ path: path.join(out, 'card.png'), fullPage: true });
    // Contacts from the computer, and back.
    const people = () => page.locator('#contacts li').allTextContents();
    await page.setInputFiles('#import-contacts', contacts);
    await status('2 contacts added');
    check(await page.locator('#status').textContent().then(text => text.includes('No Number')), 'the page says who was left out');
    await page.fill('#contact-name', 'Zoë with a very long name');
    await page.fill('#contact-number', '555 0102');
    await page.click('#contact button');
    await status('Zoë with a very.');
    await page.reload();
    await status('Continued');
    check(String(await people()) === ['Ann Example+15550100123Remove', 'Zoë with a very5550102Remove', 'Анна Иванова5550101Remove'].join(), `contacts are there after a reload: ${await people()}`);
    await page.click('#contacts li:has-text("Zoë") button');
    await status('removed');
    const saved = page.waitForEvent('download');
    await page.click('#export-contacts');
    execFileSync(bb5, ['sim', 'import', sim, await (await saved).path()]);
    check(execFileSync(bb5, ['sim', 'list', sim], { encoding: 'utf8' }) === '   1 Ann Example        +15550100123\n   2 Анна Иванова       5550101\n', 'and come back as they went in');
    await page.click('#move-sim');
    await status('without its SIM');
    await page.reload();
    await status('Continued');
    check((await page.locator('#sim-state').textContent()).startsWith('Taken out, 2'), 'the SIM card stays out');
    await page.screenshot({ path: path.join(out, 'sim.png'), fullPage: true });
    await page.setViewportSize({ width: 380, height: 800 });
    check(await page.inputValue('#network-name') === 'Test Net' && await page.inputValue('#network-strength') === '40', 'the network is kept with the phone');
    check((await texts()).length === 7 && (await pictures()).length === 2 && await page.locator('#conversation audio').count() === 1, 'and so are the texts, pictures and tunes');
    await page.click('#clear-texts');
    await page.waitForFunction(() => document.getElementById('conversation').hidden);
    check((await texts()).length === 0, 'until they are cleared');
    check(await page.evaluate(() => document.documentElement.scrollWidth <= innerWidth), 'the page fits a phone screen');
    await page.screenshot({ path: path.join(out, 'narrow.png'), fullPage: true });
    check(errors.length === 0, `no script errors ${errors.join()}`);
  } finally {
    await browser.close();
    server.close();
  }
  console.log(`Screenshots are in ${out}`);
})().catch(error => {
  console.error(error);
  process.exit(1);
});
