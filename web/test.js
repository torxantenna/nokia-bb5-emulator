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
    await tap('Escape', 5);
    for (const key of ['Enter', 'ArrowDown', 'ArrowLeft', 'Enter', 'ArrowDown', 'ArrowDown', 'Enter']) await tap(key);
    await tap('Enter', 4);
    const colour = async y => [...(await pixels(page)).slice((y * 240 + 120) * 3, (y * 240 + 121) * 3)].map(v => v >> 7).join('');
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
