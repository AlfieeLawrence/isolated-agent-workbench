"use strict";
const $ = (id) => document.getElementById(id);
const canvas = $("screen");
const pen = canvas.getContext("2d", { alpha: false, desynchronized: true });
const isMac = /Mac/.test(navigator.platform);
let socket = null;
let live = false;
let host = { running: false, internet: false, busy: null, note: null, box: "" };
let session = null;
let folder = "";
let tab = "activity";
let wantCopy = false;

// Text from the guest is only ever set as text, never as markup.
function make(tag, text, className) {
  const node = document.createElement(tag);
  if (text != null) node.textContent = text;
  if (className) node.className = className;
  return node;
}
function button(text, action, className) {
  const node = make("button", text, className);
  node.type = "button";
  node.addEventListener("click", action);
  return node;
}
let toastTimer = 0;
function toast(text) {
  $("toast").textContent = text;
  $("toast").hidden = false;
  clearTimeout(toastTimer);
  toastTimer = setTimeout(() => { $("toast").hidden = true; }, 5000);
}
async function call(path, body) {
  const options = body === undefined ? {} : {
    method: "POST",
    headers: { "content-type": "application/json" },
    body: JSON.stringify(body),
  };
  const reply = await fetch(path, options);
  const data = await reply.json().catch(() => ({}));
  if (!reply.ok) throw new Error(data.error || "The viewer could not do that.");
  return data;
}
async function act(path, body, done) {
  setTimeout(readHost, 60);
  try {
    await call(path, body ?? {});
    if (done) toast(done);
    return true;
  } catch (error) {
    toast(error.message === "Failed to fetch" ? "The viewer program is not running." : error.message);
    return false;
  } finally {
    readHost();
  }
}
/** The first click asks, the second does it. */
function twice(node, ask, action) {
  const label = node.textContent;
  let timer = 0;
  node.addEventListener("click", () => {
    if (timer) {
      clearTimeout(timer);
      timer = 0;
      node.textContent = label;
      action();
      return;
    }
    node.textContent = ask;
    timer = setTimeout(() => { timer = 0; node.textContent = label; }, 4000);
  });
  return node;
}

// Picture ------------------------------------------------------------------
let drawing = Promise.resolve();
function send(message) {
  if (socket && socket.readyState === 1) socket.send(JSON.stringify(message));
}
function received(event) {
  const view = new DataView(event.data);
  const kind = view.getUint8(0);
  if (kind === 0x46) {
    const seq = view.getUint32(1);
    const last = view.getUint8(5) === 1;
    const x = view.getUint16(6), y = view.getUint16(8);
    const width = view.getUint16(10);
    // Decoding starts at once; drawing keeps the order.
    const image = width
      ? createImageBitmap(new Blob([new Uint8Array(event.data, 14)], { type: "image/png" }))
      : Promise.resolve(null);
    drawing = drawing.then(async () => {
      const part = await image.catch(() => null);
      if (part) { pen.drawImage(part, x, y); part.close(); }
      if (last) {
        send({ t: "ack", seq });
        if (!live) { live = true; render(); }
      }
    });
    return;
  }
  const text = new TextDecoder().decode(new Uint8Array(event.data, 1));
  if (kind === 0x53) { session = JSON.parse(text); render(); }
  if (kind === 0x43 && wantCopy) {
    wantCopy = false;
    if (!text) { toast("The guest clipboard is empty."); return; }
    navigator.clipboard.writeText(text).then(
      () => toast("Copied to this computer."),
      () => toast("Your browser blocked the copy. Click the page and try again."));
  }
}
function connect() {
  if (socket || !host.running) return;
  socket = new WebSocket("ws://" + location.host + "/ws");
  socket.binaryType = "arraybuffer";
  socket.onmessage = received;
  socket.onclose = () => {
    socket = null; live = false; render();
    setTimeout(async () => { await readHost(); connect(); }, 500);
  };
}
async function readHost() {
  try { host = await call("/host.json"); }
  catch { host = { ...host, running: false, busy: null, offline: true }; }
  render();
  connect();
}

