// Drive the real Windows WebView2 application, with only throwaway input files.
// node scripts/qa/desktop-windows.mjs <app.exe> <tauri-driver.exe> <msedgedriver.exe> <out>
import assert from 'node:assert/strict';
import { spawn, execFileSync } from 'node:child_process';
import { once } from 'node:events';
import { mkdir, mkdtemp, copyFile, writeFile, readFile, stat } from 'node:fs/promises';
import { createServer } from 'node:net';
import { tmpdir } from 'node:os';
import { basename, join, resolve } from 'node:path';
import { deflateSync } from 'node:zlib';
import { setTimeout as delay } from 'node:timers/promises';

const [appArg, driverArg, edgeArg, outputArg] = process.argv.slice(2);
assert(appArg && driverArg && edgeArg && outputArg && process.platform === 'win32');
const app = resolve(appArg);
const out = resolve(outputArg);
await mkdir(out, { recursive: true });
const scratch = await mkdtemp(join(tmpdir(), 'ccmp-webdriver-'));
const env = { ...process.env, WEBVIEW2_USER_DATA_FOLDER: join(scratch, 'profile') };
const passed = [];
const failed = [];
const savedComparisonCase = 'three-way merge, saved comparison and recent list';
const savedComparisonOnly = process.argv.slice(6).includes('--saved-comparison-only');

async function port() {
  const socket = createServer().listen(0, '127.0.0.1');
  await once(socket, 'listening');
  const { port } = socket.address();
  socket.close();
  await once(socket, 'close');
  return port;
}
const address = 'http://127.0.0.1:' + await port();
const driver = spawn(resolve(driverArg), ['--port', address.split(':').at(-1), '--native-port', String(await port()), '--native-driver', resolve(edgeArg)], {
  cwd: scratch, env, stdio: ['ignore', 'ignore', 'pipe'], windowsHide: true,
});
let logs = '';
driver.stderr.on('data', (data) => { logs = (logs + data.toString()).slice(-20_000); });
const driverExit = once(driver, 'exit');
let session = '';

async function raw(method, path, body) {
  const response = await fetch(address + path, {
    method, headers: { 'Content-Type': 'application/json' },
    body: body === undefined ? undefined : JSON.stringify(body), signal: AbortSignal.timeout(45_000),
  });
  const parsed = await response.json();
  if (!response.ok || parsed.value?.error) throw new Error(parsed.value?.message ?? JSON.stringify(parsed));
  return parsed.value;
}
const wd = (method, path, body) => raw(method, '/session/' + session + path, body);
const js = (script, ...args) => wd('POST', '/execute/sync', { script, args });
const text = (selector) => js('return document.querySelector(arguments[0])?.textContent ?? null', selector);
async function until(fn, label, timeout = 12_000) {
  const start = Date.now();
  while (Date.now() - start < timeout) {
    const answer = await fn();
    if (answer) return answer;
    await delay(35);
  }
  throw new Error('Timed out: ' + label);
}
const visible = (selector) => until(() => js('return !!document.querySelector(arguments[0])', selector), selector);
async function click(selector) {
  await visible(selector);
  const element = await wd('POST', '/element', { using: 'css selector', value: selector });
  await wd('POST', '/element/' + element['element-6066-11e4-a52e-4f735466cecf'] + '/click', {});
}
async function byText(selector, value) {
  await until(() => js('return Array.from(document.querySelectorAll(arguments[0])).some(node => node.textContent.trim() === arguments[1] && node.getClientRects().length)', selector, value), value);
  await js('Array.from(document.querySelectorAll(arguments[0])).find(node => node.textContent.trim() === arguments[1] && node.getClientRects().length).click()', selector, value);
}
async function select(selector, value) {
  await visible(selector);
  await js('const el = document.querySelector(arguments[0]); el.value=arguments[1]; el.dispatchEvent(new Event("change",{bubbles:true}));', selector, value);
}
async function input(selector, keys) {
  await click(selector);
  const element = await wd('POST', '/element', { using: 'css selector', value: selector });
  await wd('POST', '/element/' + element['element-6066-11e4-a52e-4f735466cecf'] + '/value', { text: keys });
}
async function key(values) {
  const actions = [];
  for (const value of values) actions.push({ type: 'keyDown', value });
  for (const value of [...values].reverse()) actions.push({ type: 'keyUp', value });
  await wd('POST', '/actions', { actions: [{ type: 'key', id: 'keyboard', actions }] });
}
async function ipc(command, args = {}) {
  const result = await wd('POST', '/execute/async', {
    script: 'const done=arguments[arguments.length-1];window.__TAURI_INTERNALS__.invoke(arguments[0],arguments[1]).then(result=>done({result})).catch(error=>done({error}));',
    args: [command, args],
  });
  if ('error' in result) throw new Error(JSON.stringify(result.error));
  return result.result;
}
async function launch(paths, cwd = scratch) {
  const next = spawn(app, paths, { cwd, env, windowsHide: true, stdio: 'ignore' });
  let exited = false;
  const finished = once(next, 'exit').then(([status]) => { exited = true; return status; });
  try {
    const status = await Promise.race([finished, delay(5000, null)]);
    assert.equal(status, 0, 'second instance should hand paths to the existing window');
  } finally {
    if (!exited) next.kill();
  }
}
async function screenshot(name) {
  const bytes = Buffer.from(await wd('GET', '/screenshot'), 'base64');
  await writeFile(join(out, name + '.png'), bytes);
}
async function drop(slot, paths) {
  const position = await js(`const r=document.querySelector('[data-home-slot="'+arguments[0]+'"]').getBoundingClientRect();
    return {x:Math.round((r.left+r.width/2)*devicePixelRatio),y:Math.round((r.top+r.height/2)*devicePixelRatio)}`, slot);
  await ipc('plugin:event|emit_to', {target:{kind:'Window',label:'main'},event:'tauri://drag-drop',payload:{paths,position}});
}
async function step(name, fn) {
  if (savedComparisonOnly && name !== savedComparisonCase) return;
  try { await fn(); passed.push(name); console.log('PASS ' + name); }
  catch (error) {
    failed.push({ name, error: String(error) });
    console.error('FAIL ' + name + ': ' + error);
    await screenshot('failed-' + failed.length).catch(() => {});
  }
}
async function file(name, body) {
  const path = join(scratch, name);
  await writeFile(path, body);
  return path;
}
async function pair(prefix, first, second) {
  return Promise.all([file(prefix + '-left.txt', first), file(prefix + '-right.txt', second)]);
}
function git(repo, args) {
  return execFileSync('git', ['-C', repo, ...args], { windowsHide: true, encoding: 'utf8' });
}
function hg(repo, args) {
  return execFileSync('hg', ['--cwd', repo, ...args], { windowsHide: true, encoding: 'utf8' });
}
function png(red, width = 1, height = 1) {
  function chunk(type, data) {
    const content = Buffer.concat([Buffer.from(type), data]);
    let crc = 0xffffffff;
    for (const byte of content) {
      crc ^= byte;
      for (let j = 0; j < 8; j++) crc = (crc >>> 1) ^ ((crc & 1) ? 0xedb88320 : 0);
    }
    const a = Buffer.alloc(4); a.writeUInt32BE(data.length);
    const b = Buffer.alloc(4); b.writeUInt32BE((crc ^ 0xffffffff) >>> 0);
    return Buffer.concat([a, content, b]);
  }
  const header = Buffer.from([0,0,0,1,0,0,0,1,8,6,0,0,0]);
  header.writeUInt32BE(width, 0);
  header.writeUInt32BE(height, 4);
  const pixels = Buffer.alloc(height * (1 + 4 * width));
  for (let row = 0; row < height; row++) {
    const start = row * (1 + 4 * width) + 1;
    pixels.fill(Buffer.from([red,64,64,255]), start, start + 4 * width);
  }
  return Buffer.concat([Buffer.from('89504e470d0a1a0a','hex'), chunk('IHDR',header), chunk('IDAT',deflateSync(pixels)),chunk('IEND',Buffer.alloc(0))]);
}

