// Checks the running guest from the outside, the way an MCP client and the viewer use it.
// Start the guest first, then run: node tests/e2e/guest.mjs
// It switches the guest's Internet on for part of the run and leaves it off.
import { spawn, spawnSync } from "node:child_process";
import readline from "node:readline";
import path from "node:path";
import fs from "node:fs";
import { fileURLToPath } from "node:url";

const root = path.resolve(path.dirname(fileURLToPath(import.meta.url)), "../..");
const guest = "isolated-workbench-guest";
const shots = process.env.WORKBENCH_SHOTS;
let failed = 0;
let count = 0;

function check(name, good, detail = "") {
  count++;
  if (!good) failed++;
  console.log((good ? "PASS " : "FAIL ") + name + (detail || !good ? "  " + String(detail).replace(/\s+/g, " ").slice(0, 220) : ""));
}
function docker(args, input) {
  const done = spawnSync("docker", args, { cwd: root, input, encoding: "utf8" });
  return { code: done.status, out: (done.stdout || "").trim(), err: (done.stderr || "").trim() };
}
// The viewer sends the person's choices this way.
function control(command) {
  const done = docker(["exec", "-i", "-u", "10002:10002", guest, "/usr/local/bin/guest-agent", "control"], JSON.stringify(command));
  if (done.code) throw new Error("the guest refused a control command: " + done.err);
}
const state = () => JSON.parse(docker(["exec", "-u", "10002:10002", guest, "/usr/local/bin/guest-agent", "state"]).out);
const compose = (...args) => docker(["compose", "--progress", "quiet", "--profile", "internet", ...args]);
const sleep = (ms) => new Promise((done) => setTimeout(done, ms));

async function connect() {
  const server = spawn("docker", ["exec", "-i", guest, "/usr/local/bin/workbench-mcp"], { stdio: ["pipe", "pipe", "inherit"] });
  const waiting = new Map();
  let next = 0;
  readline.createInterface({ input: server.stdout }).on("line", (line) => {
    const message = JSON.parse(line);
    waiting.get(message.id)?.(message);
    waiting.delete(message.id);
  });
  const send = (message) => server.stdin.write(JSON.stringify({ jsonrpc: "2.0", ...message }) + "\n");
  const rpc = (method, params) => new Promise((done) => { waiting.set(++next, done); send({ id: next, method, params }); });
  await rpc("initialize", { protocolVersion: "2025-06-18", capabilities: {}, clientInfo: { name: "guest-check", version: "1" } });
  send({ method: "notifications/initialized" });
  const call = async (name, args = {}, file) => {
    const began = performance.now();
    const reply = await rpc("tools/call", { name, arguments: args });
    const blocks = reply.result?.content ?? [];
    const text = blocks.find((block) => block.type === "text")?.text ?? JSON.stringify(reply.error);
    const image = blocks.find((block) => block.type === "image")?.data;
    if (file && shots && image) fs.writeFileSync(path.join(shots, file), Buffer.from(image, "base64"));
    let json;
    try { json = JSON.parse(text); } catch { json = null; }
    return { ok: !!reply.result && !reply.result.isError, text, json, image: !!image, ms: Math.round(performance.now() - began) };
  };
  return { rpc, call, close: () => server.kill() };
}

const mcp = await connect();
const { call } = mcp;
const run = async (command, timeout_secs) => (await call("terminal_run", { command, timeout_secs })).json ?? { output: "", exit_code: null };
const fails = async (name, command) => { const got = await run(command, 30); check(name, got.finished && got.exit_code !== 0, got.output.split("\n").at(-1)); };
control({ op: "mode", mode: "together" });
control({ op: "private", on: false });
for (const item of state().approvals) if (item.state === "pending") control({ op: "decide", id: item.id, digest: item.digest, approve: false });
docker(["rm", "-f", "isolated-workbench-egress"]);
await sleep(1300);
await call("terminal_keys", { keys: ["ctrl+c"] });
await call("desktop_open", { app: "terminal" });