// State --------------------------------------------------------------------
let shownAsks = "";
let shownEvents = "";
function render() {
  const usable = host.running && live;
  $("dot").className = usable ? "live" : host.busy ? "wait" : "";
  $("state").textContent = host.busy || (host.offline ? "Viewer closed" : !host.running ? "Stopped" : live ? (session?.busy ? "AI is working" : "Running") : "Connecting");
  $("cover").hidden = usable && !host.busy;
  $("cover-title").textContent = host.busy || (host.offline ? "The viewer program is closed" : host.running ? "Connecting to the guest" : "The guest is stopped");
  $("cover-text").textContent = host.busy ? "This page updates when it is done."
    : host.offline ? "Start it again in your terminal, then open the new address it gives you."
    : host.running ? "" : host.note || "Nothing is running in the guest. Your files and settings are kept.";
  $("start").hidden = !!host.busy || host.running || !!host.offline;
  $("stop").disabled = !host.running && !host.busy;
  for (const id of ["copy", "picture", "private"]) $(id).disabled = !usable;
  $("internet").disabled = !host.running || !!host.busy;
  $("internet").setAttribute("aria-pressed", host.internet);
  $("internet").textContent = host.internet ? "Internet on" : "Internet off";
  $("box").textContent = host.box;
  if (!session) return;
  $("private").setAttribute("aria-pressed", session.private);
  $("private").textContent = session.private ? "Hidden from AI" : "Hide from AI";
  for (const node of document.querySelectorAll("[data-mode]")) {
    node.setAttribute("aria-checked", node.dataset.mode === session.mode);
    node.disabled = !usable;
  }
  const seen = session.client_seen_ms;
  $("client").textContent = !seen ? "No AI client has used the guest yet."
    : "AI client last active at " + clock(seen) + ".";
  drawPointer();
  drawAsks();
  drawEvents();
}
const clock = (ms) => new Date(ms).toLocaleTimeString("en-GB");
function drawPointer() {
  const at = session?.pointer;
  const show = live && at && Date.now() - at.at_ms < 6000;
  $("pointer").hidden = !show;
  if (show) {
    const scale = canvas.clientWidth / canvas.width;
    $("pointer").style.transform = "translate(" + at.x * scale + "px," + at.y * scale + "px)";
  }
}
function words(request) {
  switch (request.kind) {
    case "internet_on": return ["Switch Internet on?", request.reason + "\n\nPublic websites only. It stays on until you switch it off.", "Switch on"];
    case "install_packages": return ["Install " + request.packages.join(", ") + "?", request.reason + "\n\nThis restarts the guest desktop. Save your work first.", "Install"];
    case "study_site": return ["Study this website?", request.origin + "\n\nThe AI wants to read its public pages for a design.", "Allow"];
    default: return ["Let the AI do this?", request.summary, "Allow once"];
  }
}
function drawAsks() {
  const waiting = session.approvals.filter((item) => item.state === "pending");
  const key = waiting.map((item) => item.id + item.digest).join();
  if (key === shownAsks) return;
  shownAsks = key;
  document.title = waiting.length ? "Waiting for you: guest desktop" : "Guest desktop";
  $("asks").replaceChildren(...waiting.map((item) => {
    const [title, text, yes] = words(item.request);
    const card = make("div", null, "ask");
    const row = make("div", null, "row");
    const answer = (approve) => async () => {
      for (const node of row.children) node.disabled = true;
      const ok = await act("/decide", { id: item.id, digest: item.digest, approve });
      if (!ok) for (const node of row.children) node.disabled = false;
      // Take the answered card away now, so it is not mistaken for the next request
      // while the guest's next state update is on its way.
      else if (card.isConnected) {
        card.remove();
        shownAsks = null;
      }
    };
    row.append(button(yes, answer(true), "main"), button("Don't allow", answer(false)));
    card.append(make("h2", title), make("p", text), row);
    return card;
  }));
}
const did = { desktop_observe: "Looked at the screen", desktop_execute: "Used the desktop", desktop_open: "Opened", desktop_stop: "Paused itself", terminal_run: "Ran", terminal_read: "Read the terminal", terminal_keys: "Pressed in the terminal", files_list: "Listed files", files_read: "Read a file", files_write: "Wrote a file", web_read: "Read a page", approval_request: "Asked you", approval_status: "Checked for your answer", project_create: "Started a project", project_inspect: "Studied a site", project_decision: "Project decision", project_build: "Wrote project files", project_check: "Checked the project", project_export: "Prepared the handoff", privacy_status: "Checked privacy", voice_transcribe: "Transcribed a recording" };
function drawEvents() {
  const key = session.events.length + ":" + (session.events.at(-1)?.at_ms ?? 0) + JSON.stringify(session.projects);
  if (key === shownEvents) return;
  shownEvents = key;
  const rows = [...session.events].reverse().map((event) => {
    const row = make("li");
    const same = !event.detail || event.detail === event.tool;
    row.append(make("strong", did[event.tool] || event.tool.replaceAll("_", " ")));
    if (!same) row.append(make("code", event.detail));
    row.append(make("small", clock(event.at_ms) + (event.result === "ok" ? "" : "  " + event.result), event.result === "ok" ? "" : "bad"));
    return row;
  });
  $("events").replaceChildren(...(rows.length ? rows : [make("li", "Nothing yet.", "empty")]));
  $("projects").replaceChildren();
  if (session.projects.length) {
    const list = make("ul");
    for (const project of session.projects) {
      const row = make("li", project.project_name);
      row.append(make("small", "Stage: " + project.stage.replaceAll("_", " ")));
      list.append(row);
    }
    $("projects").append(make("h2", "Projects"), list);
  }
}

