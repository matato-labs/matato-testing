import assert from 'node:assert/strict';
import { After, Before, Given, Then, When, World, setWorldConstructor } from '@cucumber/cucumber';
import { Endpoint } from '../support/endpoint.ts';
import { Project } from '../support/project.ts';

class Replay extends World {
  project = new Project();
  target = new Endpoint();
  proxy = new Endpoint();
  result!: Awaited<ReturnType<Project['run']>>;

  async replay(steps: object[]) {
    this.project.suite('fixture', steps);
    this.result = await this.project.run('execute', '--id', 'fixture', '--origin', this.target.origin);
  }
}

setWorldConstructor(Replay);
Before(async function (this: Replay) {
  await this.target.start();
});
After(function (this: Replay) {
  this.target.close();
  this.proxy.close();
  this.project.dispose();
});

Given('the target returns {int} with JSON', function (this: Replay, status: number, body: string) {
  this.target.replies.push({ status, body: JSON.stringify(JSON.parse(body)) });
});

Given('an HTTP proxy is configured', async function (this: Replay) {
  await this.proxy.start();
  for (const key of ['HTTP_PROXY', 'http_proxy', 'ALL_PROXY', 'all_proxy']) {
    this.project.env[key] = this.proxy.origin;
  }
  this.project.env.NO_PROXY = this.project.env.no_proxy = '';
});

When('I replay these HTTP steps', { timeout: 12000 }, async function (this: Replay, json: string) {
  await this.replay(JSON.parse(json));
});

When('I replay GET {string} expecting {int}', { timeout: 12000 }, async function (
  this: Replay, path: string, status: number,
) {
  await this.replay([{ id: 'read', description: 'Read the resource.', method: 'GET', path, status }]);
});

When('I replay GET {string} expecting JSON {string} to equal {string}', { timeout: 12000 }, async function (
  this: Replay, path: string, pointer: string, value: string,
) {
  await this.replay([{
    id: 'read', description: 'Check the response.', method: 'GET', path, status: 200,
    json: { [pointer]: value },
  }]);
});

Then('the run verdict is {word}', function (this: Replay, status: string) {
  const code = new Map([['pass', 0], ['fail', 1], ['blocked', 2]]).get(status);
  assert.equal(this.result.code, code, this.result.stderr + this.result.stdout);
  const report = this.project.latest();
  assert.equal(report.status, status);
  assert.equal(report.suites[0].scenarios[0].status, status);
});

Then('the failing step is {word}', function (this: Replay, id: string) {
  assert.equal(this.project.latest().suites[0].scenarios[0].failing_step, id);
});

Then('the target receives {word} {string}', function (this: Replay, method: string, path: string) {
  const request = this.target.requests.at(-1);
  assert.ok(request, 'Expected a request');
  assert.equal(request.method, method);
  assert.equal(request.path, path);
});

Then('the target receives this JSON body', function (this: Replay, body: string) {
  assert.deepEqual(JSON.parse(this.target.requests.at(-1)!.body), JSON.parse(body));
});

Then('the proxy receives no requests', function (this: Replay) {
  assert.deepEqual(this.proxy.requests, []);
});
