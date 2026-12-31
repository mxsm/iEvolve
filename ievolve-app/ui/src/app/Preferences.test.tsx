import { cleanup, render, renderHook, screen, waitFor } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { afterEach, beforeEach, expect, test, vi } from 'vitest';
import { BackendContext } from '../backend/context';
import { SampleBackend } from '../backend/mock/sample';
import { App } from './App';
import { usePreferences, useStartupAnimation } from './preferences';
import { readPreferences } from './display';
import { useTheme, type Theme } from './theme';

beforeEach(() => vi.stubGlobal('matchMedia', () => Object.assign(new EventTarget(), { matches: false })));
afterEach(() => {
  cleanup();
  history.replaceState(null, '', '/');
  localStorage.clear();
  vi.unstubAllGlobals();
});

test('appearance settings take effect globally, persist and can be reversed', async () => {
  const user = userEvent.setup();
  history.replaceState(null, '', '#/settings/appearance');
  const mount = () => render(<BackendContext value={new SampleBackend()}><App/></BackendContext>);
  mount();
  await user.click(await screen.findByRole('button', { name: '深色' }));
  await user.click(screen.getByRole('button', { name: '大' }));
  await user.click(screen.getByRole('switch', { name: '减少动画' }));
  expect(document.documentElement.dataset).toMatchObject({ theme: 'dark', calm: 'true', size: 'large' });
  cleanup();
  mount();
  const motion = await screen.findByRole('switch', { name: '减少动画' });
  expect(motion.getAttribute('aria-checked')).toBe('true');
  await user.click(motion);
  expect(document.documentElement.dataset.calm).toBe('false');
});

test('read-only choice survives navigation and disallows simulated writes', async () => {
  history.replaceState(null, '', '#/setup');
  const backend = new SampleBackend();
  render(<BackendContext value={backend}><App/></BackendContext>);
  await userEvent.click(await screen.findByText('本地只读会话'));
  await screen.findByText('只读模式');
  await userEvent.click(screen.getByRole('link', { name: '设置' }));
  await waitFor(() => expect(location.hash).toBe('#/settings/general?project=shop-core'));
  expect(screen.getByText('只读模式')).toBeTruthy();
  expect((await backend.act({ type: 'resolve', id: 'pay', choice: 0 })).kind).toBe('refused');
});

test('the main window shares the selected appearance with limited windows after preferences load', () => {
  localStorage.setItem('theme', 'dark');
  const { rerender } = renderHook(({ value }: { value?: Theme }) => useTheme(value), { initialProps: { value: undefined as Theme | undefined } });
  expect(document.documentElement.dataset.theme).toBe('dark');
  rerender({ value: 'light' });
  expect(localStorage.getItem('theme')).toBe('light');
  rerender({ value: 'system' });
  expect(localStorage.getItem('theme')).toBe('system');
});

test('the main display choice reaches secondary windows without copying host preferences', () => {
  localStorage.setItem('appearance', JSON.stringify({ startup: false, queue: true }));
  const profile = { size: 125, reduceMotion: true, project: '/private', model: 'private' };
  const main = renderHook(() => usePreferences(profile));
  expect(JSON.parse(localStorage.getItem('appearance')!)).toEqual({
    size: 'extra', calm: true, startup: false, queue: true, modifiedEnter: false,
  });
  main.unmount();
  const panel = renderHook(() => usePreferences());
  expect(panel.result.current).toMatchObject({ size: 'extra', calm: true, startup: false });
  expect(document.documentElement.dataset).toMatchObject({ size: 'extra', calm: 'true' });
});

test('startup preferences survive unreadable storage and a rejected write', () => {
  expect(readPreferences('{')).toMatchObject({ size: 'normal', calm: false, startup: true });
  expect(readPreferences('null')).toMatchObject({ size: 'normal', calm: false, startup: true });
  const { result } = renderHook(() => useStartupAnimation());
  const denied = vi.spyOn(Storage.prototype, 'setItem').mockImplementation(() => { throw new Error('quota'); });
  try { expect(result.current.change(false)).toBe(false); }
  finally { denied.mockRestore(); }
  expect(result.current.startup).toBe(true);
});