// Input --------------------------------------------------------------------
const input = (event) => send({ t: "input", event });
function point(event) {
  const box = canvas.getBoundingClientRect();
  const at = (value, start, size, max) => Math.min(max - 1, Math.max(0, Math.floor((value - start) * max / size)));
  return { x: at(event.clientX, box.left, box.width, canvas.width), y: at(event.clientY, box.top, box.height, canvas.height) };
}
let moved = null;
let wheel = 0;
canvas.addEventListener("pointermove", (event) => {
  if (!moved) requestAnimationFrame(() => { if (moved) input({ kind: "move", ...moved }); moved = null; });
  moved = point(event);
});
canvas.addEventListener("pointerdown", (event) => {
  if (event.button > 2) return;
  event.preventDefault();
  canvas.focus();
  canvas.setPointerCapture(event.pointerId);
  moved = null;
  input({ kind: "button", ...point(event), button: event.button + 1, down: true });
});
canvas.addEventListener("pointerup", (event) => {
  if (event.button > 2) return;
  moved = null;
  input({ kind: "button", ...point(event), button: event.button + 1, down: false });
});
canvas.addEventListener("pointercancel", (event) => input({ kind: "button", ...point(event), button: 1, down: false }));
canvas.addEventListener("contextmenu", (event) => event.preventDefault());
canvas.addEventListener("wheel", (event) => {
  event.preventDefault();
  wheel += event.deltaMode ? event.deltaY / 3 : event.deltaY / 60;
  const steps = Math.trunc(wheel);
  if (!steps) return;
  wheel -= steps;
  input({ kind: "scroll", ...point(event), delta_y: Math.max(-20, Math.min(20, steps)) });
}, { passive: false });

const named = new Set(["Enter", "Tab", "Escape", "Backspace", "Delete", "Insert", "Home", "End", "PageUp", "PageDown", "ArrowLeft", "ArrowUp", "ArrowRight", "ArrowDown"]);
let typed = "";
canvas.addEventListener("keydown", (event) => {
  if (event.isComposing) return;
  const key = event.key;
  const single = [...key].length === 1;
  const ctrl = event.ctrlKey || (isMac && event.metaKey);
  const altGraph = event.getModifierState("AltGraph") || (isMac && event.altKey && single);
  // The browser's paste event carries the text, so let it happen.
  if (ctrl && key.toLowerCase() === "v" && !event.altKey) return;
  if (single && (altGraph || (!ctrl && !event.altKey && !event.metaKey))) {
    event.preventDefault();
    // Keys pressed in one go travel together.
    if (!typed) queueMicrotask(() => { input({ kind: "type_text", text: typed }); typed = ""; });
    typed += key;
    return;
  }
  if (!single && !named.has(key) && !/^F([1-9]|1[0-2])$/.test(key)) return;
  event.preventDefault();
  const parts = [];
  if (ctrl) parts.push("ctrl");
  if (event.altKey) parts.push("alt");
  if (event.shiftKey) parts.push("shift");
  if (event.metaKey && !isMac) parts.push("super");
  parts.push(key === " " ? "space" : key);
  input({ kind: "key", key: parts.join("+") });
});
document.addEventListener("paste", (event) => {
  if (document.activeElement !== canvas) return;
  event.preventDefault();
  if (event.clipboardData.files.length) { upload(event.clipboardData.files); return; }
  const text = event.clipboardData.getData("text/plain").replace(/\r\n/g, "\n");
  if (text.length > 100000) toast("That is too long to paste. Add it as a file instead.");
  else if (text) input({ kind: "paste", text });
});