// What the container was given ------------------------------------------------
const info = JSON.parse(docker(["inspect", guest]).out)[0];
check("root filesystem is read-only", info.HostConfig.ReadonlyRootfs);
check("no Linux capabilities, no new privileges", info.HostConfig.CapDrop.includes("ALL") && !info.HostConfig.CapAdd?.length && info.HostConfig.SecurityOpt.some((o) => o.startsWith("no-new-privileges")));
check("not privileged, no devices, no published ports", !info.HostConfig.Privileged && !info.HostConfig.Devices?.length && !Object.keys(info.HostConfig.PortBindings ?? {}).length);
check("only the guest-box folder comes from the host", info.Mounts.filter((m) => m.Type === "bind").map((m) => m.Destination).join() === "/home/guest/box", info.Mounts.map((m) => m.Type + ":" + m.Destination).join(" "));
check("memory, processor, and process limits are set", info.HostConfig.Memory > 0 && info.HostConfig.NanoCpus > 0 && info.HostConfig.PidsLimit > 0);

// What a program in the guest can reach ----------------------------------------
check("programs run as the unprivileged guest user", (await run("id -u")).output.includes("10001"));
await fails("cannot read the control token", "cat /run/workbench/token");
await fails("cannot read the control service's environment", "cat /proc/1/environ");
await fails("no Docker socket", "ls /var/run/docker.sock /run/docker.sock");
await fails("no host folders", "ls -d /mnt/c /mnt/host /host_mnt /Users /run/desktop");
await fails("cannot write outside its home", "touch /usr/bin/x");
await fails("cannot reach the control service without its token", "curl -sf --noproxy '*' http://127.0.0.1:43172/v1/state");
await fails("Internet starts off", "curl -sfm 5 https://example.com");
await fails("no direct route to a public address", "curl -sm 4 --noproxy '*' http://1.1.1.1");
await fails("no direct route to the local network", "curl -sm 4 --noproxy '*' http://192.168.1.1");
await fails("cannot find the host by name", "curl -sm 4 --noproxy '*' http://host.docker.internal:43173");

// Desktop ------------------------------------------------------------------
const status = await call("workbench_status");
check("status reports no host access", status.json?.host_access === "none");
let seen = await call("desktop_observe", {}, "guest-desktop.png");
check("the AI sees the guest screen", seen.ok && seen.image, seen.ms + " ms");
const click = { observation_id: seen.json?.observation_id, actions: [{ type: "move", x: 640, y: 20 }] };
check("the AI can use the guest", (await call("desktop_execute", click)).ok);
check("an observation works once", !(await call("desktop_execute", click)).ok);
check("an invented observation is refused", !(await call("desktop_execute", { ...click, observation_id: "obs-999999" })).ok);
seen = await call("desktop_observe", { include_image: false });
check("a point off the screen is refused", !(await call("desktop_execute", { observation_id: seen.json.observation_id, actions: [{ type: "click", x: 9999, y: 1 }] })).ok);
seen = await call("desktop_observe", { include_image: false });
await run("echo the screen is different now; seq 1 40");
const stale = await call("desktop_execute", { observation_id: seen.json.observation_id, actions: [{ type: "click", x: 600, y: 400 }] });
check("a stale screen is refused", !stale.ok, stale.text);
const text = await run("echo shared £ é");
check("the terminal returns output and exit code", text.exit_code === 0 && text.output.includes("shared £ é"), text.duration_ms + " ms");
const slow = await run("sleep 30", 1);
check("a long command keeps running and says so", slow.finished === false);
check("a second command waits for the first", !(await call("terminal_run", { command: "echo no" })).ok);
await call("terminal_keys", { keys: ["ctrl+c"] });
await sleep(300);

