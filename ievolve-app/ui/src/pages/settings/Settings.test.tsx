import { cleanup, render, screen } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { afterEach, expect, test, vi } from 'vitest';
import { BackendContext } from '../../backend/context';
import { SampleBackend } from '../../backend/mock/sample';
import { Settings } from './Settings';

afterEach(() => { cleanup(); vi.unstubAllGlobals(); });

function setup(tab: string) {
  const backend = new SampleBackend();
  render(<BackendContext value={backend}><Settings tab={tab} errorCard={<p>数据异常</p>}/></BackendContext>);
  const read = async () => (await backend.load('settings', {})).data;
  return { read, user: userEvent.setup() };
}

test('changing the sample model updates its profile, results and retest status', async () => {
  const { user, read } = setup('model');
  await screen.findByText('10 个小任务，做成了 7 个');
  screen.getByRole('radio', { checked: true }).focus();
  await user.keyboard('{ArrowDown}');
  expect((await read()).current).toBe('local-coder-14b');
  expect(screen.getByText('16,384 token')).toBeTruthy();
  expect(screen.getByText('10 个小任务，做成了 5 个')).toBeTruthy();
  await user.click(screen.getByRole('button', { name: /重测/ }));
  expect(await screen.findByText('刚刚重测（示例）')).toBeTruthy();
});

test('address changes are simulated, limited to local ports, and discarded on restart', async () => {
  const { user, read } = setup('model');
  const fetch = vi.fn();
  vi.stubGlobal('fetch', fetch);
  await user.click(await screen.findByRole('button', { name: '填一个地址' }));
  const input = screen.getByLabelText('本机地址');
  for (const value of ['remote.example:1234', '127.0.0.1:65536']) {
    await user.clear(input);
    await user.type(input, value + '{Enter}');
    expect((await read()).models[0]?.address).toBe('127.0.0.1:1234');
    expect(screen.getByRole('status').textContent).toContain('请输入');
  }
  await user.clear(input);
  await user.type(input, '127.0.0.1:5678{Enter}');
  expect((await read()).models[0]?.address).toBe('127.0.0.1:5678');
  expect(fetch).not.toHaveBeenCalled();
  expect((await new SampleBackend().load('settings', {})).data.models[0]?.address).toBe('127.0.0.1:1234');
});

test.each([
  ['general', '显示快捷键提示'], ['project', '核对原有测试'], ['learning', '新记忆先让我看'], ['data', '有新版本时提醒'],
])('%s preferences keep a visible result', async (tab, name) => {
  const { user } = setup(tab);
  const toggle = await screen.findByRole('switch', { name });
  const before = toggle.getAttribute('aria-checked');
  await user.click(toggle);
  expect(toggle.getAttribute('aria-checked')).not.toBe(before);
  expect(screen.getByRole('status').textContent).toContain(name);
  expect(Boolean(screen.queryByText('数据异常'))).toBe(tab === 'data');
});
