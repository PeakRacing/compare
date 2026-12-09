// Run against both the baseline and the candidate Release executable.
// node scripts/qa/perf-windows.mjs <exe> <report.json> [--folders]
import assert from 'node:assert/strict';
import { execFileSync, spawn } from 'node:child_process';
import { once } from 'node:events';
import { mkdir, mkdtemp, readFile, writeFile } from 'node:fs/promises';
import { createServer } from 'node:net';
import { tmpdir, cpus, release } from 'node:os';
import { dirname, join, resolve } from 'node:path';
import { setTimeout as delay } from 'node:timers/promises';
import { textPair } from './text-fixtures.mjs';

const [executable, report, ...flags] = process.argv.slice(2);
assert(executable && report && process.platform === 'win32', 'Pass a Windows executable and JSON report path');
const exe = resolve(executable);
const scratch = await mkdtemp(join(tmpdir(), 'ccmp-perf-'));
const reuseAt = flags.indexOf('--reuse');
const fixtureRoot = reuseAt < 0 ? scratch : (JSON.parse(await readFile(flags[reuseAt + 1], 'utf8')).fixtureRoot
  ?? JSON.parse(await readFile(flags[reuseAt + 1], 'utf8')).scratch);
const edits = 20;
const nativeEnv = { ...process.env };

async function unusedPort() {
  const listener = createServer();
  listener.listen(0, '127.0.0.1');
  await once(listener, 'listening');
  const { port } = listener.address();
  listener.close();
  await once(listener, 'close');
  return port;
}

async function until(action, label, timeout = 15_000) {
  const start = performance.now();
  while (performance.now() - start < timeout) {
    const value = await action();
    if (value) return value;
    await delay(16);
  }
  throw new Error(`Timed out: ${label}`);
}

async function attach(port) {
  const page = await until(async () => {
    try {
      const data = await (await fetch(`http://127.0.0.1:${port}/json/list`, { signal: AbortSignal.timeout(500) })).json();
      return data.find((item) => item.type === 'page');
    } catch { return null; }
  }, 'WebView2 target');
  const socket = new WebSocket(page.webSocketDebuggerUrl);
  await once(socket, 'open');
  let sequence = 0;
  const pending = new Map();
  socket.addEventListener('message', ({ data }) => {
    const message = JSON.parse(data);
    const waiter = pending.get(message.id);
    if (!waiter) return;
    pending.delete(message.id);
    clearTimeout(waiter.timeout);
    if (message.error) waiter.reject(new Error(message.error.message));
    else waiter.resolve(message.result);
  });
  socket.addEventListener('close', () => {
    for (const waiter of pending.values()) {
      clearTimeout(waiter.timeout);
      waiter.reject(new Error('WebView2 debugging connection closed'));
    }
    pending.clear();
  });
  const send = (method, params = {}) => new Promise((resolve, reject) => {
    const id = ++sequence;
    const timeout = setTimeout(() => { pending.delete(id); reject(new Error(`CDP timeout: ${method}`)); }, 60_000);
    pending.set(id, { resolve, reject, timeout });
    socket.send(JSON.stringify({ id, method, params }));
  });
  return {
    send,
    async evaluate(expression) {
      const result = await send('Runtime.evaluate', { expression, awaitPromise: true, returnByValue: true });
      if (result.exceptionDetails) throw new Error(result.exceptionDetails.exception?.description ?? result.exceptionDetails.text);
      return result.result.value;
    },
    close: () => socket.close(),
  };
}

async function withApp(args, profile, fn) {
  const port = await unusedPort();
  const start = performance.now();
  const child = spawn(exe, args, {
    cwd: scratch,
    windowsHide: true,
    stdio: 'ignore',
    env: {
      ...nativeEnv,
      WEBVIEW2_USER_DATA_FOLDER: join(scratch, profile),
      WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS: `--remote-debugging-port=${port} --remote-debugging-address=127.0.0.1`,
    },
  });
  const finished = once(child, 'exit');
  let driver;
  try {
    driver = await attach(port);
    await until(() => driver.evaluate('Boolean(window.__TAURI_INTERNALS__ ?? null)'), 'Tauri IPC ready');
    return await fn(driver, start, child.pid);
  } finally {
    if (driver) {
      // A normal WebView2 shutdown avoids measuring crash recovery on warm runs.
      await Promise.race([driver.evaluate(`void window.__TAURI_INTERNALS__?.invoke('plugin:window|destroy', { label: 'main' })`).catch(() => {}), delay(300)]);
      await Promise.race([finished, delay(1200)]);
      driver.close();
    }
    if (child.exitCode === null && child.signalCode === null) child.kill();
    await finished;
  }
}

function stats(samples) {
  const ordered = [...samples].sort((a, b) => a - b);
  const round = (n) => Math.round(n * 100) / 100;
  const middle = Math.floor(ordered.length / 2);
  const median = ordered.length % 2 ? ordered[middle] : (ordered[middle - 1] + ordered[middle]) / 2;
  return { median: round(median), p95: round(ordered[Math.ceil(ordered.length * .95) - 1]), samples: samples.map(round) };
}