// Top bar ------------------------------------------------------------------
for (const node of document.querySelectorAll("[data-mode]")) {
  node.addEventListener("click", () => act("/mode", { mode: node.dataset.mode }));
}
$("private").addEventListener("click", () => act("/private", { on: !session?.private }));
$("internet").addEventListener("click", () => act("/internet", { on: !host.internet }));
$("stop").addEventListener("click", () => act("/stop"));
$("start").addEventListener("click", () => act("/start"));
$("copy").addEventListener("click", () => { wantCopy = true; send({ t: "copy" }); });
$("picture").addEventListener("click", () => canvas.toBlob((blob) => {
  const link = make("a");
  link.href = URL.createObjectURL(blob);
  link.download = "guest-" + new Date().toISOString().slice(0, 19).replaceAll(":", "-") + ".png";
  link.click();
  setTimeout(() => URL.revokeObjectURL(link.href), 1000);
}));
$("full").addEventListener("click", async () => {
  await $("stage").requestFullscreen().catch(() => toast("Your browser did not allow full screen."));
  // Where the browser allows it, keys such as Escape go to the guest too.
  navigator.keyboard?.lock?.().catch(() => {});
  canvas.focus();
});
$("panel-toggle").addEventListener("click", () => {
  $("panel").hidden = !$("panel").hidden;
  $("panel-toggle").setAttribute("aria-expanded", !$("panel").hidden);
});
new ResizeObserver(([{ contentRect: room }]) => {
  const scale = Math.min(room.width / canvas.width, room.height / canvas.height);
  const width = Math.floor(canvas.width * scale), height = Math.floor(canvas.height * scale);
  Object.assign($("fit").style, {
    width: width + "px", height: height + "px",
    left: Math.floor((room.width - width) / 2) + "px", top: Math.floor((room.height - height) / 2) + "px",
  });
  drawPointer();
}).observe($("stage"));

