#!/usr/bin/env python3
"""Loads pages in separate, throwaway Firefox profiles and reports what they show.

Each connection to its socket carries one JSON request and gets one JSON reply.
Every request has a browser of its own. The next one is started in advance, so
only the first request waits for Firefox. It speaks the Marionette protocol
directly, so the guest needs no extra packages.
"""
import base64
import concurrent.futures
import contextlib
import fcntl
import functools
import hashlib
import http.server
import json
import os
import shutil
import socket
import subprocess
import sys
import tempfile
import threading
import time
import urllib.parse

BOX = os.environ.get("WORKBENCH_BOX_ROOT", "/home/guest/box")
SOCKET = "/tmp/workbench/page.sock"
IDLE_SECONDS = 600
REQUEST_SECONDS = 105

DESCRIBE = r"""
const pick = (list, n) => Array.from(list).slice(0, n);
const text = (el, n) => (el.innerText || el.textContent || '').replace(/\s+/g, ' ').trim().slice(0, n);
const visible = el => { const r = el.getBoundingClientRect(); return r.width > 0 && r.height > 0; };
const tally = values => Object.entries(values.reduce((m, v) => (m[v] = (m[v] || 0) + 1, m), {}))
  .sort((a, b) => b[1] - a[1]).slice(0, 8).map(([value, uses]) => ({ value, uses }));
const all = pick(document.body ? document.body.querySelectorAll('*') : [], 1500).filter(visible);
const styles = all.map(el => getComputedStyle(el));
return {
  title: document.title,
  url: location.href,
  language: document.documentElement.lang || null,
  description: (document.querySelector('meta[name=description]') || {}).content || null,
  headings: pick(document.querySelectorAll('h1,h2,h3'), 40).map(h => ({ level: +h.tagName[1], text: text(h, 160) })),
  landmarks: ['header', 'nav', 'main', 'aside', 'footer', 'form', 'section', 'article']
    .map(tag => ({ tag, count: document.querySelectorAll(tag).length })).filter(l => l.count),
  links: pick(document.querySelectorAll('a[href]'), 60).map(a => ({ text: text(a, 80), href: a.href })),
  controls: pick(document.querySelectorAll('button,input,select,textarea'), 40)
    .map(c => ({ tag: c.tagName.toLowerCase(), type: c.type || null, label: text(c, 60) || c.placeholder || c.getAttribute('aria-label') || null })),
  images: document.images.length,
  images_without_alt: Array.from(document.images).filter(i => !i.hasAttribute('alt')).length,
  fonts: tally(styles.map(s => s.fontFamily)),
  colours: tally(styles.map(s => s.color)),
  backgrounds: tally(styles.map(s => s.backgroundColor).filter(c => c !== 'rgba(0, 0, 0, 0)')),
  text: (document.body ? document.body.innerText : '').replace(/\n{3,}/g, '\n\n').slice(0, 20000)
};
"""

MEASURE = r"""
const root = document.documentElement;
const wide = Array.from(document.querySelectorAll('body *')).filter(el => {
  const r = el.getBoundingClientRect();
  return r.width > 0 && r.right > root.clientWidth + 1;
}).slice(0, 5).map(el => el.tagName.toLowerCase() + (el.id ? '#' + el.id : '') + (el.className && el.className.split ? '.' + el.className.split(' ')[0] : ''));
return {
  title: document.title,
  overflow: root.scrollWidth > root.clientWidth + 1,
  overflowing: wide,
  broken_images: Array.from(document.images).filter(i => i.complete && i.naturalWidth === 0).map(i => i.getAttribute('src')).slice(0, 10),
  images_without_alt: Array.from(document.images).filter(i => !i.hasAttribute('alt')).length,
  h1: document.querySelectorAll('h1').length,
  empty: !(document.body && document.body.innerText.trim()) && !document.querySelector('canvas,svg,img'),
  language: !!root.lang,
  links: Array.from(document.querySelectorAll('a[href]')).map(a => a.href).slice(0, 200)
};
"""


class PageError(Exception):
    pass


class SlowPage(PageError):
    pass


