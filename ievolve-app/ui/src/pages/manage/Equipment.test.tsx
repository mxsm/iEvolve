import { cleanup, render, screen, waitFor } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { afterEach, expect, test, vi } from 'vitest';
import { BackendContext } from '../../backend/context';
import { RuntimeBackend } from '../../backend/runtime';
import { setLanguage } from '../../i18n';
import { RuntimeApp } from '../../app/RuntimeApp';

afterEach(() => { cleanup(); setLanguage('system'); location.hash = ''; });

function start(page: string, approved = false) {
  setLanguage('en');
  location.hash = '#/manage/' + page;
  const service = {name: 'cart', command: '["python3","<button>Do not trust</button>"]', requested: ['CART_FLAG'], selected: [],
    status: approved ? 'approved' : 'pending', granted: approved, discovered: approved, tools: approved ?
      [{name: 'total', hints: ['readOnlyHint=true'], effect: 'write', seconds: 20}] : []};
  const invoke = vi.fn(async (command: string, args: Record<string, unknown>) => {
    if (command === 'act') return {kind: 'done'};
    const {view} = args.request as {view: string};
    return {seq: 0, data: view === 'projects' ? [{id: 'shop', name: 'Shop', available: true, sessions: []}] :
      view === 'equipment' ? {revision: 'seen', writable: true, exercise: 'Inspect the root', model: 'example', local: false,
        executors: [{id: 'native'}, {id: 'pi', reason: 'executor_missing'}], servers: [service]} : null};
  });
  render(<BackendContext value={new RuntimeBackend(invoke)}><RuntimeApp/></BackendContext>);
  return (change: object) => waitFor(() => expect(invoke).toHaveBeenCalledWith('act',
    {action: {type: 'manageTools', project: 'shop', revision: 'seen', change}}));
}

test('a repository server cannot start or supply a default environment grant', async () => {
  const user = userEvent.setup();
  const sent = start('mcp');
  expect(await screen.findByText(/python3/)).toBeTruthy();
  expect(screen.queryByRole('button', {name: /do not trust|discover tools/i})).toBeNull();
  expect((screen.getByRole('checkbox', {name: 'CART_FLAG'}) as HTMLInputElement).checked).toBe(false);
  await user.click(screen.getByRole('button', {name: 'Review server'}));
  await sent({op: 'reviewServer', name: 'cart', env: []});
});

test('untrusted hints never replace a recorded rule', async () => {
  const user = userEvent.setup();
  const sent = start('mcp', true);
  expect(await screen.findByText('readOnlyHint=true')).toBeTruthy();
  expect((screen.getByRole('combobox', {name: 'Recorded effect'}) as HTMLSelectElement).value).toBe('write');
  await user.click(screen.getByRole('button', {name: 'Revoke'}));
  await sent({op: 'revoke', name: 'cart'});
});

test('registration accepts an argument list without executing it', async () => {
  const user = userEvent.setup();
  const sent = start('mcp');
  await user.type(await screen.findByLabelText('Server name'), 'new');
  await user.type(screen.getByLabelText('Program'), 'python3');
  await user.type(screen.getByLabelText('Arguments, one per line'), '-I{Enter}cart server.py');
  await user.click(screen.getByRole('button', {name: 'Review registration'}));
  await sent({op: 'registerLocal', name: 'new', command: 'python3', args: ['-I', 'cart server.py'], env: []});
});

test('the host owns the exercise and unavailable programs have no launch action', async () => {
  const user = userEvent.setup();
  const sent = start('executors');
  const buttons = await screen.findAllByRole('button', {name: 'Run trial task'});
  expect(buttons).toHaveLength(1);
  expect(screen.queryByRole('button', {name: /upgrade|switch versions/i})).toBeNull();
  await user.click(buttons[0]!);
  await sent({op: 'trial', who: 'native'});
});
