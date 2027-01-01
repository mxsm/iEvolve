import { act, cleanup, render, screen, within } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { afterEach, beforeEach, expect, test, vi } from 'vitest';
import { BackendContext } from '../backend/context';
import { SampleBackend } from '../backend/mock/sample';
import { setLanguage } from '../i18n';
import { App } from './App';
import { parse } from './routes';

const scheme = Object.assign(new EventTarget(), { matches: true });
beforeEach(() => {
  scheme.matches = true;
  vi.stubGlobal('matchMedia', () => scheme);
});
afterEach(() => {
  cleanup();
  setLanguage('system');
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
  expect(screen.queryByRole('button', { name: '切换主题' })).toBeNull();
  await userEvent.click(screen.getByRole('link', { name: '设置' }));
  await userEvent.click(await screen.findByRole('link', { name: '外观和通知' }));
  await userEvent.click(await screen.findByRole('button', { name: '深色', pressed: false }));
  cleanup();
  open();
  await screen.findByText('继续上次的工作');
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
  expect(screen.getAllByText('订单消息加上优惠明细')).toHaveLength(2);
});

test('translates navigation without losing the active search or resetting its query', async () => {
  open();
  const user = userEvent.setup();
  await screen.findByText('升级 tokio 到新版本');
  await user.click(screen.getByRole('button', { name: /更多/ }));
  await user.keyboard('{Control>}k{/Control}tokio');
  const search = screen.getByRole('combobox', { name: '关键词' });
  expect(document.activeElement).toBe(search);
  act(() => setLanguage('en'));
  expect(screen.getByRole('combobox', { name: 'Keywords' })).toBe(search);
  expect(document.activeElement).toBe(search);
  expect(screen.getByDisplayValue('tokio')).toBe(search);
  expect(await screen.findByRole('option', { name: /Upgrade tokio/, selected: true })).toBeTruthy();
  expect(screen.getByRole('link', { name: /Monitor.*2 tasks need your decision/ })).toBeTruthy();
  expect(screen.getByRole('button', { name: 'Minimize' })).toBeTruthy();
  expect(screen.getByText('Sample data')).toBeTruthy();
  await user.keyboard('{Escape}');
  expect(screen.getByRole('link', { name: 'New session in shop-core' })).toBeTruthy();
  expect(screen.queryByRole('button', { name: 'Change theme' })).toBeNull();
  await user.keyboard('{Control>},{/Control}');
  const shortcut = await screen.findByRole('link', { name: 'Keyboard shortcuts' });
  await user.click(shortcut);
  await screen.findByRole('heading', { name: 'Keyboard shortcuts' });
  expect(screen.getByText('Esc')).toBeTruthy();
  act(() => setLanguage('zh-CN'));
  expect(screen.getByRole('link', { name: '键盘快捷键', current: 'page' })).toBe(shortcut);
  expect(document.activeElement).toBe(shortcut);
});

test('translates route titles while preserving the path, scene, project and active link', async () => {
  const path = '#/monitor/compare?scene=example&project=shop-core';
  open(path);
  const link = await screen.findByRole('link', { name: '执行器对比', current: 'page' });
  expect(parse(path).title).toBe('执行器对比');
  act(() => setLanguage('en'));
  expect(location.hash).toBe(path);
  expect(parse(path)).toEqual({
    section: 'monitor', path: '/monitor/compare', title: 'Compare results', scene: 'example', project: 'shop-core',
  });
  expect(screen.getByRole('link', { name: 'Compare results', current: 'page' })).toBe(link);
  expect(document.querySelector('.crumbs [aria-current]')?.textContent).toBe('Compare results');
});

test('moves the current session link and translates its status when the toolbar mounts', async () => {
  open();
  const user = userEvent.setup();
  await screen.findByText('继续上次的工作');
  const order = within(document.querySelector<HTMLElement>('.sidebar')!).getByRole('link', { name: /订单消息加上优惠明细/ });
  const tokio = screen.getByRole('link', { name: /升级 tokio/ });
  await user.click(order);
  await screen.findByRole('button', { name: '会话面板' });
  expect(order.getAttribute('aria-current')).toBe('page');
  await user.click(tokio);
  expect(await screen.findByRole('link', { name: /升级 tokio/, current: 'page' })).toBe(tokio);
  expect(order.hasAttribute('aria-current')).toBe(false);
  act(() => setLanguage('en'));
  expect(await screen.findByRole('link', { name: /Waiting for you/, current: 'page' })).toBe(tokio);
});

test('preserves sidebar collapse through search and keeps the conversation draft when switching panels', async () => {
  open('#/session/order');
  const user = userEvent.setup();
  const field = await screen.findByRole('textbox', { name: '追加消息' });
  await user.type(field, '保留草稿');
  await user.click(screen.getByRole('button', { name: '收起侧栏' }));
  await user.keyboard('{Control>}k{/Control}');
  expect(document.activeElement).toBe(screen.getByRole('combobox', { name: '关键词' }));
  await user.keyboard('{Escape}');
  expect(screen.getByRole('button', { name: '展开侧栏' })).toBeTruthy();
  await user.click(screen.getByRole('button', { name: '会话面板' }));
  expect(document.querySelector('.session-panel, .session-inspector')).toBeNull();
  await user.click(screen.getByRole('button', { name: '终端' }));
  expect(await screen.findByRole('tab', { name: '终端', selected: true })).toBeTruthy();
  await user.click(screen.getByRole('button', { name: '会话面板' }));
  await user.click(screen.getByRole('button', { name: '会话面板' }));
  expect(screen.getByRole('tab', { name: '终端', selected: true })).toBeTruthy();
  expect(screen.getByDisplayValue('保留草稿')).toBe(field);
  await user.keyboard('{Control>}n{/Control}');
  expect(location.hash).toBe('#/');
});

test('project history and the current conversation survive navigation to settings', async () => {
  open('#/session/order');
  await screen.findByRole('button', { name: '会话面板' });
  const entry = screen.getByRole('link', { name: /订单消息加上优惠明细/ });
  const task = entry.getAttribute('href');
  await userEvent.click(screen.getByRole('link', { name: '设置' }));
  const back = await screen.findByRole('link', { name: '返回工作区' });
  expect(screen.queryByRole('navigation', { name: '侧栏' })).toBeNull();
  await userEvent.keyboard('{Control>}b{/Control}');
  expect(screen.getByRole('link', { name: /订单消息加上优惠明细/ }).getAttribute('href')).toBe(task);
  await userEvent.keyboard('{Escape}');
  expect(back.getAttribute('href')).toBe('#/session/order');
  await userEvent.click(back);
  await screen.findByRole('button', { name: '会话面板' });
  expect(screen.getByRole('link', { name: /订单消息加上优惠明细/ }).getAttribute('aria-current')).toBe('page');
});