class Browser:
    def __init__(self):
        self.profile = tempfile.mkdtemp(prefix="wb-page-", dir="/tmp")
        with socket.socket() as probe:
            probe.bind(("127.0.0.1", 0))
            port = probe.getsockname()[1]
        with open(os.path.join(self.profile, "user.js"), "w") as prefs:
            prefs.write('user_pref("marionette.port", %d);\n' % port)
            prefs.write('user_pref("browser.startup.page", 0);\n')
            # Most sites are designed light first, so read them that way.
            prefs.write('user_pref("layout.css.prefers-color-scheme.content-override", 1);\n')
            prefs.write('user_pref("browser.startup.homepage_override.mstone", "ignore");\n')
        self.process = subprocess.Popen(
            ["firefox-esr", "--headless", "--marionette", "--no-remote", "--profile", self.profile, "about:blank"],
            stdin=subprocess.DEVNULL, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
        self.count = 0
        end = time.time() + 40
        while True:
            try:
                self.sock = socket.create_connection(("127.0.0.1", port), timeout=1)
                break
            except OSError:
                if time.time() > end or self.process.poll() is not None:
                    raise PageError("the page browser did not start")
                time.sleep(0.1)
        self.sock.settimeout(60)
        self.buffer = b""
        self.receive()
        self.call("WebDriver:NewSession", {"capabilities": {"alwaysMatch": {"acceptInsecureCerts": False}}})
        self.call("WebDriver:SetTimeouts", {"pageLoad": 20000, "script": 15000})

    def receive(self):
        while b":" not in self.buffer:
            self.more()
        size, self.buffer = self.buffer.split(b":", 1)
        while len(self.buffer) < int(size):
            self.more()
        data, self.buffer = self.buffer[:int(size)], self.buffer[int(size):]
        return json.loads(data)

    def more(self):
        part = self.sock.recv(1 << 20)
        if not part:
            raise PageError("the page browser stopped")
        self.buffer += part

    def call(self, name, params=None):
        self.count += 1
        data = json.dumps([0, self.count, name, params or {}]).encode()
        self.sock.sendall(str(len(data)).encode() + b":" + data)
        reply = self.receive()
        if reply[2]:
            if reply[2].get("error") == "timeout":
                raise SlowPage("the page took too long")
            raise PageError(str(reply[2].get("message", "the page could not be loaded")).split("\n")[0][:300])
        return reply[3]

    def go(self, url):
        try:
            self.call("WebDriver:Navigate", {"url": url})
        except SlowPage:
            # Often one slow advert or tracker. What has loaded is still useful.
            if self.script("return !document.body || !document.body.innerText.trim()"):
                raise
        except PageError as error:
            if "about:neterror" in str(error) or "Reached error page" in str(error):
                raise PageError("the page could not be reached. Internet may be off, or the address may be wrong.")
            raise
        start = self.script("return document.body ? document.body.innerText.slice(0, 200) : ''")
        if start.startswith("Isolated workbench:"):
            raise PageError(start)

    def script(self, source):
        return self.call("WebDriver:ExecuteScript", {"script": source, "args": []})["value"]

    def size(self, width, height):
        self.call("WebDriver:SetWindowRect", {"width": width, "height": height})
        inner = self.script("return [window.innerWidth, window.innerHeight]")
        if inner != [width, height]:
            self.call("WebDriver:SetWindowRect", {"width": 2 * width - inner[0], "height": 2 * height - inner[1]})
        time.sleep(0.25)
        return self.script("return window.innerWidth")

    def shot(self, full):
        return base64.b64decode(self.call("WebDriver:TakeScreenshot", {"full": full, "hash": False})["value"])

    def close(self):
        with contextlib.suppress(Exception):
            self.call("Marionette:Quit", {"flags": ["eForceQuit"]})
        with contextlib.suppress(Exception):
            self.process.wait(3)
        if self.process.poll() is None:
            self.process.kill()
        shutil.rmtree(self.profile, ignore_errors=True)


class Pool:
    """Keeps one unused browser ready."""

    def __init__(self):
        self.lock = threading.Lock()
        self.next = None
        self.starter = concurrent.futures.ThreadPoolExecutor(1)

    def take(self):
        with self.lock:
            ready, self.next = self.next, None
        if ready:
            with contextlib.suppress(Exception):
                browser = ready.result(45)
                if browser.process.poll() is None:
                    return browser
        return Browser()

    def refill(self):
        with self.lock:
            if self.next is None:
                self.next = self.starter.submit(Browser)

    def drain(self):
        with self.lock:
            ready, self.next = self.next, None
        if ready:
            with contextlib.suppress(Exception):
                ready.result(45).close()


POOL = Pool()


@contextlib.contextmanager
def throwaway():
    browser = POOL.take()
    limit = threading.Timer(REQUEST_SECONDS, browser.process.kill)
    limit.daemon = True
    limit.start()
    try:
        yield browser
    finally:
        limit.cancel()
        browser.close()
        POOL.refill()


class Quiet(http.server.SimpleHTTPRequestHandler):
    def log_message(self, *_):
        pass


@contextlib.contextmanager
def served(folder):
    server = http.server.ThreadingHTTPServer(("127.0.0.1", 0), functools.partial(Quiet, directory=folder))
    threading.Thread(target=server.serve_forever, daemon=True).start()
    try:
        yield "http://127.0.0.1:%d" % server.server_port
    finally:
        server.shutdown()


def save(folder, name, data):
    os.makedirs(folder, exist_ok=True)
    path = os.path.join(folder, name)
    with open(path, "wb") as out:
        out.write(data)
    return {"file": os.path.relpath(path, BOX), "sha256": hashlib.sha256(data).hexdigest(), "bytes": len(data)}


def capture(browser, folder, stem, width, full=True):
    actual = browser.size(width, 844 if width < 600 else 900)
    data = browser.shot(full)
    return {"width": actual, **save(folder, "%s-%d.png" % (stem, width), data)}, data


def read(request):
    with throwaway() as browser:
        browser.go(request["url"])
        browser.size(1280, 800)
        page = browser.script(DESCRIBE)
        return {"page": page, "image": base64.b64encode(browser.shot(False)).decode() if request.get("image") else None}


def study(request):
    folder = os.path.join(BOX, request["folder"])
    with throwaway() as browser:
        browser.go(request["url"])
        shots = []
        image = None
        for width in request["widths"]:
            shot, _ = capture(browser, folder, request["stem"], width)
            shots.append(shot)
        browser.size(1280, 800)
        page = browser.script(DESCRIBE)
        image = base64.b64encode(browser.shot(False)).decode()
        notes = save(folder, request["stem"] + ".json", json.dumps(page, indent=2, ensure_ascii=False).encode())
        return {"page": page, "screenshots": shots, "notes": notes, "image": image}


def status_of(url):
    import urllib.request
    opener = urllib.request.build_opener(urllib.request.ProxyHandler({}))
    try:
        with opener.open(url, timeout=5) as reply:
            return reply.status
    except urllib.error.HTTPError as error:
        return error.code
    except OSError:
        return 0


def check(request):
    source = os.path.join(BOX, request["source"])
    folder = os.path.join(BOX, request["folder"])
    if not os.path.isdir(source):
        raise PageError("the project has no output yet")
    results = []
    images = []
    seen = {}

    def note(name, passed, detail, viewport=None):
        results.append({"name": name, "passed": bool(passed), "detail": detail, "viewport": viewport})

    with served(source) as base:
        with throwaway() as browser:
            for index, route in enumerate(request["routes"]):
                url = base + "/" + route.lstrip("/")
                code = status_of(url)
                note("route " + route, code == 200, "HTTP %s" % code)
                if code != 200:
                    continue
                browser.go(url)
                for width in request["widths"]:
                    label = "%dpx" % width
                    stem = "check-" + ("".join(c if c.isalnum() else "-" for c in route).strip("-") or "home")
                    shot, _ = capture(browser, folder, stem, width)
                    if index == 0:
                        images.append({"label": label, "image": base64.b64encode(browser.shot(False)).decode()})
                    found = browser.script(MEASURE)
                    note("fits " + route, not found["overflow"],
                         "no sideways scrolling" if not found["overflow"] else "wider than the screen: " + ", ".join(found["overflowing"]), label)
                    note("screenshot " + route, True, shot["file"], label)
                note("content " + route, not found["empty"], "page has visible content" if not found["empty"] else "page is blank")
                note("images " + route, not found["broken_images"] and not found["images_without_alt"],
                     "%d broken, %d without alt text" % (len(found["broken_images"]), found["images_without_alt"]))
                note("structure " + route, found["h1"] == 1 and found["language"] and bool(found["title"]),
                     "%d h1, language %s, title %s" % (found["h1"], "set" if found["language"] else "missing", "set" if found["title"] else "missing"))
                broken = []
                for link in found["links"]:
                    clean = link.split("#")[0]
                    if clean.startswith(base + "/"):
                        if clean not in seen:
                            seen[clean] = status_of(clean)
                        if seen[clean] != 200:
                            broken.append(clean[len(base):])
                note("links " + route, not broken, "all local links work" if not broken else "broken: " + ", ".join(broken[:8]))
    return {"results": results, "images": images}


def answer(connection):
    with connection:
        try:
            connection.settimeout(10)
            data = b""
            while part := connection.recv(1 << 20):
                data += part
            request = json.loads(data)
            reply = {"read": read, "study": study, "check": check}[request["action"]](request)
        except SlowPage:
            reply = {"error": "the page did not load in time"}
        except PageError as error:
            reply = {"error": str(error)}
        except Exception as error:  # reported to the caller, never swallowed
            reply = {"error": "the page helper failed: %s" % type(error).__name__}
        with contextlib.suppress(OSError):
            connection.settimeout(30)
            connection.sendall(json.dumps(reply).encode())


def main():
    only = open(SOCKET + ".lock", "w")
    try:
        fcntl.flock(only, fcntl.LOCK_EX | fcntl.LOCK_NB)
    except OSError:
        return
    with contextlib.suppress(FileNotFoundError):
        os.unlink(SOCKET)
    server = socket.socket(socket.AF_UNIX)
    server.bind(SOCKET)
    os.chmod(SOCKET, 0o600)
    server.listen(8)
    server.settimeout(IDLE_SECONDS)
    working = []
    while True:
        try:
            connection, _ = server.accept()
        except TimeoutError:
            working = [thread for thread in working if thread.is_alive()]
            if working:
                continue
            break
        thread = threading.Thread(target=answer, args=(connection,), daemon=True)
        thread.start()
        working = [thread] + [old for old in working if old.is_alive()]
    os.unlink(SOCKET)
    POOL.drain()


if __name__ == "__main__":
    main()
