import { expect, it, vi } from 'vitest';
import register from '../../extensions/matato-testing.ts';

it('shows Pi command guidance, planning errors and replay results', async () => {
  const registerCommand = vi.fn();
  const notify = vi.fn();
  const exec = async () => ({ code: 1, stdout: 'Run failed\n', stderr: 'Scenario check: fail\n' });
  register({ registerCommand, exec, getCommands: () => [] } as unknown as Parameters<typeof register>[0]);
  const [name, command] = registerCommand.mock.calls[0];
  const context = { hasUI: true, ui: { notify }, isIdle: () => true };
  await command.handler('', context);
  await command.handler('plan a login', { ...context, isIdle: () => false });
  await command.handler('plan a login', context);
  await command.handler('execute --all', context);
  expect({ name, description: command.description, notifications: notify.mock.calls }).toMatchSnapshot();
});