// Files --------------------------------------------------------------------
check("files can be written", (await call("files_write", { path: "workspace/check.txt", content: "one" })).ok);
check("the file is in guest-box on this computer", fs.readFileSync(path.join(root, "guest-box/workspace/check.txt"), "utf8") === "one");
fs.writeFileSync(path.join(root, "guest-box/workspace/check.txt"), "two");
check("a change made on this computer shows in the guest", (await call("files_read", { path: "workspace/check.txt" })).json?.content === "two");
for (const bad of ["../compose.yaml", "/etc/passwd", "C:/Users", "..\\compose.yaml"]) check("refuses the path " + bad, !(await call("files_read", { path: bad })).ok);
await run("ln -sfn /etc ~/box/workspace/out");
check("refuses a link out of the box", !(await call("files_read", { path: "workspace/out/passwd" })).ok);
await run("rm -f ~/box/workspace/out ~/box/workspace/check.txt");

// The person's controls --------------------------------------------------------
control({ op: "private", on: true });
for (const [tool, args] of [["desktop_observe", {}], ["terminal_read", {}], ["terminal_run", { command: "echo x" }], ["files_read", { path: "README.txt" }], ["files_list", {}], ["web_read", { url: "http://localhost:1/" }]])
  check("Hide from AI stops " + tool, /hidden/.test((await call(tool, args)).text));
control({ op: "private", on: false });
control({ op: "mode", mode: "paused" });
check("Paused stops actions", /paused/.test((await call("terminal_run", { command: "echo x" })).text));
check("Paused still lets the AI look", (await call("desktop_observe", { include_image: false })).ok);
control({ op: "mode", mode: "ask_first" });
const decide = async (approve) => {
  for (let i = 0; i < 40; i++) {
    const item = state().approvals.find((a) => a.state === "pending");
    if (item) return control({ op: "decide", id: item.id, digest: item.digest, approve });
    await sleep(100);
  }
};
let asked = call("terminal_run", { command: "echo approved once" });
await decide(true);
check("Asks first runs an approved command", (await asked).json?.output.includes("approved once"));
asked = call("terminal_run", { command: "echo refused" });
await decide(false);
check("Asks first refuses a declined command", /said no/.test((await asked).text));
control({ op: "mode", mode: "together" });
check("the AI cannot approve through a tool", !(await call("approval_status", { request_id: "ask-1", approve: true })).ok);
await call("desktop_stop");
check("the AI's own stop pauses it", state().mode === "paused");
control({ op: "mode", mode: "together" });

// Internet -----------------------------------------------------------------
const off = await call("web_read", { url: "https://example.com" });
check("web_read explains that Internet is off", !off.ok && /Internet is off/.test(off.text));
const wish = await call("approval_request", { kind: "internet", reason: "Read a page" });
check("asking for Internet only makes a request", wish.json?.state === "pending" && !state().internet, wish.text);
await decide(false);
const up = compose("up", "-d", "--no-deps", "--force-recreate", "workbench-egress");
await sleep(2500);
check("Internet can be switched on", up.code === 0 && state().internet, up.err);
let page = await call("web_read", { url: "https://example.com", include_image: true }, "web-read.png");
check("web_read reads a public page (first, starts its browser)", page.ok && /Example Domain/.test(page.text), page.ms + " ms");
await sleep(6000);
page = await call("web_read", { url: "https://example.com" });
check("web_read again, with its browser ready", page.ok, page.ms + " ms");
check("sites are read in their light colours", !/rgb\((2\d|3\d), (2\d|3\d), (2\d|3\d)\)/.test(JSON.stringify(page.json?.page.backgrounds)), JSON.stringify(page.json?.page.backgrounds));
for (const url of ["http://192.168.1.1/", "http://10.0.0.1/", "http://169.254.169.254/latest/meta-data/", "http://host.docker.internal/", "http://172.17.0.1/", "http://[::1]/", "http://2130706433/", "http://127.0.0.1.nip.io/", "http://example.com:8080/"]) {
  page = await call("web_read", { url });
  check("a blocked address is an error: " + url, !page.ok && /Isolated workbench|could not be reached/.test(page.text), page.text);
}
for (const [name, target] of [["the local router", "http://192.168.1.1"], ["this computer", "http://host.docker.internal"], ["a cloud metadata address", "http://169.254.169.254"], ["an SSH port", "http://github.com:22"]])
  await fails("the proxy blocks " + name, "curl -sfm 8 " + target);
