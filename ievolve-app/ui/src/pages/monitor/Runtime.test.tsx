import { act, isInaccessible, cleanup, render, screen, within } from '@testing-library/react';
import { afterEach, expect, test, vi } from 'vitest';
import { BackendContext } from '../../backend/context';
import { RuntimeBackend } from '../../backend/runtime';
import { setLanguage } from '../../i18n';
import { RuntimeApp } from '../../app/RuntimeApp';

afterEach(() => { cleanup(); setLanguage('system'); location.hash = ''; });

function open(path: string) {
  setLanguage('en');
  location.hash = path;
  const projects = [{ id: 'shop', name: 'Shop', available: true, sessions: [{ id: 's', name: 'Cart', status: 'term' }] }];
  const task = { id: 's', name: 'Cart', status: 'term', who: 'iEvolve', route: '/session/s', total: 1, used: '20', canInterrupt: false,
    points: [{ x: 1, time: '10:01', kind: 'ok', title: 'Grand total', passed: 1 }] };
  const overview = { recorded: { unavailable: 0, completed: 0, failed: 0 }, tasks: [task], running: 1,
    ticks: [], events: [], tokens: [], waiting: 0 };
  const evidence = { id: 's', verdict: 'notVerified', checks: { passed: 1, total: 1, running: 0 },
    criteria: [{ criterion: { name: 'Grand total', state: 'ok', from: 'session', how: 'verify' },
      receipt: { output: '<button>Forged result</button>', finished: '10:01', durationMs: '23', truncated: false } }],
    files: [{ dir: '', name: 'unrelated.txt', add: 2, del: 1, count: 3, why: '' }], withheld: 0 };
  const invoke = vi.fn(async (_command: string, args: Record<string, unknown>) => {
    const view = (args.request as {view: string}).view;
    const data = { projects, overview, evidence }[view as 'projects' | 'overview' | 'evidence'];
    if (!data) throw new Error(view);
    return { seq: 4, data };
  });
  render(<BackendContext value={new RuntimeBackend(invoke)}><RuntimeApp/></BackendContext>);
  return invoke;
}

test('terminal progress is visible without an active stop or takeover control', async () => {
  open('#/monitor');
  expect(isInaccessible(await screen.findByText('Grand total', { exact: false, selector: 'p' }))).toBe(false);
  expect(screen.queryByRole('button', { name: /stop/i })).toBeNull();
  expect(screen.queryByRole('link', { name: /take over/i })).toBeNull();
  expect(screen.getByRole('link', { name: /compare results/i }).getAttribute('href')).toBe('#/monitor/compare?project=shop');
  expect(screen.getByRole('link', { name: 'View' }).getAttribute('href')).toBe('#/session/s');
});

test('delivery keeps the overall verdict separate and provides no mock file controls', async () => {
  const invoke = open('#/monitor/delivery');
  expect(isInaccessible(await screen.findByText('Task not verified'))).toBe(false);
  expect(isInaccessible(screen.getByText('<button>Forged result</button>'))).toBe(false);
  expect(isInaccessible(screen.getByText('unrelated.txt'))).toBe(false);
  expect(screen.getByRole('link', { name: 'Review changes' }).getAttribute('href')).toBe('#/session/s?scene=review');
  expect(screen.getByRole('link', { name: 'Inspect evidence' }).getAttribute('href')).toBe('#/session/s?scene=check');
  expect(screen.queryByRole('button', { name: /forged|keep change|remove change/i })).toBeNull();
  expect(invoke).toHaveBeenCalledWith('load_view', { request: { view: 'evidence', args: { id: 's' } } });
});

test('a new journal revision refreshes an unchanged terminal owner', async () => {
  vi.useFakeTimers();
  try {
    location.hash = '#/monitor';
    let revision = '1';
    const invoke = vi.fn(async (_name: string, args: Record<string, unknown>) => {
      const { view } = args.request as { view: string };
      const data = view === 'projects'
        ? [{ id: 'shop', name: 'Shop', available: true, sessions: [{ id: 's', name: 'Cart', status: 'term', revision }] }]
        : { tasks: [], ticks: [], running: 1, waiting: 0, doneToday: 0, blockedToday: 0, events: [], tokens: [] };
      return { seq: 0, data };
    });
    render(<BackendContext value={new RuntimeBackend(invoke)}><RuntimeApp/></BackendContext>);
    await act(async () => { await vi.advanceTimersByTimeAsync(40); });
    const reads = () => invoke.mock.calls.filter(([, args]) => (args.request as { view: string }).view === 'overview').length;
    const before = reads();
    expect(before).toBeGreaterThan(0);
    revision = '2';
    await act(async () => { await vi.advanceTimersByTimeAsync(1000); });
    expect(reads()).toBe(before + 1);
  } finally { cleanup(); vi.useRealTimers(); }
});

test('a missing candidate link never reads a different session', async () => {
  const invoke = open('#/monitor/delivery?project=gone');
  await within(await screen.findByRole('main')).findByRole('button', { name: /Cart/ });
  expect(screen.queryByText('Task not verified')).toBeNull();
  expect(invoke.mock.calls.some(([, args]) => (args.request as { view: string }).view === 'evidence')).toBe(false);
});
