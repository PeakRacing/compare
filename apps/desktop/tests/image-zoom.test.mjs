import assert from "node:assert/strict";
import { test } from "node:test";
import { zoomImagePane } from "../src/imageZoom.ts";

test("either image zooms independently and synchronized zoom follows the active pane", () => {
  const left = zoomImagePane([100, 100], 0, 125, false);
  assert.deepEqual(left, [125, 100]);
  const right = zoomImagePane(left, 1, 200, false);
  assert.deepEqual(right, [125, 200]);
  assert.deepEqual(zoomImagePane(right, 1, right[1], true), [200, 200]);
  assert.deepEqual(zoomImagePane(right, 1, 1000, true), [800, 800]);
  assert.deepEqual(zoomImagePane(right, 0, 5, false), [10, 200]);
  assert.deepEqual(left, [125, 100]);
});
