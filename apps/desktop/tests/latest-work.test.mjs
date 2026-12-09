import assert from 'node:assert/strict';
import { test } from 'node:test';
import { setTimeout as delay } from 'node:timers/promises';
import { LatestWork } from '../src/latestWork.ts';

test('rapid requests retain the newest one and cannot publish a stale result', async () => {
  const work = new LatestWork();
  const seen = [];
  let release;
  let started;
  let done;
  const active = new Promise((resolve) => { started = resolve; });
  const gate = new Promise((resolve) => { release = resolve; });
  const latest = new Promise((resolve) => { done = resolve; });
  work.schedule(async (current) => {
    seen.push('running');
    started();
    await gate;
    if (current()) seen.push('stale');
  }, 0);
  await active;
  work.schedule(async () => { seen.push('replaced'); }, 0);
  work.schedule(async (current) => { if (current()) seen.push('latest'); done(); }, 0);
  await delay(5);
  assert.deepEqual(seen, ['running']);
  release();
  await latest;
  assert.deepEqual(seen, ['running', 'latest']);
});

test('closing a session removes its queued work', async () => {
  const work = new LatestWork();
  let calls = 0;
  work.schedule(async () => { calls += 1; }, 0);
  work.invalidate();
  await delay(5);
  assert.equal(calls, 0);
});