// Panel --------------------------------------------------------------------
const tabs = { activity: readSites, files: readFiles, apps: readApps, saves: readSaves, privacy: readPrivacy };
for (const node of document.querySelectorAll("[data-tab]")) {
  node.addEventListener("click", () => {
    tab = node.dataset.tab;
    for (const other of document.querySelectorAll("[data-tab]")) {
      other.setAttribute("aria-selected", other === node);
      $(other.dataset.tab).hidden = other !== node;
    }
    tabs[tab]();
  });
}
async function readSites() {
  if (!host.internet) { $("sites-wrap").hidden = true; return; }
  const { sites } = await call("/egress.json").catch(() => ({ sites: [] }));
  $("sites-wrap").hidden = !sites.length;
  $("sites").replaceChildren(...sites.map((item) => {
    const row = make("li", item.site, item.allowed ? "" : "bad");
    if (!item.allowed) row.append(make("small", "Blocked: " + (item.reason || "not allowed")));
    return row;
  }));
}
const size = (bytes) => bytes < 1024 ? bytes + " B" : bytes < 1048576 ? (bytes / 1024).toFixed(0) + " KB" : (bytes / 1048576).toFixed(1) + " MB";
const inside = (name) => folder ? folder + "/" + name : name;
let shownFiles = "";
async function readFiles() {
  $("where").textContent = "guest-box" + (folder ? "/" + folder : "");
  $("up").disabled = !folder;
  let entries;
  try { entries = (await call("/files?path=" + encodeURIComponent(folder))).entries; }
  catch (error) { shownFiles = ""; $("list").replaceChildren(make("li", host.running ? error.message : "Start the guest to see the files.", "empty")); return; }
  const key = folder + JSON.stringify(entries);
  if (key === shownFiles) return;
  shownFiles = key;
  $("list").replaceChildren(...(entries.length ? entries.map((entry) => {
    const row = make("li", null, "line");
    if (entry.folder) {
      row.append(button(entry.name + "/", () => { folder = inside(entry.name); readFiles(); }, "name"));
    } else {
      const label = make("span", entry.name);
      label.append(make("small", size(entry.bytes)));
      row.append(label, button("Download", () => {
        const link = make("a");
        link.href = "/download?path=" + encodeURIComponent(inside(entry.name));
        link.download = entry.name;
        link.click();
      }));
    }
    return row;
  }) : [make("li", "This folder is empty. Drop files on the desktop to add them.", "empty")]));
}
async function upload(files) {
  for (const file of files) {
    toast("Adding " + file.name);
    const reply = await fetch("/upload?path=" + encodeURIComponent(inside(file.name)), { method: "POST", body: file }).catch(() => null);
    if (!reply?.ok) {
      const data = await reply?.json().catch(() => null);
      toast(data?.error || file.name + " could not be added. Folders and files over 512 MB have to be copied into guest-box directly.");
      return;
    }
  }
  toast(files.length === 1 ? files[0].name + " is in guest-box." : files.length + " files are in guest-box.");
  if (tab === "files") readFiles();
}
$("up").addEventListener("click", () => { folder = folder.split("/").slice(0, -1).join("/"); readFiles(); });
$("add").addEventListener("click", () => $("pick").click());
$("pick").addEventListener("change", async () => { await upload([...$("pick").files]); $("pick").value = ""; });
let dragDepth = 0;
document.addEventListener("dragenter", () => { dragDepth++; $("drop").hidden = !host.running; });
document.addEventListener("dragleave", () => { if (--dragDepth <= 0) { dragDepth = 0; $("drop").hidden = true; } });
document.addEventListener("dragover", (event) => event.preventDefault());
document.addEventListener("drop", (event) => {
  event.preventDefault();
  dragDepth = 0;
  $("drop").hidden = true;
  if (host.running && event.dataTransfer.files.length) upload([...event.dataTransfer.files]);
});

const ideas = [["gimp", "Image editor"], ["inkscape", "Vector drawing"], ["libreoffice-writer", "Documents"], ["libreoffice-calc", "Spreadsheets"], ["evince", "PDF reader"], ["vlc", "Video and audio"], ["nodejs", "JavaScript runtime"], ["build-essential", "C and C++ tools"]];
async function readApps() {
  const { packages } = await call("/apps").catch(() => ({ packages: [] }));
  $("app-list").replaceChildren(...(packages.length ? packages.map((name) => {
    const row = make("li", null, "line");
    row.append(make("span", name), twice(button("Remove", () => {}), "Remove it?", async () => { await act("/apps/remove", { packages: [name] }, name + " is removed."); readApps(); }));
    return row;
  }) : [make("li", "None yet.", "empty")]));
  $("app-ideas").replaceChildren(...ideas.filter(([name]) => !packages.includes(name)).map(([name, about]) => {
    const row = make("li", null, "line");
    const label = make("span", about);
    label.append(make("small", name));
    row.append(label, button("Install", () => install([name])));
    return row;
  }));
}
async function install(packages) {
  if (await act("/apps", { packages }, packages.join(", ") + " is installed. Reconnect the MCP server in your AI client.")) $("app-name").value = "";
  readApps();
}
$("app-form").addEventListener("submit", (event) => {
  event.preventDefault();
  const packages = $("app-name").value.trim().split(/[\s,]+/).filter(Boolean);
  if (packages.length) install(packages);
});
async function readSaves() {
  const { snapshots } = await call("/snapshots").catch(() => ({ snapshots: [] }));
  $("save-list").replaceChildren(...(snapshots.length ? snapshots.map(({ name, created }) => {
    const row = make("li", null, "line");
    const label = make("span", name);
    label.append(make("small", new Date(created).toLocaleString("en-GB")));
    row.append(label,
      twice(button("Restore", () => {}), "Replace now?", () => act("/snapshots/restore", { name }, name + " is restored. Reconnect the MCP server in your AI client.")),
      twice(button("Delete", () => {}), "Delete it?", async () => { await act("/snapshots/delete", { name }); readSaves(); }));
    return row;
  }) : [make("li", "No snapshots yet.", "empty")]));
}
$("save-form").addEventListener("submit", async (event) => {
  event.preventDefault();
  const name = $("save-name").value.trim();
  if (name && await act("/snapshots", { name }, name + " is saved. Reconnect the MCP server in your AI client.")) $("save-name").value = "";
  readSaves();
});
twice($("reset"), "Erase the guest's home folder?", () => act("/reset", {}, "The guest is reset. Reconnect the MCP server in your AI client."));

