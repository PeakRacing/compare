import assert from 'node:assert/strict';
import { test } from 'node:test';
import { launchItems } from '../src/launch.ts';

test('saved comparisons, blank tabs and labelled groups retain launch order', () => {
  const group = (...paths) => ({ paths, labels: [], output: null, autoMerge: false, autoCompare: false });
  const repo = group('checkout');
  const merge = { ...group('local', 'base', 'remote'), labels: ['A', 'B', 'C'], autoMerge: true, output: 'out' };
  const spec = { comparisonFile: 'first.meldcmp', blank: true,
    comparisons: [group('first.meldcmp'), repo, group(), group('另一组.MELDCMP'), merge] };
  assert.deepEqual([...launchItems(spec)], [
    { kind: 'blank' }, { kind: 'saved', path: 'first.meldcmp' },
    { kind: 'comparison', group: repo }, { kind: 'saved', path: '另一组.MELDCMP' },
    { kind: 'comparison', group: merge },
  ]);
  assert.deepEqual([...launchItems({ ...spec, blank: false, comparisons: [repo] })],
    [{ kind: 'saved', path: 'first.meldcmp' }, { kind: 'comparison', group: repo }]);
});