const readyExpression = `Boolean(document.querySelector('.cm-content') && document.querySelector('.session-stats')?.textContent?.includes('ms'))`;
const readCounts = `document.querySelector('.session-stats')?.textContent?.split(' · ')[0] ?? ''`;
const readBackend = `Number(document.querySelector('.session-stats')?.textContent?.match(/(\\d+) ms/)?.[1])`;
const invoke = (command, args = {}) => `window.__TAURI_INTERNALS__.invoke(${JSON.stringify(command)}, ${JSON.stringify(args)})`;
const ten = await textPair(fixtureRoot, 10_000, 32, fixtureRoot === scratch);
const hundred = await textPair(fixtureRoot, 100_000, 32, fixtureRoot === scratch);
const tenMiB = await textPair(fixtureRoot, 65_536, 160, fixtureRoot === scratch);
const cold = [];
const warm = [];
const homeCold = [];
const homeWarm = [];

async function boot(paths, profile) {
  return withApp(paths, profile, async (driver, start) => {
    await until(() => driver.evaluate(paths.length ? readyExpression : `Boolean(document.querySelector('.start-surface, .home'))`), 'window rendered');
    return performance.now() - start;
  });
}

for (let i = 0; i < 5; i++) cold.push(await boot(hundred, `cold-${i}`));
for (let i = 0; i < 5; i++) warm.push(await boot(hundred, 'cold-0'));
for (let i = 0; i < 5; i++) homeCold.push(await boot([], `home-cold-${i}`));
for (let i = 0; i < 5; i++) homeWarm.push(await boot([], 'home-cold-0'));

async function editCase(paths, profile) {
  return withApp(paths, profile, async (driver) => {
    await until(() => driver.evaluate(readyExpression), 'edit fixture rendered');
    const initial = await driver.evaluate(readCounts);
    const initialBackend = await driver.evaluate(readBackend);
    await driver.evaluate(`document.querySelector('.cm-content').focus()`);
    await driver.send('Input.dispatchKeyEvent', { type: 'rawKeyDown', key: 'Home', code: 'Home', windowsVirtualKeyCode: 36, modifiers: 2 });
    await driver.send('Input.dispatchKeyEvent', { type: 'keyUp', key: 'Home', code: 'Home', windowsVirtualKeyCode: 36, modifiers: 2 });
    const latency = [];
    const backend = [];
    for (let i = 0; i < edits; i++) {
      const previous = await driver.evaluate(readCounts);
      const start = performance.now();
      if (i % 2 === 0) await driver.send('Input.insertText', { text: '!' });
      else {
        const key = { key: 'Backspace', code: 'Backspace', windowsVirtualKeyCode: 8 };
        await driver.send('Input.dispatchKeyEvent', { type: 'rawKeyDown', ...key });
        await driver.send('Input.dispatchKeyEvent', { type: 'keyUp', ...key });
      }
      await until(async () => (await driver.evaluate(readCounts)) !== previous, `edit ${i + 1} applied to diff`);
      latency.push(performance.now() - start);
      backend.push(await driver.evaluate(readBackend));
    }
    assert.equal(await driver.evaluate(readCounts), initial);
    return { initialBackend, editToDiff: stats(latency), editBackend: stats(backend),
      editDebounceIpcUi: stats(latency.map((ms, i) => ms - backend[i])) };
  });
}

const result = {
  machine: { cpu: cpus()[0]?.model, os: release() }, executable: exe,
  hundredThousandColdLaunch: stats(cold), hundredThousandWarmLaunch: stats(warm),
  homeColdLaunch: stats(homeCold), homeWarmLaunch: stats(homeWarm),
  tenThousand: await editCase(ten, '10k-edit'), hundredThousand: await editCase(hundred, '100k-edit'),
};

result.pairComparison = await withApp([], 'pair-backend', async (driver) => {
  const times = {};
  for (const [lines, paths] of [[10_000, ten], [100_000, hundred]]) {
    const samples = [];
    for (let i = 0; i < 5; i++) {
      const { elapsed_ms, left, right } = await driver.evaluate(invoke('open_pair', { left: paths[0], right: paths[1] }));
      samples.push(elapsed_ms);
      await driver.evaluate(`Promise.all([${left.docId},${right.docId}].map(docId => window.__TAURI_INTERNALS__.invoke('close_doc', { docId })))`);
    }
    times[lines] = stats(samples);
  }
  return times;
});

result.open10MiB = await withApp(ten, 'open-10mib', async (driver) => {
  await until(() => driver.evaluate(readyExpression), 'warm app ready');
  const samples = [];
  for (let i = 0; i < 5; i++) {
    // The backend command includes decoding, diff and IPC; rendering is measured by the native smoke suite.
    const args = { left: tenMiB[0], right: tenMiB[1] };
    const measured = await driver.evaluate(`(async () => { const start = performance.now(); const r = await ${invoke('open_pair', args)}; const ms = performance.now() - start; await Promise.all([r.left, r.right].map((doc) => window.__TAURI_INTERNALS__.invoke('close_doc', { docId: doc.docId }))); return ms; })()`);
    samples.push(measured);
  }
  return stats(samples);
});

