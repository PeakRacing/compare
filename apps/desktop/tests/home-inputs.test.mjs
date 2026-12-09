import assert from 'node:assert/strict';
import { test } from 'node:test';
import { HomeIntake, composeModeError, inputTargets, slotFamily } from '../src/homeInputs.ts';

test('mode switches validate retained types even with only one input', () => {
  assert.equal(composeModeError(['folder'], 'image'), 'The inputs do not match this comparison mode');
  assert.equal(composeModeError(['image'], 'text'), null);
  assert.equal(composeModeError(['archive', 'folder'], 'tree'), null);
  assert.equal(composeModeError(['archive', 'folder'], 'auto'), 'Pick items of the same kind');
  assert.equal(composeModeError(['file', 'file', 'file'], 'hex'), 'This mode takes two inputs.');
});

test('the two inputs dropped after the local file become result then remote', () => {
  assert.deepEqual(inputTargets(['local', null, null], null, 2), [1, 2]);
  assert.deepEqual(inputTargets([null, null, null], null, 2), [0, 2]);
  assert.deepEqual(inputTargets([null, null, 'remote'], null, 2), [0, 1]);
  assert.deepEqual(inputTargets(['local', null, 'remote'], 1, 1), [1]);
  assert.deepEqual(inputTargets([null, null, null], 1, 1), [1]);
});

test('explicit text, merge and hex modes accept all regular file extensions', () => {
  for (const mode of ['text', 'merge', 'hex']) {
    for (const kind of ['file', 'image', 'archive', 'comparison']) assert.equal(slotFamily(kind, mode), 'file');
    assert.equal(slotFamily('folder', mode), 'tree');
  }
  assert.equal(slotFamily('image', 'auto'), 'image');
  assert.equal(slotFamily('archive', 'auto'), 'archive');
  assert.equal(slotFamily('comparison', 'auto'), 'comparison');
});

test('dropping a replacement pair on a resumed comparison cannot retain the previous right file', () => {
  const pair = ['old left', null, 'old right'];
  for (const card of [null, 0, 1, 2]) {
    const next = [...pair];
    inputTargets(pair, card, 2, 'auto').forEach((slot, i) => { next[slot] = ['new left', 'new right'][i]; });
    assert.deepEqual(next, ['new left', null, 'new right']);
  }
  assert.deepEqual(inputTargets(pair, null, 3, 'auto'), [0, 1, 2]);
  assert.deepEqual(inputTargets(pair, null, 2, 'merge'), [0, 1]);
  assert.deepEqual(inputTargets(['left', 'result', 'right'], null, 2, 'auto'), [0, 1]);
});

test('a batch fills vacancies around the first choice regardless of the drop card', () => {
  for (const occupied of [0, 1, 2]) {
    const slots = [null, null, null];
    slots[occupied] = 'first';
    for (const card of [0, 1, 2]) {
      assert.deepEqual(inputTargets(slots, card, 2), [0, 1, 2].filter(i => i !== occupied));
      assert.deepEqual(inputTargets(slots, card, 1), [card]);
    }
  }
});

test('home intake preserves drop order and leaves superseded selections untouched', async () => {
  const intake = new HomeIntake();
  const events = [];
  let release;
  const wait = new Promise(resolve => { release = resolve; });
  const first = intake.enqueue(async current => {
    events.push('checking');
    await wait;
    if (current()) events.push('old result');
  });
  const queued = intake.enqueue(async () => { events.push('old queued item'); });
  await Promise.resolve();
  assert.deepEqual(events, ['checking']);
  intake.invalidate();
  await intake.enqueue(async () => { events.push('recent'); });
  release();
  await Promise.all([first, queued]);
  await Promise.all(['left', 'result', 'right'].map(path =>
    intake.enqueue(async () => { await Promise.resolve(); events.push(path); })));
  assert.deepEqual(events, ['checking', 'recent', 'left', 'result', 'right']);
});

test('only the last queued selection can automatically open the comparison', async () => {
  const intake = new HomeIntake();
  const ready = [];
  let release;
  const checking = new Promise(resolve => { release = resolve; });
  const first = intake.enqueue(async (_, last) => { await checking; ready.push(last()); });
  await Promise.resolve();
  const second = intake.enqueue(async (_, last) => { ready.push(last()); });
  const third = intake.enqueue(async (_, last) => { ready.push(last()); });
  release();
  await Promise.all([first, second, third]);
  assert.deepEqual(ready, [false, false, true]);
});