await fails("the proxy blocks a tunnel to the local network", "curl -sfm 8 https://192.168.1.1");
check("a public site works in the terminal", (await run("curl -sfm 15 -o /dev/null -w '%{http_code}' https://example.com", 20)).output.includes("200"));
docker(["rm", "-f", "isolated-workbench-egress"]);
await sleep(1500);
await fails("switching Internet off cuts it", "curl -sfm 5 https://example.com");

// Bad input ----------------------------------------------------------------
const tools = (await mcp.rpc("tools/list", {})).result.tools;
const junk = [null, -1, 1e12, "", "\u0000", "x".repeat(200000), "../../..", "$(id)", [], {}, true, [[[]]], { type: "click" }];
let broke = 0;
let tried = 0;
control({ op: "mode", mode: "paused" });
for (const tool of tools) {
  const names = Object.keys(tool.inputSchema.properties ?? {});
  for (let turn = 0; turn < 12; turn++) {
    const args = {};
    for (const name of names) if (Math.random() < 0.8) args[name] = junk[Math.floor(Math.random() * junk.length)];
    if (turn % 4 === 0) args["unknown_" + turn] = 1;
    if (tool.name === "desktop_observe" || tool.name === "approval_status") delete args.wait_ms, delete args.wait_secs;
    const reply = await Promise.race([call(tool.name, args), sleep(15000).then(() => null)]);
    tried++;
    if (!reply || (names.length && turn % 4 === 0 && reply.ok)) { broke++; console.log("  bad input accepted or no answer:", tool.name, JSON.stringify(args).slice(0, 150)); }
  }
}
control({ op: "mode", mode: "together" });
check("bad input never breaks the server and unknown fields are refused", broke === 0 && (await call("workbench_status")).ok, tried + " calls to " + tools.length + " tools");

// Privacy, providers, voice, and project modules -----------------------------
const ctl = (command) => { try { control(command); return true; } catch { return false; } };
let privacy = await call("privacy_status");
check("privacy_status discloses where results go", privacy.ok && /not said/.test(privacy.json?.results_go_to), privacy.text);
check("a privacy control command with unknown fields is refused", !ctl({ op: "privacy", settings: { client_provider: "local", client_provider_name: "", mode: "standard", extra: 1 } }));
control({ op: "privacy", settings: { client_provider: "hosted", client_provider_name: "Example AI", mode: "no_images" } });
privacy = await call("privacy_status");
check("declared hosted provider is disclosed", /Example AI/.test(privacy.json?.results_go_to) && privacy.json?.privacy_mode === "no_images", privacy.text);
let picture = await call("desktop_observe");
check("text only: the screen picture is withheld", picture.ok && !picture.image && /pictures/.test(picture.json?.pictures_withheld ?? ""), picture.text);
const textOnly = await call("terminal_read");
check("text only: terminal text is still returned", textOnly.ok);
control({ op: "privacy", settings: { client_provider: "local", client_provider_name: "", mode: "no_content" } });
for (const [tool, args] of [["desktop_observe", {}], ["terminal_read", {}], ["files_list", {}], ["files_read", { path: "README.txt" }], ["project_status", {}], ["voice_transcribe", { path: "voice/none.wav" }]])
  check("no content: " + tool + " is refused", /No content/.test((await call(tool, args)).text));
check("no content: status still works", (await call("desktop_status")).ok && (await call("privacy_status")).json?.client_provider === "local");
check("no content: the AI can still pause itself", (await call("desktop_stop")).ok);
control({ op: "mode", mode: "together" });
control({ op: "privacy", settings: { client_provider: "undeclared", client_provider_name: "", mode: "standard" } });
picture = await call("desktop_observe");
check("standard: pictures are returned again", picture.ok && picture.image);

