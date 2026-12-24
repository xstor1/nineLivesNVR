import assert from "node:assert/strict";
import { test } from "node:test";
import { isWhole, LARGEST, moveBy, toggleAt, Wheel, wheelFactor, WHOLE, type Zoom, zoomAt, zoomText } from "./zoom.ts";

/** Where a point of the picture is on the screen. */
const seen = (z: Zoom, point: number) => z.x + point * z.scale;
const near = (a: number, b: number) => assert.ok(Math.abs(a - b) < 1e-9, `${a} is not ${b}`);

test("what is under the pointer stays there", () => {
  const once = zoomAt(WHOLE, 2, [0.7, 0.4]);
  near(seen(once, 0.7), 0.7);
  // The point that is now at 0.6 of the screen.
  const point = (0.6 - once.x) / once.scale;
  near(seen(zoomAt(once, 1.5, [0.6, 0.4]), point), 0.6);
});

test("the picture always fills the screen", () => {
  const z = zoomAt(WHOLE, 3, [0.5, 0.5]);
  assert.deepEqual([moveBy(z, 9, 0).x, moveBy(z, -9, 0).x], [0, -2]);
  assert.deepEqual([moveBy(z, 0, 9).y, moveBy(z, 0, -9).y], [0, -2]);
  // Making it smaller at an edge must not open a gap at the other one.
  const corner = moveBy(z, -9, -9);
  const smaller = zoomAt(corner, 0.5, [0, 0]);
  assert.ok(smaller.x >= 1 - smaller.scale && smaller.x <= 0);
});

test("it is never smaller than whole and not enlarged without end", () => {
  assert.deepEqual(zoomAt(zoomAt(WHOLE, 2, [1, 1]), 0.1, [0, 0]), WHOLE);
  assert.equal(zoomAt(WHOLE, 1000, [0.5, 0.5]).scale, LARGEST);
  assert.ok(isWhole(zoomAt(WHOLE, 1.01, [0.5, 0.5])));
  assert.deepEqual(moveBy(WHOLE, 0.3, 0.3), WHOLE);
});

test("pressing twice goes closer and back", () => {
  const close = toggleAt(WHOLE, [0.2, 0.9]);
  assert.equal(zoomText(close), "2.5×");
  assert.deepEqual(toggleAt(close, [0.5, 0.5]), WHOLE);
});

test("the wheel enlarges the picture or moves the page, never both", () => {
  const wheel = new Wheel();
  // Wherever the page is, a new turn enlarges.
  assert.ok(wheel.enlarges(1000, -100, true));
  // Turning back ends at the whole picture and does not run on through the page.
  assert.ok(wheel.enlarges(2000, 100, false));
  assert.ok(wheel.enlarges(2100, 100, true));
  assert.ok(!wheel.enlarges(3000, 100, true));
  // Moving the page up, over the picture.
  wheel.elsewhere(5000);
  assert.ok(!wheel.enlarges(5100, -100, true));
  assert.ok(!wheel.enlarges(5300, -100, true));
  assert.ok(wheel.enlarges(6000, -100, true));
});

test("one turn of any wheel is one comfortable step", () => {
  // Chrome sends 100 or more for a notch, Firefox 3 lines, a touchpad a few points.
  for (const notch of [wheelFactor(-120, false), wheelFactor(-3, true)]) assert.ok(notch > 1.15 && notch < 1.35);
  assert.ok(wheelFactor(-4, false) < 1.02);
  near(wheelFactor(50, false) * wheelFactor(-50, false), 1);
});
