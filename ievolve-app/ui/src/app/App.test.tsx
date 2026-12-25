import { act, cleanup, render, screen } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { afterEach, beforeEach, expect, test, vi } from 'vitest';
import { BackendContext } from '../backend/context';
import { SampleBackend } from '../backend/mock/sample';
import { App } from './App';
import { parse } from './routes';

const scheme = Object.assign(new EventTarget(), { matches: true });
beforeEach(() => {
  scheme.matches = true;
  vi.stubGlobal('matchMedia', () => scheme);
});
afterEach(() => {
  cleanup();
  localStorage.clear();
  history.replaceState(null, '', '/');
  vi.unstubAllGlobals();
  vi.useRealTimers();
});

function open(path = '#/') {
  history.replaceState(null, '', path);
  render(<BackendContext value={new SampleBackend()}><App/></BackendContext>);
}

test('tracks the system until an explicit preference is saved, including across remounts', async () => {
  open();
  await screen.findByText('示例数据');
  expect(document.documentElement.dataset.theme).toBe('dark');
  scheme.matches = false;
  act(() => { scheme.dispatchEvent(new Event('change')); });
  expect(document.documentElement.dataset.theme).toBe('light');
  await userEvent.click(screen.getByRole('button', { name: '切换主题' }));
  await userEvent.keyboard('{ArrowDown}{Enter}');
  cleanup();
  open();
  await screen.findByText('订单消息加上优惠明细');
  expect(document.documentElement.dataset.theme).toBe('dark');
  expect(localStorage.getItem('theme')).toBe('dark');
});

test('direct URLs support failed and empty loads and production excludes the catalogue', async () => {
  open('#/monitor?scene=failed');
  await screen.findByText(/加载失败/);
  await userEvent.click(screen.getByRole('button', { name: '重试' }));
  await screen.findByText('示例数据');
  await screen.findByRole('link', { name: '总览' });
  await screen.findByRole('heading', { name: /件等你决定/ });
  cleanup();
  open('#/?scene=empty');
  await screen.findByText('还没有项目');
  expect(parse('#/dev/states', false).path).toBe('/');
  expect(parse('#/dev/states', true).path).toBe('/dev/states');
  expect(parse('#/session/__proto__/extra').path).toBe('/');
});

test('slow load resolves from a URL', async () => {
  vi.useFakeTimers();
  open('#/?scene=slow');
  expect(screen.getByText('正在加载…')).toBeTruthy();
  await act(() => vi.advanceTimersByTimeAsync(1800));
  expect(screen.getByText('订单消息加上优惠明细')).toBeTruthy();
});
