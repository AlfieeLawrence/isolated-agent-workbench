"""Checks the viewer page in a real browser, against a real guest desktop.

Runs inside a throwaway container of the guest image: see run.sh. It needs no
access to Docker, so starting, stopping, and snapshots are checked elsewhere.
"""
import base64
import json
import os
import sys
import threading
import time
import urllib.request

sys.path.insert(0, "/usr/local/lib/workbench")
import page

OUT = os.environ.get("WORKBENCH_SHOTS", "/shots")
failed = 0


def check(name, good, detail=""):
    global failed
    failed += not good
    print("PASS" if good else "FAIL", name, str(detail)[:200], flush=True)


browser = page.Browser()
js = browser.script
browser.call("WebDriver:SetTimeouts", {"pageLoad": 20000, "script": 90000})


def wait(source, seconds=10):
    end = time.time() + seconds
    while time.time() < end:
        value = js("return " + source)
        if value:
            return value
        time.sleep(0.1)
    return None


def shot(name):
    with open(os.path.join(OUT, name), "wb") as out:
        out.write(browser.shot(False))


def mouse(x, y, button=0, press=True):
    acts = [{"type": "pointerMove", "x": int(x), "y": int(y), "duration": 0}]
    if press:
        acts += [{"type": "pointerDown", "button": button}, {"type": "pointerUp", "button": button}]
    browser.call("WebDriver:PerformActions", {"actions": [{"type": "pointer", "id": "mouse", "parameters": {"pointerType": "mouse"}, "actions": acts}]})


def keys(text):
    acts = []
    for ch in text:
        acts += [{"type": "keyDown", "value": ch}, {"type": "keyUp", "value": ch}]
    browser.call("WebDriver:PerformActions", {"actions": [{"type": "key", "id": "keys", "actions": acts}]})


def guest(x, y):
    left, top, width, height = js("const r=document.getElementById('screen').getBoundingClientRect();return [r.left,r.top,r.width,r.height]")
    mouse(left + x * width / 1280, top + y * height / 800)


def press(label):
    at = js("const b=[...document.querySelectorAll('button')].find(b=>b.textContent===%s&&b.offsetParent&&!b.disabled);if(!b)return null;b.scrollIntoView({block:'nearest'});const r=b.getBoundingClientRect();return [r.left+r.width/2,r.top+r.height/2]" % json.dumps(label))
    if not at:
        check("button " + label, False, "not found")
        return
    mouse(*at)
    time.sleep(0.3)


def mode(name):
    return wait("document.querySelector('[data-mode=%s]').getAttribute('aria-checked')==='true'" % name)


TOKEN = os.environ["WORKBENCH_GUEST_TOKEN"]


def tool(name, **args):
    request = urllib.request.Request("http://127.0.0.1:43172/v1/tool", json.dumps({"tool": name, "args": args}).encode(), {"authorization": "Bearer " + TOKEN, "content-type": "application/json"})
    with urllib.request.build_opener(urllib.request.ProxyHandler({})).open(request, timeout=60) as reply:
        return json.load(reply)


def later(name, **args):
    box = {}
    thread = threading.Thread(target=lambda: box.update(tool(name, **args)))
    thread.start()
    return thread, box


browser.size(1600, 950)
browser.go(open(".workbench-viewer-url").read().strip())
check("the page connects and draws the guest", wait("document.getElementById('cover').hidden && document.getElementById('state').textContent==='Running'"))
check("the address no longer shows the token", js("return !location.href.includes('token')"))
time.sleep(1)
tool("desktop_open", app="terminal")
time.sleep(1)
tool("terminal_run", command="clear")
guest(600, 330)
keys("echo typed by a person £ é\ue007")
time.sleep(0.8)
text = tool("terminal_read")["ok"]["text"]
check("the person can type in the guest", "typed by a person £ é" in text, text[-80:])
check("the AI sees what the person typed", text.count("typed by a person") >= 2)
shot("viewer.png")