const empty = join(scratch, 'empty.txt');
await writeFile(empty, '');
result.open10MiBUi = await withApp(ten, 'open-10mib-ui', async (driver) => {
  await until(() => driver.evaluate(readyExpression), 'warm app ready');
  const samples = [];
  for (let i = 0; i < 5; i++) {
    const candidate = join(scratch, `open-${i}.txt`);
    if (i === 0) await writeFile(candidate, await readFile(tenMiB[0]));
    else await writeFile(candidate, await readFile(join(scratch, 'open-0.txt')));
    const spec = { comparisons: [{ paths: [candidate, empty], labels: [], output: null, autoMerge: false, autoCompare: false }], blank: false, comparisonFile: null };
    samples.push(await driver.evaluate(`(async () => {
      const start = performance.now();
      await ${invoke('plugin:event|emit', { event: 'launch-spec', payload: spec })};
      return await new Promise((resolve, reject) => {
        const end = performance.now() + 10000;
        const ready = () => document.querySelector('.pane-title')?.textContent.includes(${JSON.stringify(`open-${i}.txt`)}) && (document.querySelector('.cm-content .cm-line')?.textContent?.length ?? 0) >= 150;
        const check = () => ready() ? resolve(performance.now() - start) : performance.now() > end ? reject(new Error('open timeout')) : requestAnimationFrame(check);
        requestAnimationFrame(check);
      });
    })()`));
  }
  return stats(samples);
});

result.resources = await withApp(hundred, 'scroll-rss', async (driver, _start, pid) => {
  await until(() => driver.evaluate(readyExpression), 'large comparison rendered');
  const rss = Number(execFileSync('powershell.exe', ['-NoProfile', '-Command', `(Get-Process -Id ${pid}).WorkingSet64`], { encoding: 'utf8', windowsHide: true }).trim());
  const scroll = await driver.evaluate(`(async () => {
    document.documentElement.dataset.qaTiming = '1';
    const scrollers = [...document.querySelectorAll('.cm-scroller')];
    const ms = [], gutter = [];
    let gutterButtonsMax = 0, gutterBandsMax = 0;
    const timing = new PerformanceObserver((list) => {
      for (const event of list.getEntries()) {
        if (event.name === 'ccmp:scroll-sync') ms.push(event.duration);
        if (event.name === 'ccmp:change-gutter') gutter.push(event.duration);
      }
    });
    timing.observe({ type: 'measure' });
    for (let i = 0; i < 60; i++) {
      scrollers[0].scrollTop += 72;
      await new Promise(requestAnimationFrame);
      await new Promise(requestAnimationFrame);
      gutterButtonsMax = Math.max(gutterButtonsMax, document.querySelectorAll('.change-copy').length);
      gutterBandsMax = Math.max(gutterBandsMax, document.querySelectorAll('.change-band').length);
    }
    await new Promise(resolve => setTimeout(resolve, 40));
    timing.disconnect();
    return { ms, gutter, gutterButtonsMax, gutterBandsMax, drift: Math.abs(scrollers[0].scrollTop - scrollers[1].scrollTop) };
  })()`);
  return { rssBytes: rss, scroll: scroll.ms.length ? stats(scroll.ms) : null, scrollDriftPx: scroll.drift,
    changeGutter: scroll.gutter.length ? stats(scroll.gutter) : null,
    gutterButtonsMax: scroll.gutterButtonsMax, gutterBandsMax: scroll.gutterBandsMax };
});

if (flags.includes('--folders')) {
  result.folders = await withApp([], 'folder-perf', async (driver) => {
    await until(() => driver.evaluate(`Boolean(window.__TAURI_INTERNALS__)`), 'IPC ready');
    const times = {};
    for (const count of [10_000, 100_000]) {
      const paths = [join(fixtureRoot, `folder-${count}-left`), join(fixtureRoot, `folder-${count}-right`)];
      // Spread entries across subdirectories to avoid measuring one giant Windows directory.
      for (let start = 0; fixtureRoot === scratch && start < count; start += 200) {
        const dirs = paths.map((path) => join(path, `${start}`));
        await Promise.all(dirs.map((dir) => mkdir(dir, { recursive: true })));
        await Promise.all(dirs.flatMap((dir, side) => Array.from({ length: 200 }, (_, index) => writeFile(join(dir, `${index}.txt`), `${index + (side && index === 0 ? 1 : 0)}\n`))));
      }
      const samples = [];
      for (let i = 0; i < 3; i++) {
        const summary = await driver.evaluate(invoke('folder_open', { paths }));
        samples.push(summary.total_ms);
        if (summary.sessionId) await driver.evaluate(invoke('folder_close', { sessionId: summary.sessionId }));
      }
      times[count] = { first: samples[0], subsequent: stats(samples.slice(1)) };
    }
    return times;
  });
}

await mkdir(dirname(resolve(report)), { recursive: true });
await writeFile(report, JSON.stringify({ ...result, scratch, fixtureRoot }, null, 2) + '\n');
console.log(JSON.stringify(result, null, 2));