// Privacy, providers, and voice ---------------------------------------------
async function readPrivacy() {
  try {
    const { settings, disclosure } = await call("/privacy");
    $("client-provider").value = settings.client_provider;
    $("client-provider-name").value = settings.client_provider_name;
    $("client-provider-name").disabled = settings.client_provider !== "hosted";
    $("privacy-mode").value = settings.mode;
    const lines = [
      "Results go to " + disclosure.results_go_to + ".",
      "Sent: " + (disclosure.data_sent.length ? disclosure.data_sent.join(", ") : "nothing") + ".",
      "Withheld: " + (disclosure.data_withheld.length ? disclosure.data_withheld.join(", ") : "nothing") + ".",
      disclosure.audio,
    ];
    $("disclosure").textContent = lines.join("\n");
  } catch (error) { $("disclosure").textContent = error.message; }
  readProvider();
  readVoice();
}
$("client-provider").addEventListener("change", () => {
  $("client-provider-name").disabled = $("client-provider").value !== "hosted";
});
$("privacy-save").addEventListener("click", async () => {
  try {
    await call("/privacy", {
      client_provider: $("client-provider").value,
      client_provider_name: $("client-provider-name").value,
      mode: $("privacy-mode").value,
    });
    toast("Privacy choices saved.");
  } catch (error) { toast(error.message); }
  readPrivacy();
});
async function readProvider() {
  const data = await call("/provider").catch(() => null);
  if (!data) return;
  const config = data.config;
  $("provider-allowed").checked = !!config.calls_allowed;
  $("provider-kind").value = config.kind;
  $("provider-endpoint").value = config.endpoint;
  $("provider-model").value = config.model;
  $("key-state").textContent = data.key_saved ? "(saved)" : "(none saved)";
  const log = data.log || [];
  $("provider-log").replaceChildren(...(log.length ? [...log].reverse().map((item) => {
    const row = make("li", item.destination + "  " + item.result);
    row.append(make("small", new Date(item.at_epoch_secs * 1000).toLocaleString("en-GB") + "  sent " + size(item.bytes_sent) + ", received " + size(item.bytes_received)));
    return row;
  }) : [make("li", "No provider calls yet.", "empty")]));
}
$("provider-save").addEventListener("click", async () => {
  try {
    await call("/provider", {
      calls_allowed: $("provider-allowed").checked,
      kind: $("provider-kind").value,
      endpoint: $("provider-endpoint").value.trim(),
      model: $("provider-model").value.trim(),
    });
    toast("Provider saved.");
  } catch (error) { toast(error.message); }
  readProvider();
});
$("key-save").addEventListener("click", async () => {
  const key = $("provider-key").value.trim();
  if (!key) { toast("Type the key first."); return; }
  try { await call("/provider/key", { key }); toast("Key saved."); } catch (error) { toast(error.message); }
  $("provider-key").value = "";
  readProvider();
});
$("key-delete").addEventListener("click", async () => {
  try { await call("/provider/delete", { what: "key" }); toast("Key deleted."); } catch (error) { toast(error.message); }
  readProvider();
});
twice($("log-delete"), "Delete them?", async () => {
  try { await call("/provider/delete", { what: "all" }); toast("Provider settings, key, and log deleted."); } catch (error) { toast(error.message); }
  readProvider();
});
$("provider-ask").addEventListener("click", async () => {
  const prompt = $("provider-prompt").value.trim();
  if (!prompt) { toast("Write a prompt first."); return; }
  $("provider-ask").disabled = true;
  $("provider-answer").textContent = "Waiting for the provider…";
  try {
    const reply = await call("/provider/ask", { prompt });
    $("provider-answer").textContent = reply.answer;
  } catch (error) { $("provider-answer").textContent = error.message; }
  $("provider-ask").disabled = false;
  readProvider();
});

