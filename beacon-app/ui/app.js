// Beacon front end. No libraries: CSS does the motion, this file does the logic.
// Device data is untrusted text, so it only ever goes in through textContent.
//
// How the list stays calm:
//  - Every device has ONE table row, created once. A scan never rebuilds the table.
//  - A row is touched only when one of its values really changed.
//  - Devices appear the moment they answer (the app streams them during the scan).
//  - A device that misses one scan is NOT removed: packets get lost. It goes only after
//    MISS_LIMIT scans in a row without an answer.
const { invoke } = window.__TAURI__.core;
const { listen } = window.__TAURI__.event;
const $ = (s, r = document) => r.querySelector(s);

const MISS_LIMIT = 3;
const THEME_KEY = "beacon-theme-v2";   // new key: everyone starts on light once
const SORT_KEY = "beacon-sort";

const S = {
  settings: { ranges: [], refresh_secs: 5, port: 47117 },
  remembered: false,
  rows: new Map(),         // serial -> row { dev, tr, cells, misses, order }
  order: 0,                // detection order counter
  busy: false,
  firstDone: false,        // has at least one scan finished since unlock
  timer: null,
  query: "",
  sort: { key: null, dir: 1 },
  seen: new Set(),         // serials seen in the scan that is running now
  emptyKey: "",
};

/* ── theme: light by default ───────────────────────────────────────────── */
function applyTheme(t) {
  document.documentElement.dataset.theme = t;
  try { localStorage.setItem(THEME_KEY, t); } catch (_) {}
}
(function initTheme() {
  let t = null;
  try { t = localStorage.getItem(THEME_KEY); } catch (_) {}
  document.documentElement.dataset.theme = t === "dark" ? "dark" : "light";
})();
$("#btn-theme").addEventListener("click", () =>
  applyTheme(document.documentElement.dataset.theme === "dark" ? "light" : "dark"));

/* ── small helpers ─────────────────────────────────────────────────────── */
const icon = (id) => $("#" + id).content.firstElementChild.cloneNode(true);
const setText = (el, v) => { v = String(v ?? ""); if (el.textContent !== v) el.textContent = v; };
const reduceMotion = () => matchMedia("(prefers-reduced-motion: reduce)").matches;

function urlOf(d) {
  const host = d.addr.includes(":") ? "[" + d.addr + "]" : d.addr;
  const p = d.identity.http_port;
  return "http://" + host + (p === 80 ? "" : ":" + p) + "/";
}
function ipNum(ip) {
  const p = String(ip).split(".").map(Number);
  return p.length === 4 && p.every((n) => n >= 0 && n < 256) ? ((p[0] * 256 + p[1]) * 256 + p[2]) * 256 + p[3] : Infinity;
}
function pill(text, mode) {
  setText($("#pill-text"), text);
  const cls = "pill" + (mode ? " " + mode : "");
  if ($("#pill").className !== cls) $("#pill").className = cls;
}
const clock = () => new Date().toLocaleTimeString([], { hour: "2-digit", minute: "2-digit", second: "2-digit" });

function tweenCount(el, to) {
  const from = Number(el.textContent) || 0;
  if (from === to) return;
  if (reduceMotion()) { el.textContent = to; return; }
  const t0 = performance.now(), dur = 400;
  (function step(t) {
    const k = Math.min(1, (t - t0) / dur), e = 1 - Math.pow(1 - k, 3);
    el.textContent = Math.round(from + (to - from) * e);
    if (k < 1) requestAnimationFrame(step);
  })(t0);
}

/* ── views ─────────────────────────────────────────────────────────────── */
function showLogin() {
  $("#app").hidden = true;
  $("#login").hidden = false;
  window.loginFx && window.loginFx.start();
  $("#l-secret").value = "";
  $("#l-secret").focus();
}
function showApp() {
  $("#login").hidden = true;
  window.loginFx && window.loginFx.stop();
  $("#app").hidden = false;
  startFresh();
  scan(true);
}
function startFresh() {
  clearTimeout(S.timer);
  for (const r of S.rows.values()) r.tr.remove();
  S.rows.clear();
  S.firstDone = false;
  S.emptyKey = "";
  S.order = 0;
  pill("Ready");
  refreshView();
}

