import json
import os
import subprocess
import sys
import tarfile
import tempfile
import time
import zipfile

SUFFIX = ".exe" if os.name == "nt" else ""


def unpack(package, into):
    if os.path.isdir(package):
        return package
    if package.endswith(".zip"):
        zipfile.ZipFile(package).extractall(into)
    else:
        with tarfile.open(package) as archive:
            archive.extractall(into)
    return into


def find_binaries(root):
    for folder, _, files in os.walk(root):
        if "sooth-mcp" + SUFFIX in files and "sooth" + SUFFIX in files:
            return folder
    raise SystemExit("sooth binaries not found in " + root)


work = tempfile.mkdtemp()
binaries = find_binaries(unpack(sys.argv[1], os.path.join(work, "package")))
vault = os.path.join(work, "vault")
os.makedirs(vault)
with open(os.path.join(vault, "Note.md"), "w", encoding="utf-8") as f:
    f.write("# Note\n\n[[Other]] #test\n")
home = os.path.join(work, "home")
env = dict(
    os.environ,
    HOME=home,
    APPDATA=os.path.join(home, "appdata"),
    LOCALAPPDATA=os.path.join(home, "localappdata"),
    XDG_CONFIG_HOME=os.path.join(home, "config"),
    XDG_DATA_HOME=os.path.join(home, "data"),
    XDG_CACHE_HOME=os.path.join(home, "cache"),
)
failed = False


def check(name, ok):
    global failed
    print(("PASS " if ok else "FAIL ") + name, flush=True)
    failed = failed or not ok


mcp = subprocess.Popen(
    [os.path.join(binaries, "sooth-mcp" + SUFFIX), "--vault", vault],
    stdin=subprocess.PIPE,
    stdout=subprocess.PIPE,
    text=True,
    encoding="utf-8",
    env=env,
)


def call(request_id, method, params):
    mcp.stdin.write(json.dumps({"jsonrpc": "2.0", "id": request_id, "method": method, "params": params}) + "\n")
    mcp.stdin.flush()
    return json.loads(mcp.stdout.readline())


call(1, "initialize", {"protocolVersion": "2025-06-18", "capabilities": {}, "clientInfo": {"name": "smoke", "version": "1"}})
tools = call(2, "tools/list", {})["result"]["tools"]
check("sooth-mcp lists tools", len(tools) > 0)
info = json.loads(call(3, "tools/call", {"name": "vault_info", "arguments": {}})["result"]["content"][0]["text"])
extensions = info.get("extensions", {})
print("plugins:", [p["id"] for p in extensions.get("plugins", [])], "errors:", extensions.get("plugin_errors"), flush=True)
check("sooth-mcp reads the vault", "Note" in json.dumps(info))
check("plugin libraries load without errors", "plugin_errors" in extensions and not extensions["plugin_errors"])
mcp.terminate()

app = subprocess.Popen([os.path.join(binaries, "sooth" + SUFFIX), vault], env=env)
time.sleep(20)
alive = app.poll() is None
for data in (env["LOCALAPPDATA"], env["XDG_DATA_HOME"]):
    startup_error = os.path.join(data, "sooth", "startup-error.log")
    if os.path.exists(startup_error):
        with open(startup_error, encoding="utf-8") as f:
            print("startup error:", f.read().strip(), flush=True)
        alive = False
print(("PASS" if alive else "WARN") + " sooth keeps running (exit code %s)" % app.returncode, flush=True)
if app.poll() is None:
    app.kill()
sys.exit(1 if failed else 0)