async function readVoice() {
  const { files } = await call("/voice").catch(() => ({ files: [] }));
  $("voice-list").replaceChildren(...(files.length ? files.map((file) => {
    const row = make("li", file.path);
    row.append(make("small", size(file.bytes)));
    return row;
  }) : [make("li", "No voice files.", "empty")]));
}
twice($("voice-delete"), "Delete them?", async () => {
  try { await call("/voice", {}); toast("Voice files deleted."); } catch (error) { toast(error.message); }
  $("transcript").textContent = "";
  readVoice();
});

let recorder = null;
function wavFromBuffer(buffer) {
  // Mono 16-bit PCM at 16 kHz, which the local speech model reads.
  const rate = 16000;
  const source = buffer.getChannelData(0);
  const ratio = buffer.sampleRate / rate;
  const length = Math.floor(source.length / ratio);
  const out = new DataView(new ArrayBuffer(44 + length * 2));
  const text = (at, value) => { for (let i = 0; i < value.length; i++) out.setUint8(at + i, value.charCodeAt(i)); };
  text(0, "RIFF"); out.setUint32(4, 36 + length * 2, true); text(8, "WAVE");
  text(12, "fmt "); out.setUint32(16, 16, true); out.setUint16(20, 1, true); out.setUint16(22, 1, true);
  out.setUint32(24, rate, true); out.setUint32(28, rate * 2, true); out.setUint16(32, 2, true); out.setUint16(34, 16, true);
  text(36, "data"); out.setUint32(40, length * 2, true);
  for (let i = 0; i < length; i++) {
    const start = Math.floor(i * ratio), end = Math.min(source.length, Math.floor((i + 1) * ratio));
    let sum = 0;
    for (let j = start; j < end; j++) sum += source[j];
    const sample = Math.max(-1, Math.min(1, end > start ? sum / (end - start) : source[start] || 0));
    out.setInt16(44 + i * 2, sample < 0 ? sample * 0x8000 : sample * 0x7fff, true);
  }
  return new Blob([out.buffer], { type: "audio/wav" });
}
async function finishRecording(chunks, type) {
  $("record-state").textContent = "Saving…";
  try {
    const context = new AudioContext();
    const decoded = await context.decodeAudioData(await new Blob(chunks, { type }).arrayBuffer());
    await context.close();
    const name = "voice/note-" + new Date().toISOString().replace(/[-:]/g, "").replace(/\..*/, "").replace("T", "-") + ".wav";
    const reply = await fetch("/upload?path=" + encodeURIComponent(name), { method: "POST", body: wavFromBuffer(decoded) });
    if (!reply.ok) throw new Error("The recording could not be saved.");
    $("voice-name").textContent = name;
    $("record-state").textContent = "Saved " + name + ". Ask the AI to transcribe it with voice_transcribe.";
  } catch (error) {
    $("record-state").textContent = error.message || "The recording could not be saved.";
  }
  $("record").textContent = "Record";
  recorder = null;
  readVoice();
}
$("record").addEventListener("click", async () => {
  if (recorder) { recorder.stop(); return; }
  if (!navigator.mediaDevices?.getUserMedia || !window.MediaRecorder) {
    $("record-state").textContent = "This browser cannot record audio here.";
    return;
  }
  try {
    const stream = await navigator.mediaDevices.getUserMedia({ audio: true });
    const media = new MediaRecorder(stream);
    const chunks = [];
    media.ondataavailable = (event) => { if (event.data.size) chunks.push(event.data); };
    media.onstop = () => { stream.getTracks().forEach((track) => track.stop()); finishRecording(chunks, media.mimeType); };
    media.start();
    recorder = media;
    $("record").textContent = "Stop recording";
    $("record-state").textContent = "Recording…";
    setTimeout(() => { if (recorder === media && media.state === "recording") media.stop(); }, 60000);
  } catch (error) {
    $("record-state").textContent = "The microphone is not available: " + error.message;
  }
});

readHost();
setInterval(readHost, 2500);
setInterval(() => { drawPointer(); if (!document.hidden && !$("panel").hidden && (tab === "files" || tab === "activity")) tabs[tab](); }, 3000);
