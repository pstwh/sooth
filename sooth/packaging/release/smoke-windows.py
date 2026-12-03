import json
import os
import subprocess
import sys
import tempfile
import time
import zipfile

package = sys.argv[1]
work = tempfile.mkdtemp()
if os.path.isdir(package):
    root = package
else:
    zipfile.ZipFile(package).extractall(work)
    root = os.path.join(work, os.listdir(work)[0])
suffix = ".exe" if os.name == "nt" else ""
vault = os.path.join(work, "vault")
os.makedirs(vault)
with open(os.path.join(vault, "Nota.md"), "w", encoding="utf-8") as f:
    f.write("# Nota\n\n[[Outra]] #teste\n")
env = dict(os.environ, APPDATA=os.path.join(work, "appdata"), LOCALAPPDATA=os.path.join(work, "localappdata"))
failed = False


def check(name, ok):
    global failed
    print(("PASS " if ok else "FAIL ") + name, flush=True)
    failed = failed or not ok


mcp = subprocess.Popen(
    [os.path.join(root, "sooth-mcp" + suffix), "--vault", vault],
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
check("sooth-mcp reads the vault", "Nota" in json.dumps(info))
check("plugin libraries load without errors", "plugin_errors" in extensions and not extensions["plugin_errors"])
mcp.terminate()

app = subprocess.Popen([os.path.join(root, "sooth" + suffix), vault], env=env)
time.sleep(20)
alive = app.poll() is None
startup_error = os.path.join(env["LOCALAPPDATA"], "sooth", "startup-error.log")
if os.path.exists(startup_error):
    with open(startup_error, encoding="utf-8") as f:
        print("startup error:", f.read().strip(), flush=True)
    alive = False
print(("PASS" if alive else "WARN") + " sooth keeps running (exit code %s)" % app.returncode, flush=True)
if app.poll() is None:
    app.kill()
sys.exit(1 if failed else 0)