$("#l-eye").addEventListener("click", () => {
  const i = $("#l-secret"), on = i.type === "password";
  i.type = on ? "text" : "password";
  $("#l-eye").setAttribute("aria-pressed", String(on));
  $("#l-eye").setAttribute("aria-label", on ? "Hide secret" : "Show secret");
});

$("#login-form").addEventListener("submit", async (e) => {
  e.preventDefault();
  const err = $("#l-error");
  err.hidden = true;
  try {
    await invoke("unlock", { secret: $("#l-secret").value, remember: $("#l-remember").checked });
    S.remembered = $("#l-remember").checked;
    $("#l-secret").value = "";
    showApp();
  } catch (x) {
    err.textContent = String(x);
    err.hidden = false;
    const card = $("#login-form");
    card.classList.remove("shake"); void card.offsetWidth; card.classList.add("shake");
  }
});

/* ── rows ──────────────────────────────────────────────────────────────── */
function cmp(a, b) {
  const { key, dir } = S.sort;
  if (!key) return a.order - b.order;
  let r;
  if (key === "ip") r = ipNum(a.dev.addr) - ipNum(b.dev.addr);
  else {
    const f = key === "model" ? "model" : key;
    r = String(a.dev.identity[f] ?? "").localeCompare(String(b.dev.identity[f] ?? ""), undefined, { numeric: true, sensitivity: "base" });
  }
  if (r === 0) r = a.dev.identity.serial.localeCompare(b.dev.identity.serial, undefined, { numeric: true });
  return r * dir || (a.order - b.order);
}

function createRow(dev) {
  const tr = document.createElement("tr");
  const c = {};
  const cell = (cls) => { const td = document.createElement("td"); if (cls) td.className = cls; tr.appendChild(td); return td; };

  const t0 = cell();
  const wrap = document.createElement("span");
  wrap.className = "cell-model";
  const dot = document.createElement("span"); dot.className = "dot";
  c.model = document.createElement("span");
  wrap.append(dot, c.model);
  t0.appendChild(wrap);

  c.serial = cell("mono");
  c.host = cell("mono c-host");

  const ipTd = cell();
  const ipWrap = document.createElement("span"); ipWrap.className = "ipcell";
  c.ip = document.createElement("span"); c.ip.className = "mono";
  const cp = document.createElement("button");
  cp.type = "button"; cp.className = "icon-btn"; cp.title = "Copy IP address"; cp.setAttribute("aria-label", "Copy IP address");
  cp.appendChild(icon("ic-copy"));
  ipWrap.append(c.ip, cp);
  ipTd.appendChild(ipWrap);

  c.ver = cell("c-ver mono");

  const act = cell("c-act");
  const open = document.createElement("button");
  open.type = "button"; open.className = "btn open";
  open.append(document.createTextNode("Open web UI"), icon("ic-out"));
  act.appendChild(open);

  const row = { dev, tr, cells: c, misses: 0, order: ++S.order };
  cp.addEventListener("click", async () => {
    try { await navigator.clipboard.writeText(row.dev.addr); } catch (_) { return; }
    cp.classList.add("done"); cp.replaceChildren(icon("ic-check"));
    setTimeout(() => { cp.classList.remove("done"); cp.replaceChildren(icon("ic-copy")); }, 1400);
  });
  open.addEventListener("click", () =>
    invoke("open_device", { url: urlOf(row.dev) }).catch((x) => pill(String(x), "err")));
  fillRow(row);
  return row;
}

// Writes values into the row, touching only what changed.
function fillRow(r) {
  const i = r.dev.identity, c = r.cells;
  setText(c.model, i.model || "MEVEIC");
  setText(c.serial, i.serial);
  setText(c.host, i.hostname);
  setText(c.ip, r.dev.addr);
  setText(c.ver, i.version);
  const h = !matches(r);
  if (r.tr.hidden !== h) r.tr.hidden = h;
}

function matches(r) {
  if (!S.query) return true;
  const i = r.dev.identity;
  return [i.model, i.serial, i.hostname, r.dev.addr, i.version].some((v) => String(v || "").toLowerCase().includes(S.query));
}

