import assert from "node:assert/strict";
import { test } from "node:test";
import { deviceOf, hindrance, refusalOf, toBytes, toText, troubleOf } from "./passkey.ts";

test("bytes go to the server and back unchanged", () => {
  const all = Uint8Array.from({ length: 256 }, (_, i) => i);
  for (const length of [0, 1, 2, 3, 255, 256]) {
    const text = toText(all.slice(0, length).buffer);
    assert.match(text, /^[\w-]*$/);
    assert.deepEqual(toBytes(text), all.slice(0, length));
  }
  assert.equal(toText(Uint8Array.of(251, 255, 254).buffer), "-__-");
});

test("the page says why it cannot have passkeys, before anybody tries", () => {
  const at = (hostname: string, secure: boolean, known = true) => hindrance({ hostname, secure, known });
  assert.equal(at("nvr.example.com", true), undefined);
  assert.equal(at("localhost", true), undefined);
  assert.equal(at("192.168.0.10", false, false), "address");
  // With HTTPS the browser would know them, but refuse numbers.
  assert.equal(at("192.168.0.10", true), "address");
  assert.equal(at("[::1]", true), "address");
  assert.equal(at("nvr.example.com", false, false), "address");
  assert.equal(at("nvr.example.com", true, false), "browser");
});

test("a device gets a name to begin with", () => {
  assert.equal(deviceOf("Mozilla/5.0 (iPhone; CPU iPhone OS 26_0 like Mac OS X)"), "iPhone");
  assert.equal(deviceOf("Mozilla/5.0 (Linux; Android 16; Pixel 9)"), "Android phone");
  assert.equal(deviceOf("Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7)"), "Mac");
  assert.equal(deviceOf("something"), "");
});

test("a question that is too old is no reason to give up a passkey", () => {
  assert.match(refusalOf(401), /password/);
  assert.match(refusalOf(409), /again/);
  assert.doesNotMatch(refusalOf(409), /password|known/);
  assert.match(refusalOf(0), /does not answer/);
});

test("who closes the window of the browser made no mistake", () => {
  assert.equal(troubleOf(new DOMException("", "NotAllowedError")), "");
  assert.match(troubleOf(new DOMException("", "InvalidStateError")), /already/);
  assert.match(troubleOf(new TypeError("x")), /Try again/);
});
