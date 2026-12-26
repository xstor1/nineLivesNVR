import assert from "node:assert/strict";
import { readdirSync, readFileSync } from "node:fs";
import { test } from "node:test";
import { copyText } from "./copy.ts";

/** As much of a page as copying needs. Only what is inside of an open dialog can be selected. */
function page(dialog: boolean) {
  const copied: string[] = [];
  let selected = "";
  const place = (reachable: boolean) => ({ append: (field: { reachable: boolean }) => (field.reachable = reachable) });
  const document = {
    activeElement: null,
    body: place(!dialog),
    querySelector: () => (dialog ? place(true) : null),
    createElement: () => {
      const field = { value: "", reachable: false, style: {}, remove() {}, select: () => (selected = field.reachable ? field.value : "") };
      return field;
    },
    execCommand: () => selected !== "" && copied.push(selected) > 0,
  };
  Object.assign(globalThis, { document, HTMLElement: class {} });
  return copied;
}

test("text is copied without HTTPS, also from a dialog", async () => {
  // There is no navigator.clipboard here, as in a browser over plain HTTP.
  for (const dialog of [false, true]) {
    const copied = page(dialog);
    assert.equal(await copyText("nvr_1"), true);
    assert.deepEqual(copied, ["nvr_1"]);
  }
});

test("nothing uses the clipboard that is missing without HTTPS", () => {
  const folder = new URL(".", import.meta.url);
  const uses = readdirSync(folder)
    .filter((name) => /\.(svelte|ts)$/.test(name) && !name.endsWith(".test.ts"))
    .filter((name) => readFileSync(new URL(name, folder), "utf8").includes("navigator.clipboard"));
  assert.deepEqual(uses, ["copy.ts"]);
});
