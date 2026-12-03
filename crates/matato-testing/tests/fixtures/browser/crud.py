#!/usr/bin/python3
"""Disposable synthetic CRUD service and its trusted lifecycle entrypoints."""
import http.server
import json
import os
from pathlib import Path
import shutil
import subprocess
import sys
import time
import urllib.error
import urllib.request

ORIGIN = os.environ['MATATO_TARGET'].rstrip('/')
RUN = os.environ['MATATO_RUN_ID']
OWNER = 'X-Matato-Run-Id'
STATE = Path(f'owned-{RUN}')
HTML = b'''<!doctype html><meta charset=utf-8><title>Synthetic widgets</title>
<label>Widget name <input id=name></label>
<label>Kind <select id=kind><option>standard</option><option>special</option></select></label>
<label>Enabled <input id=enabled type=checkbox></label>
<button id=add>Create</button><button id=change>Update</button><button id=remove>Delete</button>
<button id=deny>Forbidden</button><p data-testid=status></p><p data-testid=session></p><section id=widget></section>
<button id=load-value>Load value</button><p data-testid=pending-value>Loading</p>
<button id=use-saved>Open saved view</button><button id=use-other>Open other view</button>
<p data-testid=duplicate-value>Loading</p><input data-testid=duplicate-value value='Synthetic Beta'>
<script src=/app.js defer></script>'''
SCRIPT = b'''const el = (id) => document.getElementById(id);
const status = document.querySelector('[data-testid=status]');
document.querySelector('[data-testid=session]').textContent = localStorage.getItem('visited') ? 'Existing session' : 'Fresh session';
localStorage.setItem('visited', 'true');
async function read() {
  const row = await (await fetch('/widget')).json();
  el('widget').replaceChildren();
  if (row) {
    const item = document.createElement('p');
    item.dataset.testid = 'saved';
    item.textContent = `${row.name} / ${row.kind} / ${row.enabled}`;
    el('widget').append(item);
    el('name').value = row.name;
  }
  status.textContent = 'Loaded';
}
async function write(method) {
  const body = JSON.stringify({name: el('name').value, kind: el('kind').value, enabled: el('enabled').checked});
  const response = await fetch('/widget', {method, body, headers: {'Content-Type': 'application/json'}});
  if (!response.ok) return;
  await read();
  status.textContent = {POST: 'Created', PATCH: 'Updated', DELETE: 'Deleted'}[method];
}
el('add').onclick = () => write('POST');
el('change').onclick = () => write('PATCH');
el('remove').onclick = () => write('DELETE');
el('load-value').onclick = () => setTimeout(() => {
  const placeholder = document.querySelector('[data-testid=pending-value]');
  const input = document.createElement('input');
  input.dataset.testid = placeholder.dataset.testid;
  input.value = 'Synthetic Beta';
  placeholder.replaceWith(input);
}, 750);
el('deny').onclick = async () => {
  await fetch('/forbidden', {method: 'POST'});
  status.textContent = 'Forbidden reached';
};
el('use-saved').onclick = () => {
  const socket = new WebSocket('ws://' + location.host + '/notifications');
  socket.onclose = async () => {
    const response = await fetch('/entries/row-1?view=saved');
    if (!response.ok) return;
    history.pushState({}, '', '/saved/row-1?view=saved');
    status.textContent = await response.text();
  };
};
el('use-other').onclick = async () => {
  const response = await fetch('/entries/row-1?view=other');
  status.textContent = await response.text();
};
read();'''


def audit(event):
    with open('audit', 'a', encoding='utf-8') as file:
        print(f'{event} {RUN}', file=file)


