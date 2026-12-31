import { cleanup, fireEvent, render, screen, waitFor, within } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { afterEach, expect, test, vi } from 'vitest';
import { App } from '../../app/App';
import { BackendContext } from '../../backend/context';
import { SampleBackend } from '../../backend/mock/sample';
import type { Project } from '../../domain/types';
import { ProjectPicker, SessionSearch } from './Picker';

afterEach(() => {
  cleanup();
  vi.unstubAllGlobals();
  localStorage.clear();
  history.replaceState(null, '', '/');
});

const recent: Project[] = [
  { name: '<img src=invalid>', id: 'a', available: false, sessions: [{ id: 'archived', status: 'idle', name: '<input>' }] },
  { name: 'Two', id: 'b', available: true, sessions: [] },
  { name: 'Three', id: 'c', available: true, sessions: [] },
];

test('project selection skips unavailable options, ignores IME Enter and uses the selected opaque ID', async () => {
  const dismiss = vi.fn();
  render(<BackendContext value={new SampleBackend()}>
    <ProjectPicker projects={recent} dismiss={dismiss} live/>
  </BackendContext>);
  const input = screen.getByRole('combobox');
  expect(screen.getByText('<img src=invalid>')).toBeTruthy();
  expect(document.querySelector('img')).toBeNull();
  await userEvent.click(screen.getByRole('option', { name: /invalid/ }));
  expect(screen.getByRole('option', { name: /Two/, selected: true })).toBeTruthy();
  input.focus();
  await userEvent.keyboard('{ArrowUp}');
  expect(screen.getByRole('option', { name: /Three/, selected: true }).id).toBe(input.getAttribute('aria-activedescendant'));
  fireEvent.keyDown(input, { key: 'Enter', isComposing: true });
  fireEvent.keyDown(input, { key: 'Enter', keyCode: 229 });
  expect(dismiss).not.toHaveBeenCalled();
  await userEvent.keyboard('{Enter}');
  expect(dismiss).toHaveBeenCalledOnce();
  expect(location.hash).toBe('#/?project=c');
});

test('handles folder picker cancellation and goes to the new registered project after a successful browse', async () => {
  const backend = new SampleBackend();
  const act = vi.spyOn(backend, 'act').mockResolvedValueOnce({ kind: 'refused', reason: { code: 'approval_declined', details: {} } })
    .mockResolvedValueOnce({ kind: 'done' });
  const load = vi.spyOn(backend, 'load').mockResolvedValue({ data: [recent[1]!], seq: 1 });
  const dismiss = vi.fn();
  render(<BackendContext value={backend}><ProjectPicker projects={[]} dismiss={dismiss} live/></BackendContext>);
  const browse = screen.getByRole('button', { name: '浏览本机文件夹' });
  await userEvent.click(browse);
  expect(dismiss).not.toHaveBeenCalled();
  expect(load).not.toHaveBeenCalled();
  await userEvent.click(browse);
  expect(act).toHaveBeenCalledWith({ type: 'chooseProject' });
  expect(load).toHaveBeenCalledWith('projects', {});
  expect(location.hash).toBe('#/?project=b');
  expect(dismiss).toHaveBeenCalledOnce();
});

test('keeps an unavailable session discoverable as text when the overview fails', async () => {
  const backend = new SampleBackend();
  vi.spyOn(backend, 'load').mockRejectedValue(new Error('unavailable'));
  const dismiss = vi.fn();
  render(<BackendContext value={backend}>
    <SessionSearch projects={recent} dismiss={dismiss} showAll={vi.fn()}/>
  </BackendContext>);
  await screen.findByText(/部分会话的详情/);
  const dialog = within(screen.getByRole('dialog'));
  expect(dialog.getByText('<input>')).toBeTruthy();
  expect(dialog.getByRole('option').getAttribute('aria-disabled')).toBe('true');
  await userEvent.keyboard('archived{Enter}');
  expect(dismiss).not.toHaveBeenCalled();
  expect((dialog.getByRole('button', { name: '打开会话' }) as HTMLButtonElement).disabled).toBe(true);
});

test('transfers a search to history, combines project and status filters and opens a matching task', async () => {
  vi.stubGlobal('matchMedia', () => Object.assign(new EventTarget(), { matches: false }));
  const user = userEvent.setup();
  render(<BackendContext value={new SampleBackend()}><App/></BackendContext>);
  await screen.findByText('升级 tokio 到新版本');
  const button = screen.getByRole('button', { name: '搜索会话' });
  await user.click(button);
  await user.keyboard('{Escape}');
  expect(document.activeElement).toBe(button);
  await user.click(button);
  await user.keyboard('shop');
  await user.click(screen.getByRole('button', { name: '全部会话' }));
  const table = within(await screen.findByRole('main'));
  const input = await screen.findByRole('searchbox');
  expect((input as HTMLInputElement).value).toBe('shop');
  await user.selectOptions(screen.getByRole('combobox', { name: '按项目筛选' }), 'shop-admin');
  await user.selectOptions(screen.getByRole('combobox', { name: '按状态筛选' }), 'ask');
  expect(await table.findByText('没有匹配的会话')).toBeTruthy();
  await user.click(table.getByRole('button', { name: '清除筛选' }));
  expect(table.getAllByRole('rowheader')).toHaveLength(8);
  await user.type(input, 'codex tokio');
  await waitFor(() => expect(table.getAllByRole('rowheader')).toHaveLength(1));
  await user.click(table.getByRole('link', { name: /升级 tokio/ }));
  expect(location.hash).toBe('#/session/tokio');
});
