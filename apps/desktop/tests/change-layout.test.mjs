import assert from 'node:assert/strict';
import { test } from 'node:test';
import { changeNeighbors, visibleChangeIndices, placeChangeButtons } from '../src/changeLayout.ts';

test('adjacent change actions use the caret between blocks or an explicitly selected block', () => {
  const spans = [[2, 3], [5, 7], [12, 13], [16, 16]];
  const neighbors = (line, selected = -1) => changeNeighbors(spans.length, (index) => spans[index], line, 15, selected);
  assert.deepEqual(neighbors(0), [-1, -1, 0]);
  assert.deepEqual(neighbors(2), [-1, 0, 1]);
  assert.deepEqual(neighbors(6), [0, 1, 2]);
  assert.deepEqual(neighbors(8), [1, -1, 2]);
  assert.deepEqual(neighbors(14), [2, -1, 3]);
  assert.deepEqual(neighbors(15), [2, 3, -1]);
  assert.deepEqual(neighbors(0, 2), [1, 2, 3]);
  assert.deepEqual(changeNeighbors(0, () => { throw new Error('empty list'); }, 0, 0, -1), [-1, -1, -1]);
});

test('caret lookup stays logarithmic with many changes', () => {
  let inspected = 0;
  const result = changeNeighbors(100000, (index) => {
    inspected++;
    return [index * 10, index * 10 + 3];
  }, 500005, 999999, -1);
  assert.deepEqual(result, [50000, -1, 50001]);
  assert.ok(inspected <= 18);
});

test('visible changes include insertions, deletions and a large block spanning the viewport', () => {
  const changes = [
    { left: [1,2], right: [1,2] },
    { left: [50,50], right: [50,54] },
    { left: [60,10000], right: [64,64] },
    { left: [10001,10002], right: [65,66] },
  ];
  assert.deepEqual(visibleChangeIndices(changes,'left',50,51),[1]);
  assert.deepEqual(visibleChangeIndices(changes,'left',5000,5020),[2]);
  assert.deepEqual(visibleChangeIndices(changes,'right',64,64),[2]);
  assert.deepEqual(visibleChangeIndices(changes,'left',10003,10030),[]);
});

test('only changes touching a viewport are visited in a large line map', () => {
  const changes = Array.from({length:100000},(_,i)=>({left:[i*10,i*10+1],right:[i*10,i*10+1]}));
  assert.deepEqual(visibleChangeIndices(changes,'left',500000,500025),[50000,50001,50002]);
  assert.deepEqual(visibleChangeIndices(changes,'left',-20,-1),[]);
});

test('quick action hit areas stay in the viewport and do not overlap', () => {
  const anchors = Array.from({length:20},(_,i)=>({index:i,y:30+i*17}));
  const buttons = placeChangeButtons(anchors,30,300);
  assert.ok(buttons.length>1);
  assert.ok(buttons.every(b=>b.y>=30 && b.y+24<=300));
  assert.ok(buttons.every((b,i)=>i===0 || b.y>=buttons[i-1].y+26));
  assert.deepEqual(placeChangeButtons(anchors,30,40),[]);
});
