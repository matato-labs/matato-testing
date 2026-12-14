import { createHash } from 'node:crypto';
import { mkdirSync, readFileSync, writeFileSync } from 'node:fs';
import { join } from 'node:path';
import { JSDOM } from 'jsdom';
import { afterEach, beforeEach, expect, it } from 'vitest';
import { Project } from '../support/project.ts';
import { Endpoint } from '../support/endpoint.ts';

let project: Project;
let target: Endpoint;

beforeEach(() => {
  project = new Project();
  target = new Endpoint();
});

afterEach(() => {
  target.close();
  project.dispose();
});

function normalize(text: string) {
  return text.replaceAll(project.root, '[project]')
    .replace(/\b[a-f0-9]{32}\b/g, '[run]')
    .replace(/\d+ ms/g, '[time]')
    .replace(/ +$/gm, '');
}

function addSuite(id: string) {
  project.suite(id, [
    { id: 'read', method: 'GET', path: '/health', status: 200, description: 'Read health.' },
  ]);
}

async function render() {
  const result = await project.run('report');
  expect(result.code, result.stderr).toBe(0);
  const html = readFileSync(join(project.results, 'run-map.html'), 'utf8');
  // Only render reports produced from these local fixtures.
  const dom = new JSDOM(html, { runScripts: 'dangerously' });
  dom.window.document.querySelector('script')!.remove();
  return dom.window;
}

it('shows CLI usage and catalog views', async () => {
  addSuite('health');
  for (const args of [['--help'], ['describe', '--suites'], ['describe', '--scenarios'], ['describe', '--all']]) {
    const result = await project.run(...args);
    expect(result.code, result.stderr).toBe(0);
    expect(normalize(result.stdout)).toMatchSnapshot(args.join(' '));
  }
});

it('shows the empty run map', async () => {
  const view = await render();
  expect(view.document.body.innerHTML).toMatchSnapshot();
  view.close();
});

it('shows declared suites and switches the selected suite', async () => {
  addSuite('health');
  addSuite('readiness');
  const view = await render();
  expect(view.document.body.innerHTML).toMatchSnapshot();
  view.location.hash = '#suite-1';
  view.dispatchEvent(new view.HashChangeEvent('hashchange'));
  expect(view.document.querySelector('nav')!.outerHTML).toMatchSnapshot();
  expect(view.document.querySelector('section:not([hidden]) h2')?.textContent).toBe('readiness');
  view.close();
});

it.each([200, 404])('shows CLI progress, summary and map for HTTP %i', async status => {
  addSuite('health');
  await target.start();
  target.replies.push({ status, body: '{}' });
  const result = await project.run('execute', '--all', '--origin', target.origin, '--verbose');
  expect(result.code, result.stderr).toBe(status === 200 ? 0 : 1);
  expect(normalize(result.stdout)).toMatchSnapshot();
  expect(normalize(result.stderr).replace(/ +\[time\]/g, ' [time]')).toMatchSnapshot();
  const view = await render();
  expect(normalize(view.document.body.innerHTML)).toMatchSnapshot();
  view.close();
});

it('shows browser evidence and opens the screenshot viewer', async () => {
  const run = '0123456789abcdef0123456789abcdef';
  const dir = join(project.results, 'runs', run);
  mkdirSync(dir, { recursive: true });
  const png = Buffer.from('iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAIAAACQd1PeAAAADElEQVR4nGP4z8AAAAMBAQDJ/pLvAAAAAElFTkSuQmCC', 'base64');
  writeFileSync(join(dir, 'screenshot-000001.png'), png);
  const step = {
    id: 'open', action: 'Navigate', status: 'pass', phase: 'Replay', facts: [],
    screenshot: 1, screenshot_sha256: [...createHash('sha256').update(png).digest()],
  };
  const scenario = { id: 'home', status: 'pass', steps: [step] };
  const latest = {
    version: 1, run_id: run, selector: 'shop', status: 'pass',
    suites: [{ id: 'shop', status: 'pass', scenarios: [scenario] }],
  };
  writeFileSync(join(project.results, 'latest.json'), JSON.stringify(latest));
  const view = await render();
  const doc = view.document;
  expect(doc.querySelector('article')!.outerHTML).toMatchSnapshot();
  const dialog = doc.querySelector('dialog')!;
  // jsdom exposes the open attribute but not the native dialog methods.
  dialog.showModal = () => { dialog.open = true; };
  dialog.close = () => { dialog.open = false; };
  doc.querySelector<HTMLButtonElement>('.preview')!.click();
  expect(dialog.open).toBe(true);
  expect(dialog.outerHTML).toMatchSnapshot();
  dialog.querySelector('button')!.click();
  expect(dialog.open).toBe(false);
  view.close();
});