try {
  await until(() => raw('GET', '/status').catch(() => null), 'tauri-driver');
  const info = await raw('POST', '/session', { capabilities: {
    alwaysMatch: { 'tauri:options': { application: app } }, firstMatch: [{}],
  } });
  session = info.sessionId;
  await visible('.start-surface');
  await wd('POST','/window/rect',{width:1440,height:900});
  // The browser locale is independent of the app's Windows data directory.
  await js('localStorage.setItem("ccmp.locale","en"); localStorage.setItem("ccmp.viewOptions",JSON.stringify({theme:"light"})); location.reload()');
  await until(() => text('.start-header h1').then((title) => title === 'Start a comparison'), 'English home');
  await step('home presents all three inputs immediately', async () => {
    assert.equal(await js('return document.querySelectorAll("[data-home-slot]").length'), 3);
    await screenshot('home-light-en');
  });

  const files = await pair('edit', 'alpha\nbeta\ngamma\n', 'alpha\nright\ngamma\n');
  if (process.env.CCMP_TAURI_QA_DIR) {
    await step('home shell filters follow the retained slot', async () => {
      await js("return window.__TAURI_INTERNALS__.invoke('background_qa_frame', {phase:'home',data:{}})");
      const {pid} = JSON.parse(await readFile(join(process.env.CCMP_TAURI_QA_DIR,'home-ready.json'),'utf8'));
      async function checkFilter(slot, filter) {
        await js('document.querySelector(arguments[0]).click()', `[data-home-slot="${slot}"] .start-pickers button`);
        execFileSync('python', ['-B', join(import.meta.dirname, 'native-home.py'), '--check-shell-filter',
          String(pid), join(out, 'dialog-filter.json'), filter], {timeout:15000, windowsHide:true});
      }
      for (const [name, filter] of [['package.TGZ','Archive'], ['photo.PNG','Images']]) {
        await drop(1,[await file(name,'header')]);
        await until(() => text('[data-home-slot="1"] .start-slot-name').then(s => s === name), name);
        await checkFilter(2, filter);
        await checkFilter(1, 'All Files');
        assert.equal(await text('[data-home-slot="1"] .start-slot-name'), name);
      }
      await click('[data-home-slot="1"] .start-remove');
    });
  }
  const other = await pair('other', 'AAA\n', 'BBB\n');
  const leftEditor = '.pane[data-side="left"] .cm-content';
  await step('home mode changes keep the first input and reject incompatible drops', async () => {
    const sample = await pair('home-mode', 'left bytes', 'right bytes');
    await byText('.start-modes button','Images');
    await drop(1,[sample[0]]);
    await visible('.home-error');
    assert.equal(await text('[data-home-slot="1"] .start-path'),null);
    await byText('.start-modes button','Auto');
    await drop(1,[sample[0]]);
    await until(() => text('[data-home-slot="1"] .start-path').then(s => s === sample[0]), 'middle input');
    await byText('.start-modes button','Images');
    await visible('.home-error');
    assert.equal(await text('.start-modes button[aria-pressed="true"]'),'Auto');
    await byText('.start-modes button','Hex');
    assert.equal(await text('[data-home-slot="1"] .start-path'),sample[0]);
    await drop(2,[sample[1]]);
    await visible('.hex-bytes');
    await click('.tab-new');
  });
  await step('an alias cannot occupy a second home slot', async () => {
    const nested = join(scratch, 'aliases');
    await mkdir(nested);
    const source = await file('路径.txt', 'first file');
    const alias = nested + '/../' + basename(source);
    await drop(1, [alias]);
    await until(() => text('[data-home-slot="1"] .start-path').then(value => value === alias), 'original spelling');
    for (const duplicate of [source, source.toUpperCase().replaceAll('\\','/')]) {
      await drop(2, [duplicate]);
      await until(() => text('.home-error').then(value => value?.includes('already in another slot')), 'duplicate rejected');
      assert.equal(await text('[data-home-slot="1"] .start-path'), alias);
      assert.equal(await text('[data-home-slot="2"] .start-path'), null);
    }
    await drop(2, [files[1]]);
    await until(() => text(leftEditor).then(value => value === 'first file'), 'valid second file opens');
    await click('.tab-new');
    await drop(0, [source, alias]);
    await until(() => text('.home-error').then(value => value?.includes('already in another slot')), 'duplicate batch rejected');
    assert.equal(await js('return document.querySelectorAll("[data-home-slot] .start-path").length'), 0);
    assert.equal(await readFile(source, 'utf8'), 'first file');
    const distinct = ['İ.txt', 'i\u0307.txt'].map(name => join(scratch, name));
    for (const [index, path] of distinct.entries()) {
      await writeFile(path, String(index), {flag:'wx'});
    }
    await drop(0, distinct);
    await until(() => text(leftEditor).then(value => value === '0'), 'distinct UTF-16 file names accepted');
    assert.equal(await text('.pane[data-side="right"] .cm-content'), '1');
    await click('.tab-new');
  });
  await step('home accepts middle and right inputs and preserves the first choice on a batch drop', async () => {
    const inputs = await Promise.all(['local','result','remote'].map(name => file(name+'.txt', name+' content')));
    const hasInput = (slot, name) => until(() => text(`[data-home-slot="${slot}"] .start-slot-name`).then(s => s === name+'.txt'), name);
    await drop(2,[inputs[2]]);
    await hasInput(2,'remote');
    await drop(1,[inputs[1]]);
    await until(() => text(leftEditor).then(s => s === 'result content'), 'pair starting in the middle');
    assert.equal(await text('.pane[data-side="right"] .cm-content'),'remote content');
    await byText('.segmented button','3-way');
    await hasInput(1,'result');
    await hasInput(2,'remote');
    await drop(0,[inputs[0]]);
    await until(() => text('.pane[data-side="merged"] .cm-content').then(s => s === 'result content'), 'third file added after opening the pair');
    await click('.tab-new');
    await drop(1,[inputs[1]]);
    await hasInput(1,'result');
    await drop(1,[inputs[0],inputs[2]]);
    for (const [side, name] of [['local','local'],['merged','result'],['remote','remote']]) {
      await until(() => text(`.pane[data-side="${side}"] .cm-content`).then(s => s === name+' content'), side+' merge pane');
    }
  });
  await step('a folder in the middle locks the input type and a third folder opens automatically', async () => {
    await click('.tab-new');
    const roots = await Promise.all([0,1,2].map(i => mkdtemp(join(scratch,'slot'+i+'-'))));
    await drop(1,[roots[1]]);
    await until(() => js('return document.querySelector(\'[data-home-slot="0"] .start-pickers button\')?.disabled === true'), 'folder locks the left file picker');
    await drop(2,[files[1]]);
    await visible('.home-error');
    assert.equal(await text('[data-home-slot="1"] .start-slot-name'), basename(roots[1]));
    await drop(1,[roots[0], roots[2]]);
    await until(() => js('return document.querySelector(".root-chip")?.title === arguments[0]', roots.join('\n')), 'all three folders opened in visual order');
  });
  await step('explicit text and hex modes open raw files with recognized extensions', async () => {
    const manifest = await file('raw.meldcmp','原始配置');
    for (const [mode, other] of [['Text','note.png'],['Hex','data.zip']]) {
      await click('.tab-new');
      await byText('.start-modes button',mode);
      await drop(0,[manifest,await file(other,'另一文件')]);
      if (mode === 'Text') {
        await until(() => text(leftEditor).then(s => s === '原始配置'), 'manifest as text');
        assert.equal(await text('.pane[data-side="right"] .cm-content'),'另一文件');
      } else {
        await visible('.hex-bytes');
        const row = await text('.hex-bytes');
        assert.ok(row.toUpperCase().replace(/\s+/g,'').startsWith(Buffer.from('原始配置').toString('hex').toUpperCase()));
      }
    }
  });
  await step('promoting a raw text pair retains its decoder and lock in the merge', async () => {
    const left = await file('merge-local.png', 'local');
    const right = await file('merge-remote.zip', Buffer.from([0xd6,0xd0,0xce,0xc4]));
    const merged = await file('merge-result.meldcmp', 'result');
    await click('.tab-new');
    await byText('.start-modes button','Text');
    await drop(0, [left, right]);
    const remotePane = '.pane[data-side="right"]';
    await select(remotePane + ' select[aria-label="Text encoding"]', 'EUC-CN');
    await until(() => text(remotePane + ' select[aria-label="Text encoding"] option:checked').then(s => s === 'GB2312'), 'strict GB2312 source');
    await until(() => text(remotePane + ' .cm-content').then(s => s === '中文'), 'decoded source');
    await click(remotePane + ' button[aria-label="Lock"]');
    await visible(remotePane + ' button[aria-label="Make writable"]');
    await byText('.segmented button','3-way');
    await drop(1,[merged]);
    for (const [side, value] of [['local','local'],['merged','result'],['remote','中文']]) {
      await until(() => text(`.pane[data-side="${side}"] .cm-content`).then(s => s === value), side + ' raw merge input');
    }
    assert.equal(await text('.pane[data-side="remote"] select[aria-label="Text encoding"] option:checked'), 'GB2312');
    await visible('.pane[data-side="remote"] button[aria-label="Make writable"]');
    assert.deepEqual(await readFile(right), Buffer.from([0xd6,0xd0,0xce,0xc4]));
  });
  await step('text navigation, search, tab state and undo', async () => {
    await launch(files);
    await until(() => text(leftEditor).then((value) => value?.includes('alpha')), 'text editors');
    await click('button[aria-label="Next change"]');
    await byText('.actionbar button', 'Differences');
    await visible('.changes-navigator .change-item');
    await click('.changes-navigator button[aria-label="Close"]');
    await click(leftEditor);
    await key(['\uE009', '\uE011']); // Control+Home
    await input(leftEditor, 'QA');
    await visible('.pane[data-side="left"] .dirty-dot');
    await until(() => text(leftEditor).then((value) => value?.includes('QA')), 'edit text');
    const relaunchDir = await mkdtemp(join(scratch, 'relative-'));
    const relativeNames = other.map((path) => basename(path));
    await Promise.all(other.map((path, i) => copyFile(path, join(relaunchDir, relativeNames[i]))));
    await launch(relativeNames, relaunchDir);
    await until(() => text(leftEditor).then((value) => value?.includes('AAA')), 'other tab');
    await click('.tab-item:not(.tab-active)[title*="edit-left"] .tab-label');
    await until(() => text(leftEditor).then((value) => value?.includes('QA')), 'retained edit');
    await click(leftEditor);
    await key(['\uE009', 'z']);
    await until(() => text(leftEditor).then((value) => value && !value.includes('QA')), 'undo after tab switch');
    await key(['\uE009','\uE008','f']);
    await input('.find-input', 'alpha');
    await until(() => text('.find-count').then((value) => value?.endsWith('/ 2')), 'two-pane search');
    await key(['\uE00C']);
    await screenshot('text-light-en');
  });

  await step('stale save dialog keeps editor and original file', async () => {
    await click(leftEditor);
    await input(leftEditor, 'LOCAL');
    await writeFile(files[0], 'outside\n');
    await click('.pane[data-side="left"] button[aria-label="Save this file"]');
    await until(() => text('dialog').then((value) => value?.includes('changed on disk')), 'stale save guard');
    assert.equal(await readFile(files[0], 'utf8'), 'outside\n');
    assert.match(await text(leftEditor), /LOCAL/);
    await byText('dialog button', 'Cancel');
    await click('.pane[data-side="left"] button[aria-label="Reload from disk"]');
    await byText('.close-prompt button', 'Discard changes');
    await until(() => text(leftEditor).then((value) => value?.includes('outside')), 'reload preserved disk text');
    await input(leftEditor, 'SAFE');
    await click('.pane[data-side="left"] button[aria-label="Save this file"]');
    await until(async () => (await readFile(files[0], 'utf8')).includes('SAFE'), 'normal save');
  });

  const blockArrow = (index, direction) => `.change-gutter[data-between="left-right"] .change-copy[data-change-index="${index}"][data-direction="${direction}"]`;
  await step('unequal replacements paint the extra word and align the following text', async () => {
    for (const extra of ['left', 'right']) {
      const panes = ['left', 'right'].map(side =>
        ['IME-' + side.toUpperCase(), ...(side === extra ? ['你好'] : []), 'anchor'].join('\n'));
      await launch(await pair('word-color-' + extra, ...panes));
      const evidence = await until(() => js(`
        const panes = ['left','right'].map(side => [...document.querySelectorAll('.pane[data-side="'+side+'"]')]
          .find(p => p.getClientRects().length));
        if (panes.some(p => !p)) return null;
        const anchors = panes.map(p => [...p.querySelectorAll('.cm-line')].find(l => l.textContent === 'anchor'));
        const words = panes.map((p,i) => [...p.querySelectorAll(i ? '.ccmp-word-ins' : '.ccmp-word-del')]);
        const extra = arguments[0] === 'left' ? 0 : 1;
        const mark = words[extra].find(el => el.textContent === '你好');
        if (!mark || anchors.some(a => !a) || words[1-extra].some(el => el.textContent === '你好')) return null;
        const tops = anchors.map(a => a.getBoundingClientRect().top);
        if (Math.abs(tops[0]-tops[1]) > 1) return null;
        const {left,top,width,height} = mark.getBoundingClientRect();
        return {left,top,width,height,viewport:innerWidth};
      `, extra), 'aligned anchor and colored Chinese word on ' + extra);
      const encoded = await wd('GET', '/screenshot');
      await writeFile(join(out, 'word-color-' + extra + '.png'), Buffer.from(encoded, 'base64'));
      const shift = await wd('POST', '/execute/async', {
        script: `
          const [encoded, box, done] = arguments;
          const image = new Image();
          image.onerror = () => done(null);
          image.onload = () => {
            const canvas = document.createElement('canvas');
            canvas.width = image.width; canvas.height = image.height;
            const ctx = canvas.getContext('2d'); ctx.drawImage(image,0,0);
            const scale = image.width / box.viewport;
            const x = Math.ceil(box.left * scale), y = Math.ceil(box.top * scale);
            const w = Math.floor(box.width * scale)-1, h = Math.floor(box.height * scale)-1;
            const pixels = ctx.getImageData(x,y,w,h).data;
            const after = ctx.getImageData(x+w+4,y,1,h).data;
            const shifts = [];
            for (let i=0; i<w*h; i++) {
              const row = 4*Math.floor(i/w);
              shifts.push(pixels[4*i]-pixels[4*i+1]-(after[row]-after[row+1]));
            }
            shifts.sort((a,b)=>a-b);
            done(shifts[Math.floor(shifts.length/2)]);
          };
          image.src = 'data:image/png;base64,'+encoded;`,
        args: [encoded,evidence],
      });
      assert.ok(extra === 'left' ? shift >= 32 : shift <= -32, extra + ' inline color shift ' + shift);
    }
  });
  const waitArrows = () => until(() => js('return !!document.querySelector(".change-copy:not(:disabled)") && !document.querySelector(".change-gutter[aria-busy=true]")'), 'current change actions');
  await step('inline block copy targets the clicked change, supports undo and respects read-only', async () => {
    const a='head\nleft-A\nkeep-1\nleft-B\nkeep-2\nleft-C\ntail\n';
    const b='head\nright-A\nkeep-1\nright-B\nkeep-2\nright-C\ntail\n';
    const paths=await pair('inline-blocks',a,b);
    await launch(paths);
    await visible(blockArrow(2,'leftToRight'));
    await waitArrows();
    await click('button[aria-label="Next change"]'); // Select block 1, then act on block 2.
    await click('.pane[data-side="right"] button[aria-label="Lock"]');
    await until(()=>js('return [...document.querySelectorAll(".copy-leftToRight")].every(el=>el.disabled)'), 'read-only target disables forward arrows');
    assert.equal(await js('return !!document.querySelector(".copy-rightToLeft:not(:disabled)")'),true);
    await click('.pane[data-side="right"] button[aria-label="Make writable"]');
    await waitArrows();
    await click(blockArrow(1,'leftToRight'));
    await until(()=>text('.pane[data-side="right"] .cm-content').then(s=>s?.includes('left-B')), 'second block copied');
    assert.match(await text('.pane[data-side="right"] .cm-content'),/right-A/);
    assert.match(await text('.pane[data-side="right"] .cm-content'),/right-C/);
    await key(['\uE009','z']);
    await until(()=>text('.pane[data-side="right"] .cm-content').then(s=>s?.includes('right-B')), 'inline copy undo');
    await waitArrows();
    await click(blockArrow(1,'leftToRight'));
    await click('.pane[data-side="right"] button[aria-label="Save this file"]');
    await until(async()=>await readFile(paths[1],'utf8')===b.replace('right-B','left-B'), 'only clicked block reached disk');
    await waitArrows();
    await click(blockArrow(1,'rightToLeft')); // The remaining block 2 is C.
    await click('.pane[data-side="left"] button[aria-label="Save this file"]');
    await until(async()=>await readFile(paths[0],'utf8')===a.replace('left-C','right-C'),'reverse inline copy');
    await screenshot('inline-block-arrows-light-en');
    const stale=await pair('inline-stale','head\nleft-1\nsep\nleft-2\n','head\nright-1\nsep\nright-2\n');
    await launch(stale);
    await waitArrows();
    await js('const b=document.querySelector(arguments[0]); b.click(); b.click();',blockArrow(0,'leftToRight'));
    await until(()=>text('.pane[data-side="right"] .cm-content').then(s=>s?.includes('left-1')), 'first click applied');
    assert.match(await text('.pane[data-side="right"] .cm-content'),/right-2/);
  });

  await step('inline insert and delete preserve Unicode and a missing final newline', async () => {
    for(const direction of ['rightToLeft','leftToRight']) {
      const a='header\nkeep', b='header\nkeep\n新增🧪';
      const paths=await pair('inline-eof-'+direction,a,b);
      await launch(paths);
      await waitArrows();
      await click(blockArrow(0,direction));
      const side=direction==='rightToLeft'?'left':'right';
      const expected=side==='left'?b:a;
      await visible('.pane[data-side="'+side+'"] .dirty-dot');
      await click('.pane[data-side="'+side+'"] button[aria-label="Save this file"]');
      await until(async()=>await readFile(paths[side==='left'?0:1],'utf8')===expected,'EOF block saved exactly');
    }
  });

  await step('explicit GB2312 / UTF-8 decoding and strict newline comparison', async () => {
    const paths = await pair('encoding', Buffer.from([0xd6,0xd0,0xce,0xc4,0x0d,0x0a]), '中文\n');
    await launch(paths);
    await until(() => text('.pane[data-side="right"] .pane-title').then((value) => value?.includes('encoding-right')), 'encoding pair');
    await select('.pane[data-side="left"] select[aria-label="Text encoding"]', 'GB2312');
    await until(() => text(leftEditor).then((value) => value?.includes('中文')), 'GB2312 decoded');
    await until(() => text('.session-stats').then((value) => value?.startsWith('+0 −0')), 'ignore CRLF style');
    await click('button[title="Compare options"]');
    await byText('[role="menuitem"], [role="menuitemcheckbox"], .menu-item', 'Ignore line ending style');
    await until(() => text('.session-stats').then((value) => value?.startsWith('+1 −1')), 'strict CRLF style');
    await click('button[title="Compare options"]');
    await byText('[role="menuitem"], [role="menuitemcheckbox"], .menu-item', 'Ignore line ending style');
    const original = await readFile(paths[0]);
    await click(leftEditor);
    await wd('POST', '/ms/cdp/execute', { cmd: 'Input.insertText', params: { text: '🧪' } });
    await until(() => text(leftEditor).then((value) => value?.includes('🧪')), 'legacy editor change');
    await click('.pane[data-side="left"] button[aria-label="Save this file"]');
    await until(() => text('dialog').then((value) => value?.includes('cannot represent')), 'legacy encoding save guard');
    assert.match(await text('dialog'), /Save a UTF-8 copy/);
    assert.deepEqual(await readFile(paths[0]), original);
    await byText('dialog button', 'Cancel');
  });

  await step('automatic binary view, byte differences and text switch', async () => {
    const leftBytes = Buffer.alloc(0x802);
    const rightBytes = Buffer.alloc(0x803);
    rightBytes[2] = 9;
    const binA = await file('firmware-left.bin', leftBytes);
    const binB = await file('firmware-right.bin', rightBytes);
    await launch([binA, binB]);
    await visible('.binary-workspace');
    await until(() => text('.binary-footer').then((value) => value?.includes('2 differing bytes')), 'byte count');
    const offsetField = '.hex-jump input';
    await until(() => js(`const list=document.querySelector('.hex-scroll');
      list.scrollTop=300; return list.scrollTop>=300;`), 'scroll past the first difference');
    await byText('.binary-toolbar button', 'Next change');
    await until(() => text('.hex-selected .hex-address').then(value => value?.includes('00000000')),
      'first unselected difference search starts at the page boundary');
    const field = await wd('POST', '/element', { using: 'css selector', value: offsetField });
    await wd('POST', '/element/' + field['element-6066-11e4-a52e-4f735466cecf'] + '/clear', {});
    await input(offsetField, '0x803');
    await byText('.hex-jump button', 'Go');
    await visible('.binary-workspace [role="alert"]');
    await wd('POST', '/element/' + field['element-6066-11e4-a52e-4f735466cecf'] + '/clear', {});
    await click(offsetField);
    const paddedAddress = '\uFEFF0X1F\u00A0';
    await wd('POST', '/ms/cdp/execute', {cmd: 'Input.insertText', params: {text: paddedAddress}});
    assert.equal(await js('return document.querySelector(arguments[0]).value', offsetField), paddedAddress);
    await key(['\uE007']);
    await until(() => text('.hex-selected .hex-address').then(value => value?.trim() === '00000010'), 'hex offset 1F selects the second row');
    assert.equal(await js('return document.querySelector(arguments[0]).value', offsetField), '0000001F');
    assert.equal(await js('return document.querySelectorAll(".hex-selected [data-cursor]:nth-child(16)").length'), 4);
    assert.equal(await text('.binary-workspace [role="alert"]'), null);
    await byText('.binary-toolbar button', 'Next change');
    await until(() => text('.hex-selected .hex-address').then(value => value?.includes('00000800')), 'next difference is the right-only tail');
    await wd('POST', '/element/' + field['element-6066-11e4-a52e-4f735466cecf'] + '/clear', {});
    await input(offsetField, '802');
    await key(['\uE007']);
    await until(() => text('.hex-selected .hex-bytes [data-cursor]').then(value => value === '··'), 'missing byte at exact address');
    assert.deepEqual(await js('return [...document.querySelectorAll(".hex-selected .hex-bytes [data-cursor]")].map(cell=>[cell.textContent,cell.classList.contains("hex-changed"),getComputedStyle(cell).outlineStyle])'),
      [['··',true,'solid'],['00',true,'solid']]);
    await screenshot('hex-light-en');
    await byText('.binary-toolbar button', 'Next change');
    await until(() => text('.hex-selected .hex-address').then(value => value?.includes('00000000')), 'next wraps to first difference');
    assert.equal(await js('return document.querySelectorAll(".hex-row [data-cursor]").length'), 0);
    await byText('.binary-toolbar button', 'Open as text');
    await visible(leftEditor);
    await click('.tab-new');
    await byText('.start-modes button', 'Hex');
    await drop(0, [await file('empty-left.bin', ''), await file('empty-right.bin', '')]);
    await until(() => text('.hex-scroll p').then(value => value === 'Both files are empty'), 'empty hex comparison');
    assert.equal(await js('return [...document.querySelectorAll(".hex-jump input, .hex-jump button, .binary-footer button")].every(control => control.disabled)'), true);
  });

  await step('folder sessions, confirmed copy and trash target', async () => {
    const paletteRoots=['palette-left','palette-right'].map(name=>join(scratch,name));
    await Promise.all(paletteRoots.map(path=>mkdir(path)));
    await writeFile(join(paletteRoots[0],'added.txt'),'new');
    await Promise.all(paletteRoots.map((root,i)=>writeFile(join(root,'changed.txt'),'version '+i)));
    await writeFile(join(paletteRoots[0],'type-conflict'),'file');
    await mkdir(join(paletteRoots[1],'type-conflict'));
    const iconSamples = [['.PNG', 'image'], ['bundle.TGZ', 'archive'], ['png', 'file']];
    for (const [name] of iconSamples) {
      await Promise.all(paletteRoots.map(root => writeFile(join(root, name), 'common')));
    }
    await launch(paletteRoots);
    await until(()=>js('return !!document.querySelector(".folder-cell.state-type-conflict")'),'directory type conflict');
    const palette=await js('return ["new","modified","missing","type-conflict"].map(state=>{const cell=document.querySelector(".folder-cell.state-"+state);return {text:getComputedStyle(cell.querySelector(".folder-name")).color,background:getComputedStyle(cell).backgroundColor,stripe:getComputedStyle(cell).boxShadow};})');
    for(const key of ['text','background','stripe']) assert.equal(new Set(palette.map(tone=>tone[key])).size,4,'distinct folder state '+key);
    for(const tone of palette) assert.ok(tone.stripe.includes(tone.text),'state stripe matches its text colour');
    for (const [name, kind] of iconSamples) {
      const actual = await js(`return [...document.querySelectorAll('.folder-cell')]
        .filter(cell => cell.querySelector('.folder-name')?.textContent === arguments[0])
        .map(cell => cell.querySelector('.folder-entry-icon svg')?.parentElement.className)`, name);
      assert.deepEqual(actual, Array(2).fill('folder-entry-icon kind-' + kind), name);
    }
    await screenshot('folder-status-colors-light-en');
    const roots = ['folder-a-left','folder-a-right','folder-b-left','folder-b-right'].map((name) => join(scratch,name));
    await Promise.all(roots.map((path) => mkdir(path)));
    await writeFile(join(roots[0], 'copy-me.txt'), 'A');
    await writeFile(join(roots[0], 'trash-me.txt'), 'trash');
    await writeFile(join(roots[2], 'unrelated.txt'), 'B');
    await launch(roots.slice(0,2));
    await until(() => text('.folder-root').then((value) => value?.includes('folder-a-left')), 'folder A');
    assert.equal(await text('.filter-missing .filter-count'),'2');
    const missingColors=await js('return [".state-new",".state-missing"].map(s=>getComputedStyle(document.querySelector(".folder-cell"+s+" .folder-name")).color)');
    assert.notEqual(missingColors[0],missingColors[1]);
    await launch(roots.slice(2));
    await until(() => text('.folder-root').then((value) => value?.includes('folder-b-left')), 'folder B');
    await click('.tab-item:not(.tab-active)[title*="folder-a-left"] .tab-label');
    await byText('.folder-name', 'copy-me.txt');
    await click('button[aria-label="Copy →"]');
    await until(() => text('dialog .operation-path:last-of-type').then((value) => value?.includes('folder-a-right')), 'correct target path');
    await byText('dialog button', 'Copy');
    await until(() => readFile(join(roots[1], 'copy-me.txt'),'utf8').catch(() => null), 'copied destination');
    assert.equal(await readFile(join(roots[1], 'copy-me.txt'),'utf8'), 'A');
    await until(()=>text('.filter-missing .filter-count').then(v=>v==='1'),'missing count after copy');
    await byText('.folder-name', 'copy-me.txt');
    await until(()=>text('.folder-selection').then(value=>value==='copy-me.txt'), 'select equal file before filtering');
    await js('document.querySelectorAll(".folder-filters .state-toggle.active:not(.filter-missing)").forEach(b=>b.click())');
    await until(()=>js(`const rows = [...document.querySelectorAll(".folder-row[data-node-id]")];
      return rows.length === 1 && rows[0].tabIndex === 0 &&
        rows[0].querySelector(".folder-name")?.textContent === "trash-me.txt" &&
        !rows[0].classList.contains("selected") && !document.querySelector(".folder-selection") &&
        document.querySelector('button[aria-label="Delete"]').disabled`),
      'filtered list keeps a keyboard entry without selecting another file for deletion');
    await js('const filters = document.querySelectorAll(".folder-filters button"); filters[filters.length-1].focus()');
    await key(['\uE004']);
    assert.equal(await js('return document.activeElement?.querySelector(".folder-name")?.textContent'), 'trash-me.txt');
    assert.equal(await stat(join(roots[3], 'copy-me.txt')).then(() => true, () => false), false);
    await byText('.folder-name', 'trash-me.txt');
    await click('button[aria-label="Delete"]');
    await until(() => text('dialog .operation-path').then((value) => value?.includes('folder-a-left')), 'correct trash path');
    await byText('dialog button', 'Move to trash');
    await until(() => stat(join(roots[0], 'trash-me.txt')).then(() => false, () => true), 'fixture moved to trash');
  });

  await step('adding a third root preserves archive and directory types from a saved comparison', async () => {
    const archive = join(scratch, 'source-root.zip');
    const directory = join(scratch, 'directory-root.zip');
    const middle = join(scratch, 'extra-root');
    await copyFile(resolve('tests/fixtures/folder-archive/left.zip'), archive);
    await Promise.all([mkdir(directory), mkdir(middle)]);
    const saved = join(scratch, 'mixed-roots.meldcmp');
    await ipc('write_comparison_file', {path:saved, kind:'Folder', paths:[archive,directory]});
    await launch([saved]);
    const rootsMatch = async paths => {
      const roots = await js('return [...document.querySelectorAll(".folder-root")].map(node => node.title)');
      return roots.length === paths.length && roots.every((root, i) => resolve(root) === resolve(paths[i]));
    };
    await until(() => rootsMatch([archive,directory]), 'saved mixed roots');
    assert.deepEqual(await js('return [...document.querySelectorAll(".folder-root-icon")].map(node=>node.getAttribute("aria-label"))'), ['Archive','Folder']);
    await click('button[title="Folder options"]');
    await byText('button','Compare three folders');
    await until(() => text('[data-home-slot="0"] .start-path').then(s => s && resolve(s) === archive), 'archive restored');
    assert.equal(await text('[data-home-slot="0"] .start-pickers button'), 'Replace');
    assert.equal(resolve(await text('[data-home-slot="2"] .start-path')), directory);
    assert.equal(await text('[data-home-slot="2"] .start-pickers button'), 'File…');
    await drop(1,[middle]);
    await until(() => rootsMatch([archive,middle,directory]), 'mixed three-way roots');
    await screenshot('archive-three-roots');
    await launch([saved]);
    await until(() => rootsMatch([archive,directory]), 'reopened saved pair');
    await click('button[title="Folder options"]');
    await byText('button','Compare three folders');
    await visible('[data-home-slot="1"]');
    await drop(1,[directory,middle]);
    await until(() => rootsMatch([directory,middle]), 'replacement pair has exactly the two dropped roots');
  });
  await step('archive rows remain accessible when folder tab closes', async () => {
    const paths = await Promise.all(['left','right'].map(async (side) => {
      const target = join(scratch,'archive-' + side + '.zip');
      await copyFile(resolve('tests/fixtures/folder-archive/' + side + '.zip'), target);
      return target;
    }));
    await launch(paths);
    await until(() => text('.folder-root').then((value) => value?.includes('archive-left')), 'archive folder');
    assert.equal(await js('return document.querySelector("button[aria-label=\'Delete\']").disabled'), true);
    const filename = await until(() => js(
      'return Array.from(document.querySelectorAll(".folder-cell .folder-name")).find(el => el.textContent === "modified.txt") ?? null'
    ), 'archive member in a side column');
    await wd('POST', '/actions', { actions: [{
      type: 'pointer', id: 'archive-mouse', parameters: { pointerType: 'mouse' },
      actions: [
        { type: 'pointerMove', origin: filename, x: 0, y: 0 },
        { type: 'pointerDown', button: 0 }, { type: 'pointerUp', button: 0 },
        { type: 'pointerDown', button: 0 }, { type: 'pointerUp', button: 0 },
      ],
    }] });
    await visible('.pane .cm-content');
    await click('.tab-item:not(.tab-active)[title*="archive-left"] .tab-close');
    const selected = await js('return document.querySelector(".pane[data-side=left] .pane-title").title');
    assert.equal(await stat(selected).then(() => true, () => false), true);
    assert.equal(await js('return document.querySelector(".pane[data-side=left] button[aria-label=\'Make writable\']").disabled'), true);
    await click('.tab-active .tab-close');
    await until(() => stat(selected).then(() => false, () => true), 'last archive reference released');
  });

  await step('image pixel difference', async () => {
    const images = [await file('.PNG', png(16)), await file('image-b.png',png(240))];
    const saved = join(scratch, '.MELDCMP');
    await ipc('write_comparison_file', {path:saved,kind:'File',paths:images});
    assert.deepEqual((await ipc('path_kinds',{paths:[saved,...images]})).map(item => item.kind),
      ['comparison','image','image']);
    await launch([saved]);
    await byText('button', 'Difference');
    await visible('.image-diff-pane');
    await until(() => text('.image-diff-stat').then((value) => value?.trim() === '1 px differ (100.00%)'), 'one changed pixel out of one');
  });

  await step('image tabs restore independent zoom, pan and difference view', async () => {
    const paths = await Promise.all([16, 240].map((red, i) => file('pan-' + i + '.png', png(red, 1000, 900))));
    await launch(paths);
    await until(() => text('.image-head .pane-title').then(value => value === 'pan-0.png'), 'large image pair');
    await click('.image-toolbar button[title="Apply zoom to both panes"]');
    await byText('.image-toolbar button', '100%');
    const wheel = (deltaX, deltaY, modifier) => js(`
      const [deltaX, deltaY, modifier] = arguments;
      const event = new WheelEvent("wheel", {deltaX, deltaY, [modifier]: true, bubbles: true, cancelable: true});
      document.querySelectorAll(".image-scroll")[1].dispatchEvent(event);
      return event.defaultPrevented;
    `, deltaX, deltaY, modifier);
    assert.equal(await wheel(12, 0, 'ctrlKey'), true);
    assert.equal(await text('.image-zoom'), '100%');
    assert.equal(await wheel(0, -12, 'ctrlKey'), true);
    await until(() => text('.image-zoom').then(v => v === '110%'), 'right pane wheel zoom');
    assert.equal(await wheel(0, 12, 'metaKey'), true);
    await until(() => text('.image-zoom').then(v => v === '99%'), 'wheel uses the latest zoom');
    await byText('.image-toolbar button', '100%');
    await click('.image-pane:nth-child(2) img');
    await byText('.image-toolbar button', '+');
    const state = () => js(`return [...document.querySelectorAll('.image-scroll')].map(el =>
      [el.scrollLeft, el.scrollTop, Math.round(el.querySelector('img').getBoundingClientRect().width)])`);
    const expected = [[35, 42, 1000], [83, 95, 1250]];
    await js(`document.querySelectorAll('.image-scroll').forEach((el,i) => el.scrollTo(i ? 83 : 35, i ? 95 : 42))`);
    await until(async () => JSON.stringify(await state()) === JSON.stringify(expected), 'separate image viewports');
    await byText('.image-toolbar button', 'Difference');
    await visible('.image-diff-pane');
    await click('.tab-item:not(.tab-active)[title*="image-b.png"] .tab-label');
    await visible('.image-diff-pane');
    assert.equal(await text('.image-zoom'), 'fit');
    await click('.tab-item:not(.tab-active)[title*="pan-0.png"] .tab-label');
    await visible('.image-diff-pane');
    assert.equal(await text('.image-zoom'), '125%');
    await byText('.image-toolbar button', 'Difference');
    await until(async () => JSON.stringify(await state()) === JSON.stringify(expected), 'restored offsets and sizes');
    assert.equal(await js('return document.querySelector(\'.image-toolbar [title="Apply zoom to both panes"]\').getAttribute("aria-pressed")'), 'false');
    assert.equal(await js('return document.querySelector(\'.image-toolbar [title="Show pixels that differ"]\').getAttribute("aria-pressed")'), 'false');
    await byText('.image-toolbar button', 'Difference');
    await until(() => js('return document.querySelector(\'.image-toolbar [title="Show pixels that differ"]\').getAttribute("aria-pressed")==="true"'), 'difference toggle announced');
    await byText('.image-toolbar button', 'Fit');
    await byText('.image-toolbar button', '100%');
    await byText('.image-toolbar button', 'Difference');
    await until(async () => JSON.stringify(await state()) === JSON.stringify([[0,0,1000],[0,0,1000]]),
      'fit resets both pan offsets even from the difference view');
  });

  await step('Git and Mercurial repository status and text diff', async () => {
    const g = join(scratch,'git-repo.meldcmp'); const h = join(scratch,'hg-repo');
    await mkdir(g); await mkdir(h);
    git(g,['init','-q']);
    await writeFile(join(g,'tracked.txt'),'base\n');
    git(g,['add','--','tracked.txt']);
    git(g,['-c','user.name=QA','-c','user.email=qa@example.invalid','commit','-qm','fixture']);
    await writeFile(join(g,'tracked.txt'),'changed\n');
    await launch([g]);
    await until(() => js('return !!document.querySelector(".vc-main") && document.querySelector(".vc-main").innerText.includes("tracked.txt")'), 'Git status');
    assert.ok((await ipc('vc_status',{path:g})).entries.some((entry) => entry.path === 'tracked.txt' && entry.state === 'modified'));
    hg(h,['init']);
    await writeFile(join(h,'tracked.txt'),'base\n');
    hg(h,['add','tracked.txt']);
    hg(h,['commit','-u','QA','-m','fixture']);
    await writeFile(join(h,'tracked.txt'),'changed\n');
    await launch([h]);
    await until(() => js('return !!document.querySelector(".vc-main") && document.querySelector(".vc-main").innerText.includes("tracked.txt")'), 'Mercurial status');
    assert.ok((await ipc('vc_status',{path:h})).entries.some((entry) => entry.path === 'tracked.txt' && entry.state === 'modified'));
  });

  await step('inline three-way arrows apply local and remote changes to the result', async () => {
    const base='head\nBASE-A\nsep\nBASE-B\ntail\n';
    const paths=await Promise.all(['LOCAL','BASE','REMOTE'].map((tag,i)=>file('inline-merge-'+i+'.txt',base.replaceAll('BASE',tag))));
    await launch(paths);
    const local='.change-gutter[data-between="local-merged"] .change-copy[data-change-index="1"]';
    await visible(local);
    await waitArrows();
    await click(local);
    await until(()=>text('.pane[data-side="merged"] .cm-content').then(s=>s?.includes('LOCAL-B')),'local block copied to result');
    assert.match(await text('.pane[data-side="merged"] .cm-content'),/BASE-A/);
    await key(['\uE009','z']);
    await until(()=>text('.pane[data-side="merged"] .cm-content').then(s=>s?.includes('BASE-B')),'three-way inline undo');
    await waitArrows();
    await click('.change-gutter[data-between="merged-remote"] .change-copy[data-change-index="0"]');
    await until(()=>text('.pane[data-side="merged"] .cm-content').then(s=>s?.includes('REMOTE-A')),'remote block copied to result');
    assert.match(await text('.pane[data-side="merged"] .cm-content'),/BASE-B/);
    await click('.pane[data-side="merged"] button[aria-label="Save this file"]');
    await until(async()=>await readFile(paths[1],'utf8')===base.replace('BASE-A','REMOTE-A'),'merge result saved');
    await waitArrows();
    await click('.change-gutter[data-between="merged-remote"] .change-copy[data-change-index="0"]');
    assert.equal(await js('return !!document.querySelector(".pane[data-side=merged] .dirty-dot")'),false,'copying an already equal side does not mark it dirty');
    assert.equal(await readFile(paths[0],'utf8'),base.replaceAll('BASE','LOCAL'));
    assert.equal(await readFile(paths[2],'utf8'),base.replaceAll('BASE','REMOTE'));
    await screenshot('inline-three-way-light-en');
  });

  await step(savedComparisonCase, async () => {
    const triple = await Promise.all(['local','merged','remote'].map(async (name) => {
      const target = join(scratch, 'merge-' + name + '.py');
      await copyFile(resolve('tests/fixtures/merge-triple/' + name + '.py'), target);
      return target;
    }));
    await launch(triple);
    await visible('.panes.triple .pane[data-side="merged"]');
    await byText('button','Auto-merge');
    await visible('.pane[data-side="merged"] .dirty-dot');
    const labelled = join(scratch,'labelled-merge.meldcmp');
    const labels = ['本地;"甲"', '', '远端🧪'];
    const local = join(scratch, 'local=a.txt');
    const remote = join(scratch, 'remote=b.txt');
    await writeFile(local, Buffer.from([0xd6, 0xd0, 0xce, 0xc4]));
    await writeFile(remote, Buffer.from([0, 0x52, 0, 0x21]));
    const encodings = ['GB2312', null, 'UTF-16BE'];
    await ipc('write_comparison_file',{path:labelled,kind:'Merge',paths:[local, triple[1], remote],encodings,labels});
    const manifest = (await readFile(labelled, 'utf8'))
      .replace('type = Merge', 'type: Merge').replace('uris = ', 'uris: ');
    await writeFile(labelled, manifest);
    const restored = await ipc('read_comparison_file',{path:labelled});
    assert.deepEqual(restored.labels, labels);
    assert.deepEqual(restored.encodings, encodings);
    await launch([labelled]);
    await until(() => text('.pane[data-side="local"] .pane-title').then(title => title === labels[0]), 'saved merge pane labels');
    assert.equal(await text('.pane[data-side="merged"] .pane-title'), 'merge-merged.py');
    assert.equal(await text('.pane[data-side="remote"] .pane-title'), labels[2]);
    assert.equal(await text('.pane[data-side="local"] .cm-line'), '中文');
    assert.equal(await text('.pane[data-side="remote"] .cm-line'), 'R!');
    const saved = join(scratch,'saved.meldcmp');
    await ipc('write_comparison_file',{path:saved,kind:'File',paths:other});
    await launch([saved]);
    await until(() => text(leftEditor).then((value) => value?.includes('AAA')), 'reopen .meldcmp');
    await click('.tab-new');
    await visible('.start-recent');
    await byText('.start-recent button span', 'other-left.txt vs other-right.txt · pair');
    await until(() => text(leftEditor).then((value) => value?.includes('AAA')), 'reopen recent');
  });

  await step('forwarded -a opens just differing files before the next labelled group', async () => {
    const roots = ['cli-tree-left', 'cli-tree-right'].map(name => join(scratch, name));
    await Promise.all(roots.map(async (root, side) => {
      await mkdir(root);
      await writeFile(join(root, 'cli-equal.txt'), 'same');
      for (const name of ['cli-change-a.txt', 'cli-change-b.txt']) {
        await writeFile(join(root, name), side ? 'right side' : 'left side');
      }
    }));
    const tail = await pair('cli-last', 'last left', 'last right');
    const before = await js('return document.querySelectorAll(".tab-item").length');
    await launch(['-a', ...roots, '--diff', '-L', '自定义来源', ...tail]);
    await until(() => text('.pane[data-side="left"] .pane-title').then(value => value === '自定义来源'), 'single source label');
    assert.equal(await text('.pane[data-side="right"] .pane-title'), 'cli-last-right.txt');
    const titles = await js('return [...document.querySelectorAll(".tab-item")].map(tab => tab.title)');
    assert.equal(titles.length, before + 4, 'directory, two child comparisons and last pair');
    for (const name of ['cli-change-a.txt', 'cli-change-b.txt']) {
      assert.equal(titles.filter(title => title.includes(name)).length, 1, name);
    }
    assert.ok(titles.every(title => !title.includes('cli-equal.txt')));
  });

  await step('Chinese dark theme and 150% device scale', async () => {
    await click('button[aria-label="Preferences"]');
    await select('.prefs-body section:nth-of-type(2) select', 'dark');
    await select('.prefs-body section:first-of-type select', 'zh-CN');
    await byText('button', '关闭');
    assert.equal(await js('return document.documentElement.dataset.theme'), 'dark');
    await until(() => text('.pane[data-side="left"] .pane-role').then((value) => value === '左侧'), 'Chinese pane role');
    await screenshot('text-dark-zh');
    await wd('POST', '/ms/cdp/execute', { cmd: 'Emulation.setDeviceMetricsOverride', params: {
      width: 944, height: 560, deviceScaleFactor: 1.5, mobile: false,
    } });
    assert.equal(await js('return window.devicePixelRatio'), 1.5);
    assert.equal(await js('return document.documentElement.scrollWidth <= window.innerWidth'), true);
    await screenshot('text-dark-zh-150-percent');
    await wd('POST', '/ms/cdp/execute', { cmd: 'Emulation.clearDeviceMetricsOverride', params: {} });
  });
  await step('Chinese folder overwrite conflict preserves external contents', async () => {
    const roots = ['中文来源', '中文目标'].map(name => join(scratch, name));
    await Promise.all(roots.map(path => mkdir(path)));
    const files = roots.map(root => join(root, '配置.txt'));
    await Promise.all(files.map((path, i) => writeFile(path, i ? 'target' : 'source')));
    await launch(roots);
    await until(() => text('.folder-root').then(value => value?.includes('中文来源')), 'Chinese folder');
    await byText('.folder-name', '配置.txt');
    await click('button[aria-label="复制 →"]');
    await until(() => text('dialog .operation-path:last-of-type').then(value => value?.includes(files[1])), 'Chinese destination');
    await writeFile(files[1], 'edited');
    await byText('dialog button', '复制');
    await until(() => js('return document.body.innerText.includes("打开确认框后，文件或目录已发生变化。请重新扫描，核对路径后再次确认。")'), 'Chinese overwrite warning');
    assert.equal(await readFile(files[1], 'utf8'), 'edited');
  });
} catch (error) {
  failed.push({ name: 'WebDriver session', error: String(error) });
  console.error(error);
} finally {
  if (session) await raw('DELETE', '/session/' + session).catch(() => {});
  driver.kill();
  await driverExit.catch(() => {});
  await writeFile(join(out,'webdriver.json'),JSON.stringify({passed,failed,scratch,logs},null,2));
}
if (failed.length || (savedComparisonOnly && !passed.includes(savedComparisonCase))) process.exitCode = 1;