# Speed
delays = js("""return (async()=>{const w=new WebSocket('ws://'+location.host+'/ws');w.binaryType='arraybuffer';let got=()=>{};
w.onmessage=e=>{const v=new DataView(e.data);if(v.getUint8(0)===0x46){if(v.getUint8(5)){w.send(JSON.stringify({t:'ack',seq:v.getUint32(1)}));got()}}};
await new Promise(r=>setTimeout(r,2000));const out=[];
for(let i=0;i<30;i++){await new Promise(r=>setTimeout(r,120));const t=performance.now();await new Promise(r=>{got=r;w.send(JSON.stringify({t:'input',event:{kind:'type_text',text:i%2?'a':'b'}}))});out.push(performance.now()-t)}
w.close();out.sort((a,b)=>a-b);return [out[15],out[27]]})()""")
check("a key press comes back as a picture quickly", delays[0] < 60, "median %d ms, slowest tenth %d ms" % tuple(delays))
tool("terminal_keys", keys=["ctrl+c"])
time.sleep(1)
quiet = js("""return (async()=>{const w=new WebSocket('ws://'+location.host+'/ws');w.binaryType='arraybuffer';let n=0,bytes=0;
w.onmessage=e=>{const v=new DataView(e.data);if(v.getUint8(0)===0x46){n++;bytes+=e.data.byteLength;if(v.getUint8(5))w.send(JSON.stringify({t:'ack',seq:v.getUint32(1)}))}};
await new Promise(r=>setTimeout(r,2000));n=0;bytes=0;await new Promise(r=>setTimeout(r,4000));w.close();return [n,bytes]})()""")
check("a still screen sends almost nothing", quiet[0] <= 10, "%d updates, %d bytes in 4 s" % tuple(quiet))

# The person's controls
press("Hide from AI")
check("Hide from AI shows as on", wait("document.getElementById('private').getAttribute('aria-pressed')==='true'"))
check("Hide from AI hides the screen", "hidden" in tool("desktop_observe").get("error", ""))
shot("viewer-hidden.png")
press("Hidden from AI")
check("showing it again works", wait("document.getElementById('private').getAttribute('aria-pressed')==='false'") and "ok" in tool("desktop_observe", include_image=False))
press("Paused")
mode("paused")
check("Paused stops the AI", "paused" in tool("terminal_run", command="echo no").get("error", ""))
press("Asks first")
mode("ask_first")
thread, box = later("terminal_run", command="echo allowed by a click")
check("a request card appears", wait("document.querySelector('#asks .ask')"))
shot("viewer-asks-first.png")
press("Allow once")
thread.join(20)
check("Allow once runs it", "allowed by a click" in json.dumps(box), json.dumps(box)[:120])
thread, box = later("files_write", path="workspace/plan.txt", content="first line\nsecond line")
card = wait("document.querySelector('#asks .ask')?.innerText")
check("the card shows what will be written", card and "second line" in card, card)
press("Don't allow")
thread.join(20)
check("Don't allow refuses it", "said no" in json.dumps(box))
press("Works with me")
mode("together")

# Files
press("Files")
time.sleep(0.6)
size = 100_000_000
result = js("""return (async()=>{const b=new Uint8Array(%d).fill(7);let t=performance.now();const up=await fetch('/upload?path=big.bin',{method:'POST',body:b});const a=performance.now()-t;t=performance.now();
const down=await (await fetch('/download?path=big.bin')).arrayBuffer();const d=performance.now()-t;
const s=async p=>(await fetch('/download?path='+encodeURIComponent(p))).status;
return [up.status,a,down.byteLength,d,await s('../../../etc/passwd'),await s('/etc/passwd'),(await fetch('/upload?path='+encodeURIComponent('../up.txt'),{method:'POST',body:'x'})).status]})()""" % size)
check("a 100 MB file goes in", result[0] == 200, "%d MB/s" % (size / 1000 / result[1]))
check("and comes back whole", result[2] == size, "%d MB/s" % (size / 1000 / result[3]))
check("paths out of the box are refused", result[4:] == [409, 409, 409], result[4:])
os.symlink("/etc/passwd", "guest-box/link")
check("a link out of the box is refused both ways", js("return (async()=>[(await fetch('/download?path=link')).status,(await fetch('/upload?path=link',{method:'POST',body:'x'})).status])()") == [409, 409])
os.remove("guest-box/link")
os.remove("guest-box/big.bin")
check("nothing is left behind", not [name for name in os.listdir("guest-box") if name.startswith(".upload")])
time.sleep(3.2)
shot("viewer-files.png")
for label, name in [("Apps", "viewer-apps.png"), ("Snapshots", "viewer-snapshots.png"), ("Activity", None)]:
    press(label)
    time.sleep(0.6)
    if name:
        shot(name)

# Other shapes of window
for width, height in [(1280, 720), (820, 1100), (600, 900)]:
    browser.size(width, height)
    time.sleep(0.5)
    check("fits %d wide" % width, js("return document.documentElement.scrollWidth<=innerWidth && document.getElementById('screen').getBoundingClientRect().width>200"), js("return [document.documentElement.scrollWidth,innerWidth,document.getElementById('screen').getBoundingClientRect().width]"))
    shot("viewer-%d.png" % width)
browser.close()
print("%d failed" % failed)
sys.exit(1 if failed else 0)