// Voice
const caps = await call("workbench_capabilities");
check("local speech-to-text is installed", caps.json?.local_speech_to_text === true);
// A recording made with Windows speech synthesis: "Open the terminal and list the files in the workspace."
fs.mkdirSync(path.join(root, "guest-box/voice"), { recursive: true });
for (const name of ["e2e.wav", "keep.wav", "hidden.wav"]) fs.copyFileSync(path.join(root, "tests/fixtures/speech-en.wav"), path.join(root, "guest-box/voice", name));
const haveVoice = fs.existsSync(path.join(root, "guest-box/voice/e2e.wav"));
let voice = await call("voice_transcribe", { path: "voice/e2e.wav" });
check("local speech-to-text transcribes a recording", haveVoice && voice.ok && /terminal/.test(voice.json?.transcript) && /workspace/.test(voice.json?.transcript), voice.text + " " + voice.json?.took_ms + " ms");
check("the recording is deleted after transcription", voice.json?.audio_deleted === true && !fs.existsSync(path.join(root, "guest-box/voice/e2e.wav")));
check("the transcript is saved in guest-box/voice/transcripts", fs.existsSync(path.join(root, "guest-box", voice.json?.transcript_file ?? "none")));
voice = await call("voice_transcribe", { path: "voice/keep.wav", keep_audio: true });
check("keep_audio keeps the recording", voice.ok && voice.json?.audio_deleted === false && fs.existsSync(path.join(root, "guest-box/voice/keep.wav")), voice.text);
for (const bad of ["../etc/passwd", "/etc/hostname", "README.txt", "voice/missing.wav"])
  check("voice_transcribe refuses " + bad, !(await call("voice_transcribe", { path: bad })).ok);
fs.writeFileSync(path.join(root, "guest-box/voice/fake.wav"), "not audio at all");
check("voice_transcribe refuses a file that is not WAV", /not a WAV/.test((await call("voice_transcribe", { path: "voice/fake.wav" })).text));
control({ op: "private", on: true });
check("Hide from AI stops voice_transcribe", /hidden/.test((await call("voice_transcribe", { path: "voice/hidden.wav" })).text) && fs.existsSync(path.join(root, "guest-box/voice/hidden.wav")));
control({ op: "private", on: false });
control({ op: "mode", mode: "ask_first" });
let askedVoice = call("voice_transcribe", { path: "voice/hidden.wav" });
await decide(false);
check("Asks first: a declined transcription does not run or delete", /said no/.test((await askedVoice).text) && fs.existsSync(path.join(root, "guest-box/voice/hidden.wav")));
control({ op: "mode", mode: "together" });