const body = () => $("#rows");

function insertRow(r) {
  const tb = body();
  if (!S.sort.key) { tb.appendChild(r.tr); return; }            // detection order: newest at the bottom
  for (const o of S.rows.values()) {
    if (o !== r && o.tr.parentNode === tb && cmp(r, o) < 0) { tb.insertBefore(r.tr, o.tr); return; }
  }
  tb.appendChild(r.tr);
}

function upsert(dev) {
  const key = dev.identity.serial;
  S.seen.add(key);
  let r = S.rows.get(key);
  if (!r) {
    r = createRow(dev);
    S.rows.set(key, r);
    if (!reduceMotion()) {
      r.tr.classList.add("enter");
      r.tr.addEventListener("animationend", () => r.tr.classList.remove("enter"), { once: true });
    }
    insertRow(r);
    refreshView();
  } else {
    const changedAddr = r.dev.addr !== dev.addr;
    r.dev = dev;
    fillRow(r);
    if (changedAddr && S.sort.key === "ip") applySort();
  }
  r.misses = 0;
}

function removeRow(r) {
  S.rows.delete(r.dev.identity.serial);
  if (reduceMotion()) r.tr.remove();
  else { r.tr.classList.add("leave"); setTimeout(() => r.tr.remove(), 260); }
  refreshView();
}

// Called when a scan has finished with the list of everything it saw.
function finishScan(found) {
  const seen = new Set(found.map((d) => d.identity.serial));
  for (const d of found) if (!S.seen.has(d.identity.serial)) upsert(d);   // safety net if an event was missed
  for (const r of [...S.rows.values()]) {
    if (seen.has(r.dev.identity.serial)) continue;
    if (++r.misses >= MISS_LIMIT) removeRow(r);
  }
}

/* ── view state (count + empty state), only written when it changes ─────── */
function refreshView() {
  tweenCount($("#count"), S.rows.size);
  setText($("#count-word"), S.rows.size === 1 ? "device online" : "devices online");

  let visible = 0;
  for (const r of S.rows.values()) if (!r.tr.hidden) visible++;
  const key = visible ? "list" : S.rows.size ? "nomatch" : S.firstDone ? "none" : "looking";
  if (key === S.emptyKey) return;
  S.emptyKey = key;
  $("#table").hidden = key !== "list";
  $("#empty").hidden = key === "list";
  const txt = {
    looking: ["Looking for devices…", "Devices show up here the moment they answer.", false],
    none: ["No devices found yet", "Make sure this computer is on the same network as your devices. Devices on other VLANs need their range added in Settings.", true],
    nomatch: ["No match", "Nothing matches that search.", false],
  }[key];
  if (txt) {
    setText($("#empty-title"), txt[0]);
    setText($("#empty-text"), txt[1]);
    $("#empty-btn").hidden = !txt[2];
  }
}

/* ── scanning ──────────────────────────────────────────────────────────── */
async function scan(manual) {
  if (S.busy) { if (manual) { pill("Scanning…", "busy"); } return; }
  S.busy = true;
  S.seen = new Set();
  if (manual) { pill("Scanning…", "busy"); $("#btn-scan").disabled = true; }
  try {
    const found = await invoke("scan_now");
    finishScan(found);
    S.firstDone = true;
    pill("Updated " + clock());
  } catch (x) {
    pill(String(x), "err");
  } finally {
    S.busy = false;
    $("#btn-scan").disabled = false;
    refreshView();
    scheduleNext();
  }
}

function scheduleNext() {
  clearTimeout(S.timer);
  S.timer = setTimeout(() => {
    if ($("#app").hidden || document.hidden) { scheduleNext(); return; }   // idle while hidden
    scan(false);
  }, S.settings.refresh_secs * 1000);
}
document.addEventListener("visibilitychange", () => { if (!document.hidden && !$("#app").hidden) scan(false); });
$("#btn-scan").addEventListener("click", () => scan(true));

listen("beacon-device", (e) => { if (!$("#app").hidden) upsert(e.payload); });

