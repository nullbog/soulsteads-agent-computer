import assert from "node:assert/strict";
import fs from "node:fs";
import test from "node:test";
import vm from "node:vm";

const source = fs.readFileSync(process.argv[2] ?? new URL("../src/web/browser.js", import.meta.url), "utf8");
const reply = (status, body) => ({status, ok: status >= 200 && status < 300, json: async () => body});
const frame = (epoch = null) => reply(200, {manual: epoch !== null, epoch, tab: 1, png: "iVBORw0KGgoAAAA="});

async function viewer() {
  const elements = new Map();
  const pending = [];
  const sent = [];
  const event = {preventDefault() {}};
  const $ = (id) => {
    if (!elements.has(id)) elements.set(id, {
      value: "", textContent: "", events: {},
      addEventListener(name, listener) { this.events[name] = listener; },
      setAttribute() {}, removeAttribute() {},
    });
    return elements.get(id);
  };
  vm.runInNewContext(source, {
    document: {getElementById: $, querySelectorAll: () => [], body: {dataset: {}}},
    setTimeout() {},
    async fetch(url, opts) {
      assert.equal(url, "/api");
      const json = JSON.parse(opts.body);
      sent.push(json);
      const next = pending.shift();
      assert.ok(next, "no unexpected dispatch");
      assert.equal(json.op, next[0]);
      return next[1]();
    },
  });
  const queue = (op, response) => pending.push([op, () => response]);
  $("secret").value = "test-key";
  queue("frame", frame());
  await $("connect").events.submit(event);
  queue("take", reply(200, {epoch: 1}));
  queue("frame", frame(1));
  await $("take").onclick();
  assert.equal($("mode").textContent, "You’re in control");
  const typeCalls = () => sent.filter(x => x.op === "type");
  const submit = () => $("input").events.submit(event);
  $("typed").value = "takeover draft";
  return {$, queue, typeCalls, submit};
}

test("busy refusal preserves the draft and does not resend", async () => {
  const v = await viewer();
  v.queue("type", reply(409, {error: "Browser busy"}));
  await v.submit();
  assert.equal(v.$("typed").value, "takeover draft");
  assert.match(v.$("status").textContent, /not sent/);
  assert.equal(v.typeCalls().length, 1);
});

test("lost acknowledgement preserves the draft and warns before retrying", async () => {
  const v = await viewer();
  const lost = Promise.reject(new Error("disconnected"));
  lost.catch(() => {});
  v.queue("type", lost);
  await v.submit();
  assert.equal(v.$("typed").value, "takeover draft");
  assert.match(v.$("status").textContent, /check the page before sending again/i);
  assert.equal(v.typeCalls().length, 1);
});

test("success clears the submitted draft even if frame refresh fails", async () => {
  const v = await viewer();
  v.queue("type", reply(200, {inserted: true}));
  v.queue("frame", reply(409, {error: "Browser busy"}));
  await v.submit();
  assert.equal(v.$("typed").value, "");
  assert.match(v.$("status").textContent, /text was sent/i);
  assert.equal(v.typeCalls().length, 1);
});

test("acknowledgement leaves new edits alone", async () => {
  const v = await viewer();
  let deliver;
  v.queue("type", new Promise(resolve => { deliver = resolve; }));
  v.queue("frame", frame(1));
  const submitted = v.submit();
  assert.equal(v.$("typed").value, "takeover draft");
  v.$("typed").value = "next draft";
  v.$("typed").events.input();
  deliver(reply(200, {inserted: true}));
  await submitted;
  assert.equal(v.$("typed").value, "next draft");
  assert.equal(v.$("status").textContent, "");
  assert.deepEqual(v.typeCalls().map(x => x.text), ["takeover draft"]);
});

test("normal acknowledgement clears the submitted draft", async () => {
  const v = await viewer();
  v.queue("type", reply(200, {inserted: true}));
  v.queue("frame", frame(1));
  await v.submit();
  assert.equal(v.$("typed").value, "");
  assert.equal(v.$("status").textContent, "");
  assert.equal(v.typeCalls().length, 1);
});