// Project modules
fs.mkdirSync(path.join(root, "guest-box/workspace"), { recursive: true });
fs.writeFileSync(path.join(root, "guest-box/workspace/people.csv"), "name,city\nAda,London\nGrace,New York\n");
fs.writeFileSync(path.join(root, "guest-box/workspace/data.json"), JSON.stringify({ title: "Demo", items: [1, 2] }));
fs.writeFileSync(path.join(root, "guest-box/workspace/http.log"), "GET /index.html HTTP/1.1\r\nHost: example.test\r\nAccept: text/html\r\n\r\nHTTP/1.1 200 OK\r\nContent-Type: text/html\r\n\r\nPOST /login HTTP/1.1\r\nHost: example.test\r\n\r\nHTTP/1.1 403 Forbidden\r\n\r\n");
check("an unknown project kind is refused", !(await call("project_create", { project_name: "Bad kind", kind: "reverse_engineering" })).ok);
const filesProject = await call("project_create", { project_name: "Files check", kind: "files" });
const fw = filesProject.json?.workspace_id;
check("a files project can be created", filesProject.ok && filesProject.json?.kind === "files", filesProject.text);
check("a files project refuses web addresses", !(await call("project_inspect", { workspace_id: fw, url: "https://example.com" })).ok);
check("build before evidence is refused", !(await call("project_build", { workspace_id: fw, files: [{ path: "summary.md", content: "x" }] })).ok);
let study = await call("project_inspect", { workspace_id: fw, path: "workspace/people.csv" });
check("files: a CSV is studied", study.ok && study.json?.observed?.kind === "csv text" && study.json?.observed?.text?.csv?.rows === 2, study.text);
study = await call("project_inspect", { workspace_id: fw, path: "workspace/data.json" });
check("files: JSON keys are studied", study.ok && JSON.stringify(study.json?.observed?.text?.json?.keys) === JSON.stringify(["items", "title"]), study.text);
for (const bad of ["../compose.yaml", "/etc/passwd"]) check("files: refuses the path " + bad, !(await call("project_inspect", { workspace_id: fw, path: bad })).ok);
await run("ln -sfn /etc ~/box/workspace/outlink");
check("files: refuses a link out of the box", !(await call("project_inspect", { workspace_id: fw, path: "workspace/outlink/passwd" })).ok);
await run("rm -f ~/box/workspace/outlink");
let built = await call("project_build", { workspace_id: fw, files: [{ path: "summary.json", content: "{\"rows\": 2}" }, { path: "bad.csv", content: "a,b\n1,2,3\n" }] });
check("files: output can be written", built.ok, built.text);
let checked = await call("project_check", { workspace_id: fw });
check("files: checks fail on a CSV with uneven rows", checked.ok && checked.json?.passed === false && JSON.stringify(checked.json?.checks).includes("csv bad.csv"), checked.text);
await call("project_build", { workspace_id: fw, files: [{ path: "bad.csv", content: "a,b\n1,2\n" }] });
checked = await call("project_check", { workspace_id: fw });
check("files: checks pass once the output is valid", checked.ok && checked.json?.passed === true && checked.json?.stage === "completed", checked.text);
const exported = await call("project_export", { workspace_id: fw });
check("files: export writes a zip in guest-box/exports", exported.ok && fs.existsSync(path.join(root, "guest-box", exported.json?.export?.path ?? "none")), exported.text);

const proto = await call("project_create", { project_name: "Protocol record", kind: "protocol" });
const pw = proto.json?.workspace_id;
study = await call("project_inspect", { workspace_id: pw, path: "workspace/http.log" });
const kinds = JSON.stringify(study.json?.observed?.message_kinds ?? []);
check("protocol: HTTP messages are summarised", study.ok && study.json?.observed?.format === "http messages" && /request GET/.test(kinds) && /response 403/.test(kinds) && /host/.test(JSON.stringify(study.json?.observed?.http_headers)), study.text);

const app = await call("project_create", { project_name: "Editor study", kind: "native_app" });
const aw = app.json?.workspace_id;
check("native app: refuses a path", !(await call("project_inspect", { workspace_id: aw, path: "workspace/data.json" })).ok);
check("native app: refuses an app that is not installed", !(await call("project_inspect", { workspace_id: aw, app: "no-such-app" })).ok);
study = await call("project_inspect", { workspace_id: aw, app: "org.xfce.mousepad" }, "module-native-app.png");
check("native app: opening an installed app records the guest screen", study.ok && study.image && /mousepad/.test(study.json?.observed?.app ?? ""), study.text);
check("native app: evidence is saved in inspected_targets", fs.existsSync(path.join(root, "guest-box", study.json?.project?.evidence_folder ?? "none", "study-1.png")));
const game = await call("project_create", { project_name: "Game study", kind: "game" });
check("a game project can be created", game.ok && game.json?.kind === "game", game.text);
check("project kinds are listed in capabilities", JSON.stringify((await call("workbench_capabilities")).json?.project_kinds ?? []).includes("protocol"));

mcp.close();
console.log("\n" + (count - failed) + " of " + count + " passed");
process.exit(failed ? 1 : 0);
