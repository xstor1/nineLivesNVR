import assert from "node:assert/strict";
import { test } from "node:test";
import { type Found, HttpError } from "./api.ts";
import { called, nameless, plainPlate, platesOf, reason } from "./people.ts";

const seen = (id: number, plate: string | null, plate_name: string | null = null) =>
  ({ id, recognised: { face: false, person: null, name: null, plate, plate_name } }) as Found;

test("each plate is shown once, with its newest event", () => {
  const list = platesOf([seen(5, "1AB0234", "Our car"), seen(4, null), seen(3, "7XY9999"), seen(2, "1ABO234", "Our car")]);
  assert.deepEqual(
    list.map((p) => [p.text, p.name, p.last.id, p.count]),
    [
      ["1AB0234", "Our car", 5, 2],
      ["7XY9999", null, 3, 1],
    ],
  );
  assert.equal(plainPlate("1ab o2-i4"), "1AB0214");
});

test("a face with a new name does not come back while the server still compares", () => {
  const face = (id: number, face: boolean) => ({ id, recognised: { face } }) as Found;
  const faces = [face(3, true), face(2, true)];
  assert.deepEqual(
    nameless(faces, new Set([3])).map((e) => e.id),
    [2],
  );
  assert.equal(nameless(faces, new Set()).length, 2);
  // The server knows that it was deleted, but the list was made before.
  assert.deepEqual(nameless([face(3, false), face(2, true)], new Set()).map((e) => e.id), [2]);
});

test("a known name is not added twice", () => {
  const people = [{ id: 1, name: "Anna K.", pictures: [] }];
  assert.equal(called(people, " anna  k. ")?.id, 1);
  assert.equal(called(people, "Anna"), undefined);
});

test("mistakes are explained", () => {
  assert.match(reason(new HttpError(409)), /name already/);
  assert.match(reason(new HttpError(404)), /not exist/);
  assert.match(reason(new TypeError("x")), /Try again/);
});