/* ── search and sort ───────────────────────────────────────────────────── */
$("#q").addEventListener("input", (e) => {
  S.query = e.target.value.trim().toLowerCase();
  for (const r of S.rows.values()) r.tr.hidden = !matches(r);
  refreshView();
});
$("#empty-btn").addEventListener("click", openDrawer);

function applySort() {
  const list = [...S.rows.values()].sort(cmp);
  const tb = body();
  for (const r of list) if (r.tr.parentNode === tb) tb.appendChild(r.tr);
}
function paintSortHeaders() {
  document.querySelectorAll("#table th[data-key]").forEach((th) => {
    const on = th.dataset.key === S.sort.key;
    th.setAttribute("aria-sort", on ? (S.sort.dir === 1 ? "ascending" : "descending") : "none");
  });
}
document.querySelectorAll("#table th[data-key] .sort").forEach((b) =>
  b.addEventListener("click", () => {
    const key = b.parentElement.dataset.key;
    if (S.sort.key !== key) S.sort = { key, dir: 1 };
    else if (S.sort.dir === 1) S.sort.dir = -1;
    else S.sort = { key: null, dir: 1 };                 // third click: back to detection order
    try { localStorage.setItem(SORT_KEY, JSON.stringify(S.sort)); } catch (_) {}
    paintSortHeaders();
    applySort();
  }));
try {
  const saved = JSON.parse(localStorage.getItem(SORT_KEY) || "null");
  if (saved && ["model", "serial", "hostname", "ip", "version"].includes(saved.key)) S.sort = { key: saved.key, dir: saved.dir === -1 ? -1 : 1 };
} catch (_) {}
paintSortHeaders();

/* ── settings drawer ───────────────────────────────────────────────────── */
let refreshVal = 5;
function setSeg(v) {
  refreshVal = v;
  document.querySelectorAll("#d-refresh button").forEach((b) => b.setAttribute("aria-checked", String(Number(b.dataset.v) === v)));
}
document.querySelectorAll("#d-refresh button").forEach((b) => b.addEventListener("click", () => setSeg(Number(b.dataset.v))));

function openDrawer() {
  $("#d-ranges").value = S.settings.ranges.join("\n");
  $("#d-port").value = S.settings.port;
  setSeg([5, 10, 30, 60].includes(S.settings.refresh_secs) ? S.settings.refresh_secs : 5);
  $("#d-secret-state").textContent = S.remembered
    ? "Saved on this computer. Beacon unlocks itself next time."
    : "Kept in memory for this session only.";
  $("#d-msg").hidden = true;
  $("#scrim").hidden = false;
  const d = $("#drawer");
  d.classList.add("open");
  d.setAttribute("aria-hidden", "false");
  d.focus();
}
function closeDrawer() {
  $("#drawer").classList.remove("open");
  $("#drawer").setAttribute("aria-hidden", "true");
  $("#scrim").hidden = true;
  $("#btn-settings").focus();
}
$("#btn-settings").addEventListener("click", openDrawer);
$("#d-close").addEventListener("click", closeDrawer);
$("#scrim").addEventListener("click", closeDrawer);
document.addEventListener("keydown", (e) => { if (e.key === "Escape" && $("#drawer").classList.contains("open")) closeDrawer(); });

$("#d-save").addEventListener("click", async () => {
  const next = {
    ranges: $("#d-ranges").value.split("\n").map((s) => s.trim()).filter(Boolean),
    refresh_secs: refreshVal,
    port: Number($("#d-port").value) || 47117,
  };
  try {
    await invoke("save_settings", { settings: next });
    S.settings = await invoke("get_settings");
    closeDrawer();
    startFresh();           // new ranges or port: start the list again
    scan(true);
  } catch (x) {
    $("#d-msg").textContent = String(x);
    $("#d-msg").hidden = false;
  }
});

$("#d-lock").addEventListener("click", async () => {
  await invoke("lock");
  closeDrawer();
  clearTimeout(S.timer);
  S.remembered = false;
  startFresh();
  showLogin();
});

/* ── boot ──────────────────────────────────────────────────────────────── */
(async () => {
  S.settings = await invoke("get_settings");
  const st = await invoke("app_status");
  S.remembered = st.remembered;
  if (st.unlocked) showApp(); else showLogin();
})();