import { cleanup, render, screen, waitFor, within } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { afterEach, expect, test, vi } from 'vitest';
import { BackendContext } from '../../backend/context';
import { RuntimeBackend } from '../../backend/runtime';
import { setLanguage } from '../../i18n';
import { RuntimeApp } from '../../app/RuntimeApp';

afterEach(() => { cleanup(); setLanguage('system'); location.hash = ''; });

function comparison(phase?: string) {
  setLanguage('en');
  location.hash = '#/monitor/compare';
  const criteria = [{ name: 'Verify cart', how: 'verify', from: 'ievolve-checks.json', mark: 'folder' }];
  const executors = [{ id: 'dsh' }, { id: 'pi' }, { id: 'codex', reason: 'executor_missing' }];
  const run = phase && { id: 'live-run', phase, goal: 'Total the cart', criteria, executors: ['dsh', 'pi'], results: [
    { who: 'dsh', session: 'first', passed: 1, verdict: 'passed', eligible: true, requests: 2,
      changes: [{ path: 'cart.js', before: '0', after: '<button>Apply automatically</button>' }] },
    { who: 'pi', session: 'second', passed: 0, verdict: 'failed', eligible: false, requests: 3, changes: [] },
  ] };
  const invoke = vi.fn(async (command: string, args: Record<string, unknown>) => {
    if (command === 'act') return { kind: 'done' };
    const { view } = args.request as {view: string};
    return { seq: 0, data: view === 'projects' ? [{ id: 'shop', name: 'Shop', available: true, sessions: [] }] :
      { executors, criteria, run, revision: 'frozen' } };
  });
  render(<BackendContext value={new RuntimeBackend(invoke)}><RuntimeApp/></BackendContext>);
  return invoke;
}

test('only selected executors and exclusions cross the bridge, without editable commands', async () => {
  const user = userEvent.setup();
  const invoke = comparison();
  const start = await screen.findByRole('button', { name: 'Review comparison' });
  expect((screen.getByRole('checkbox', { name: /Verify cart/ }) as HTMLInputElement).disabled).toBe(true);
  expect((screen.getByRole('checkbox', { name: /Codex/ }) as HTMLInputElement).disabled).toBe(true);
  await user.type(screen.getByRole('textbox'), 'Total the cart');
  await user.click(screen.getByRole('checkbox', { name: /DSH/ }));
  expect((start as HTMLButtonElement).disabled).toBe(true);
  await user.click(screen.getByRole('checkbox', { name: /Pi/ }));
  await user.click(start);
  expect(invoke).toHaveBeenCalledWith('act', { action: { type: 'compare', project: 'shop', text: 'Total the cart',
    executors: ['dsh', 'pi'], selection: { revision: 'frozen', omit: [] } } });
});

test('only a verified result is selectable and the action carries no file contents', async () => {
  const invoke = comparison('ready');
  const user = userEvent.setup();
  await user.click(await screen.findByRole('button', { name: 'Choose DSH' }));
  expect(screen.queryByRole('button', { name: /apply automatically|choose pi/i })).toBeNull();
  expect(invoke).not.toHaveBeenCalledWith('act', expect.anything());
  await user.click(screen.getByRole('button', { name: 'Cancel' }));
  expect(screen.queryByRole('button', { name: 'Confirm and apply DSH' })).toBeNull();
  expect(invoke).not.toHaveBeenCalledWith('act', expect.anything());
  await user.click(screen.getByRole('button', { name: 'Choose DSH' }));
  await user.click(screen.getByRole('button', { name: 'Confirm and apply DSH' }));
  await waitFor(() => expect(invoke).toHaveBeenCalledWith('act', { action: {
    type: 'selectResult', project: 'shop', run: 'live-run', who: 'dsh',
  } }));
});

test('an incomplete comparison has no winner even if one result passed', async () => {
  comparison('insufficient');
  await screen.findByText('Insufficient evidence');
  expect(screen.queryByRole('button', { name: /choose dsh/i })).toBeNull();
});

test('each result links to its own evidence and keeps file contents keyboard-readable and inert', async () => {
  const invoke = comparison('ready');
  const dsh = within(await screen.findByRole('article', { name: 'DSH' }));
  const pi = within(screen.getByRole('article', { name: 'Pi' }));
  expect(dsh.getByRole('link').getAttribute('href')).toBe('#/monitor/delivery?project=first');
  expect(pi.getByRole('link').getAttribute('href')).toBe('#/monitor/delivery?project=second');
  expect(pi.getByText('No file changes')).toBeTruthy();
  const original = dsh.getByRole('region', { name: 'Original · cart.js' });
  const proposed = dsh.getByRole('region', { name: 'Proposed · cart.js' });
  original.focus();
  await userEvent.tab();
  expect(document.activeElement).toBe(proposed);
  expect(proposed.textContent).toBe('<button>Apply automatically</button>');
  expect(proposed.querySelector('button')).toBeNull();
  expect(invoke).not.toHaveBeenCalledWith('act', expect.anything());
});
