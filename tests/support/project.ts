import { execFile } from 'node:child_process';
import { mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join, resolve } from 'node:path';
import { promisify } from 'node:util';

const binary = resolve(process.env.CARGO_TARGET_DIR ?? 'target', 'debug/matato-testing');
const execute = promisify(execFile);

export class Project {
  root = mkdtempSync(join(tmpdir(), 'matato-'));
  results = join(this.root, '.matato-testing/results');
  env = { ...process.env };

  suite(id: string, steps: object[]) {
    const dir = join(this.root, '.matato-testing/suites', id);
    mkdirSync(dir, { recursive: true });
    const suite = { kind: 'http', id, scenarios: [{ id: 'check', description: 'Check the response.', steps }] };
    writeFileSync(join(dir, 'suite.json'), JSON.stringify(suite));
  }

  async run(...args: string[]) {
    try {
      const output = await execute(binary, args, { cwd: this.root, env: this.env, timeout: 8000 });
      return { code: 0, ...output };
    } catch (error) {
      if (!(error instanceof Error && 'code' in error && typeof error.code === 'number'
        && 'stdout' in error && 'stderr' in error)) throw error;
      return { code: error.code, stdout: String(error.stdout), stderr: String(error.stderr) };
    }
  }

  latest() {
    return JSON.parse(readFileSync(join(this.results, 'latest.json'), 'utf8'));
  }

  dispose() {
    rmSync(this.root, { recursive: true, force: true });
  }
}
