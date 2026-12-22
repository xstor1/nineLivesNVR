import assert from "node:assert/strict";
import { test } from "node:test";
import { playlistUrl, rangesUrl } from "./api.ts";

// The server refuses fractions, so playback stopped at the end of a recording
// instead of going on.
test("times are asked for in whole milliseconds", () => {
  assert.equal(rangesUrl("gate", 1000.4, 2000.2), "/api/cameras/gate/recordings?from=1000&to=2001");
  assert.equal(playlistUrl("gate", 1000.4, 2000.2), "/api/cameras/gate/playlist.m3u8?from=1000&to=2001");
});
