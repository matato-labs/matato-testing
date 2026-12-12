const el = (id) => document.getElementById(id);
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
read();
