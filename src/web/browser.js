"use strict";

const $ = (id) => document.getElementById(id);
let key = "", control = null, tab = null, active = false, busy = false, connected = false;
let polling = null;
let draftVersion = 0;
class InputRefused extends Error {}
const png = /^iVBORw0KGgo[A-Za-z0-9+/=]+$/;
const supported = new Set(["Tab", "Shift+Tab", "Enter", "Escape", "ArrowLeft", "ArrowRight",
  "ArrowUp", "ArrowDown", "Home", "End", "Backspace", "Delete"]);
const setStatus = (message = "") => { $("status").textContent = message; };

async function request(op, args = {}) {
  const result = await fetch("/api", {
    method: "POST", cache: "no-store", credentials: "omit",
    headers: { Authorization: "Bearer " + key, "Content-Type": "application/json" },
    body: JSON.stringify({ op, ...args })
  });
  if (result.status === 403) throw new InputRefused("Viewer access denied. Check the key and reconnect.");
  if (!result.ok) {
    let message = "The browser viewer is unavailable.";
    try { message = (await result.json()).error || message; } catch {}
    if (result.status === 409 && message === "Browser busy") throw new InputRefused(message);
    throw new Error(message);
  }
  return result.json();
}

function draw(frame) {
  if (!frame.manual || frame.epoch !== control) control = null;
  const mine = control !== null;
  active = typeof frame.png === "string" && png.test(frame.png);
  tab = active ? frame.tab : null;
  $("mode").textContent = mine ? "You’re in control" : frame.manual ? "Agent paused" : active ? "Watching" : "Waiting";
  $("screen").hidden = !active;
  if (active) $("screen").src = "data:image/png;base64," + frame.png;
  else $("screen").removeAttribute("src");
  $("empty").hidden = active;
  $("take").disabled = !active || mine;
  $("return").disabled = !mine;
  $("input").hidden = !mine || !active;
  document.body.dataset.manual = String(mine);
}

async function refresh() { draw(await request("frame")); }
async function loop() {
  if (!connected) return;
  if (!busy && !document.hidden) {
    polling = refresh();
    try { await polling; }
    catch (error) { if (!busy && error.message !== "Browser busy") setStatus(error.message); }
    finally { polling = null; }
  }
  setTimeout(loop, 850);
}
$("connect").addEventListener("submit", async (event) => {
  event.preventDefault();
  if (busy) return;
  busy = true;
  key = $("secret").value.trim();
  $("secret").value = "";
  try {
    await refresh();
    $("connect").hidden = true;
    $("viewer").hidden = false;
    setStatus();
    connected = true;
    setTimeout(loop, 850);
  } catch (error) { key = ""; setStatus(error.message); }
  finally { busy = false; }
});

async function act(op, args = {}, onAcknowledged = null) {
  if (!connected || (op !== "take" && control === null)) return;
  if (busy) { setStatus("An input is in progress. Try again in a moment."); return; }
  // Bind the event to what the user saw, even if a frame is in flight.
  const target = { ...args, epoch: control, tab };
  busy = true;
  $("viewer").setAttribute("aria-busy", "true");
  let acknowledged = false;
  try {
    if (polling) await polling.catch(() => {});
    const result = await request(op, target);
    acknowledged = true;
    if (onAcknowledged) onAcknowledged();
    if (op === "take") control = result.epoch;
    if (op === "return") { control = null; $("typed").value = ""; }
    await refresh();
    setStatus();
  } catch (error) {
    if (!onAcknowledged) setStatus(error.message);
    else if (acknowledged) setStatus("Text was sent, but the view could not refresh.");
    else if (error instanceof InputRefused) setStatus(`${error.message} Text was not sent; your draft is still here.`);
    else setStatus("Could not confirm delivery. Check the page before sending again.");
  }
  finally { busy = false; $("viewer").setAttribute("aria-busy", "false"); }
}
$("take").onclick = () => act("take");
$("return").onclick = () => act("return");
$("screen").onclick = (event) => {
  if (!active || control === null) return;
  const rect = event.currentTarget.getBoundingClientRect();
  const x = Math.floor((event.clientX - rect.x) * 1024 / rect.width);
  const y = Math.floor((event.clientY - rect.y) * 768 / rect.height);
  act("click", { x, y });
};
$("screen").addEventListener("keydown", (event) => {
  if (control === null || event.ctrlKey || event.metaKey || event.altKey) return;
  const key = event.shiftKey && event.key === "Tab" ? "Shift+Tab" : event.key;
  // Keep Tab available to leave the remote view with a keyboard.
  if (key === "Tab" || key === "Shift+Tab") return;
  if (supported.has(key)) { event.preventDefault(); act("key", { key }); }
  else if ([...key].length === 1) { event.preventDefault(); act("type", {text: key}); }
});
$("typed").addEventListener("input", () => { draftVersion += 1; });
$("input").addEventListener("submit", (event) => {
  event.preventDefault();
  const draft = $("typed");
  const text = draft.value;
  const version = draftVersion;
  if (text) return act("type", { text }, () => {
    if (draftVersion === version && draft.value === text) draft.value = "";
  });
});
for (const button of document.querySelectorAll("[data-key]")) {
  button.onclick = () => act("key", {key: button.dataset.key});
}
for (const button of document.querySelectorAll("[data-scroll]")) {
  button.onclick = () => act("scroll", {delta_y: Number(button.dataset.scroll)});
}
