import { act, cleanup, render, screen } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { afterEach, expect, test, vi } from 'vitest';
import { BackendContext } from '../../backend/context';
import { SampleBackend } from '../../backend/mock/sample';
import { setLanguage } from '../../i18n';
import { Settings } from './Settings';

afterEach(() => { cleanup(); vi.unstubAllGlobals(); setLanguage('system'); });

function setup(tab: string) {
  if (tab === 'appearance') vi.stubGlobal('matchMedia', () => Object.assign(new EventTarget(), { matches: false }));
  const backend = new SampleBackend();
  render(<BackendContext value={backend}><Settings tab={tab} errorCard={<p>数据异常</p>}/></BackendContext>);
  const read = async () => (await backend.load('settings', {})).data;
  return { read, user: userEvent.setup(), backend };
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

test('switching language keeps the model selection, validation, cursor and edited address', async () => {
  const { user, read } = setup('model');
  (await screen.findByRole('radio', { checked: true })).focus();
  await user.keyboard('{ArrowDown}');
  await user.click(screen.getByRole('button', { name: '填一个地址' }));
  const address = screen.getByRole('textbox', { name: '本机地址' }) as HTMLInputElement;
  await user.clear(address);
  await user.keyboard('示例.host:65536{Enter}');
  expect(screen.getByRole('status').textContent).toContain('请输入');
  address.setSelectionRange(3, 7);
  act(() => { setLanguage('en'); });
  expect(screen.getByRole('textbox', { name: 'Local address' })).toBe(address);
  expect(document.activeElement).toBe(address);
  expect([address.value, address.selectionStart, address.selectionEnd]).toEqual(['示例.host:65536', 3, 7]);
  expect(screen.getByRole('status').textContent).toContain('Enter 127.0.0.1');
  expect(screen.getByText('Using local-coder-14b')).toBeTruthy();
  expect(screen.getByText('16,384 tokens')).toBeTruthy();
  expect(screen.getByText('Passed 5 of 10 tasks')).toBeTruthy();
  await user.clear(address);
  await user.keyboard('{Enter}');
  expect(address.getAttribute('aria-invalid')).toBe('true');
  expect(screen.getByRole('status').textContent).toContain('Enter 127.0.0.1');
  await user.keyboard('127.0.0.1:4567{Enter}');
  expect((await read()).models[1]?.address).toBe('127.0.0.1:4567');
  expect(await screen.findByText('Sample address saved. No connection was made.')).toBeTruthy();
  await user.click(screen.getByRole('button', { name: /Retest/ }));
  expect(await screen.findByText('Sample results updated. No model was called.')).toBeTruthy();
  act(() => { setLanguage('zh-CN'); });
  expect(screen.getByText('示例评测已更新，没有实际调用模型。')).toBeTruthy();
});

test.each([
  ['project', 'Verify existing tests', '核对原有测试'],
  ['learning', 'Review new memories first', '新记忆先让我看'],
  ['appearance', 'Notify me when a decision is needed', '等我决定时提醒'],
  ['data', 'Notify me about new versions', '有新版本时提醒'],
])('%s updates the label and feedback in place without resetting the preference', async (tab, english, chinese) => {
  setLanguage('en');
  const { user } = setup(tab);
  const toggle = await screen.findByRole('switch', { name: english });
  toggle.focus();
  await user.keyboard(' ');
  const checked = toggle.getAttribute('aria-checked');
  expect(screen.getByRole('status').textContent).toContain(english);
  act(() => { setLanguage('zh-CN'); });
  expect(screen.getByRole('switch', { name: chinese })).toBe(toggle);
  expect(document.activeElement).toBe(toggle);
  expect(toggle.getAttribute('aria-checked')).toBe(checked);
  expect(screen.getByRole('status').textContent).toContain(chinese);
});

test('an unavailable settings action shows localized feedback and keeps the saved preference', async () => {
  setLanguage('en');
  const { user, backend, read } = setup('project');
  const toggle = await screen.findByRole('switch', { name: 'Verify existing tests' });
  vi.spyOn(backend, 'act').mockRejectedValueOnce(new Error('sample failure'));
  await user.click(toggle);
  expect(screen.getByRole('status').textContent).toBe('Settings could not be saved. Try again.');
  expect((await read()).preferences.checkTests).toBe(true);
});