class Handler(http.server.BaseHTTPRequestHandler):
    def log_message(self, *_):
        pass

    def reply(self, body=b'', mime='application/json', status=200):
        self.send_response(status)
        self.send_header('Content-Type', mime)
        self.send_header('Content-Length', str(len(body)))
        self.end_headers()
        self.wfile.write(body)

    def owns_request(self):
        owner = self.headers.get(OWNER)
        return owner == RUN if self.server.require_owner else owner is None

    def do_GET(self):
        if self.path == '/notifications':
            audit('SOCKET')
            return self.reply(status=403)
        if self.path == '/entries/row-1?view=other':
            audit('OTHER_VIEW')
            return self.reply(b'Other view', 'text/plain')
        if self.path == '/ready':
            if Path('hold-proof').exists() and self.headers.get(OWNER) != RUN:
                Path('proof-started').touch()
                deadline = time.monotonic() + 2
                while Path('hold-proof').exists() and time.monotonic() < deadline:
                    time.sleep(0.01)
                return self.reply(status=503)
            return self.reply(json.dumps({'run_id': RUN, 'synthetic': True, 'state': 'dirty' if self.server.row else 'empty'}).encode())
        if not self.owns_request():
            return self.reply(status=403)
        if self.path == '/':
            other = os.environ.get('OTHER_TEST_ORIGIN')
            link = f'<a href="{other}">Other site</a>'.encode() if other else b''
            return self.reply(HTML + link, 'text/html')
        if self.path == '/app.js':
            return self.reply(SCRIPT, 'application/javascript')
        if self.path == '/widget':
            return self.reply(json.dumps(self.server.row).encode())
        if self.path == '/entries/row-1?view=saved':
            audit('SAVED_VIEW')
            return self.reply(b'Saved view loaded', 'text/plain')
        self.reply(b'<!doctype html><title>Page not found</title>', 'text/html', status=404)

    def mutate(self):
        if self.path == '/forbidden':
            # Record any arrival, even if it lacks an owner and cannot mutate.
            audit('FORBIDDEN')
            return self.reply(status=403)
        if not self.owns_request():
            return self.reply(status=403)
        if self.path == '/stop' and self.command == 'POST':
            self.server.stopping = True
            return self.reply(status=204)
        if self.path != '/widget':
            return self.reply(status=404)
        if (self.command == 'POST') != (self.server.row is None):
            return self.reply(status=409)
        body = self.rfile.read(int(self.headers['Content-Length']))
        self.server.row = None if self.command == 'DELETE' else json.loads(body)
        (STATE / 'row.json').write_text(json.dumps(self.server.row))
        audit(self.command)
        self.reply(status=204)

    do_POST = do_PATCH = do_DELETE = mutate


def serve(require_owner=True):
    port = int(ORIGIN.rsplit(':', 1)[1])
    with http.server.HTTPServer(('127.0.0.1', port), Handler) as server:
        server.require_owner = require_owner
        server.stopping = False
        server.row = None
        audit('START')
        while not server.stopping:
            server.handle_request()
    (STATE / 'stopped').touch()


def ready():
    for _ in range(50):
        try:
            request = urllib.request.Request(ORIGIN + '/ready', headers={OWNER: RUN})
            with urllib.request.urlopen(request, timeout=0.1) as response:
                if json.load(response)['run_id'] == RUN:
                    return
        except OSError:
            time.sleep(0.02)
    sys.exit(1)


def stop():
    request = urllib.request.Request(ORIGIN + '/stop', method='POST', headers={OWNER: RUN})
    with urllib.request.urlopen(request, timeout=1) as response:
        if response.status != 204:
            sys.exit(1)
    for _ in range(50):
        if (STATE / 'stopped').exists():
            audit('STOP')
            shutil.rmtree(STATE)
            return
        time.sleep(0.02)
    sys.exit(1)


if sys.argv[1] == 'start':
    STATE.mkdir()
    with open(os.devnull, 'wb') as sink:
        subprocess.Popen([sys.executable, __file__, 'serve'], stdin=subprocess.DEVNULL,
                         stdout=sink, stderr=sink, start_new_session=True)
elif sys.argv[1] == 'ready':
    ready()
elif sys.argv[1] in ('stop', 'unsafe-stop'):
    stop()
    sys.exit(int(sys.argv[1] == 'unsafe-stop'))
elif sys.argv[1] == 'serve-existing':
    STATE.mkdir()
    serve(require_owner=False)
else:
    serve()
