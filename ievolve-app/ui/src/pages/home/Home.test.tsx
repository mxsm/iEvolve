import { act as renderChange, cleanup, fireEvent, render, screen, waitFor } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { afterEach, expect, test, vi } from 'vitest';
import { BackendContext } from '../../backend/context';
import { SampleBackend } from '../../backend/mock/sample';
import { setLanguage } from '../../i18n';
import { Home } from './Home';

afterEach(() => {
  cleanup();
  setLanguage('system');
  history.replaceState(null, '', '/');
});

function setup(scene?: string) {
  const backend = new SampleBackend();
  const act = vi.spyOn(backend, 'act');
  render(<BackendContext value={backend}>
    <Home project="shop-core" projects={[{ name: 'shop-core', sessions: [] }]} scene={scene}/>
  </BackendContext>);
  return { act, input: screen.getByRole('textbox', { name: '任务描述' }), user: userEvent.setup() };
}

test('preflight exposes criteria and memories before the task starts', async () => {
  const { input, act } = setup('confirm');
  await screen.findByText('2.3 版客户端还能读');
  expect(screen.getByText('对外消息加字段，2.3 也要能读')).toBeTruthy();
  expect((input as HTMLTextAreaElement).value).toContain('discount_lines');
  expect(act).not.toHaveBeenCalled();
});

test('composition, legacy IME key codes and Shift+Enter cannot send a task', async () => {
  const { input, act, user } = setup();
  await user.type(input, '检查订单');
  fireEvent.compositionStart(input);
  fireEvent.keyDown(input, { key: 'Enter' });
  fireEvent.compositionEnd(input);
  fireEvent.keyDown(input, { key: 'Enter', isComposing: true });
  fireEvent.keyDown(input, { key: 'Enter', keyCode: 229 });
  await user.keyboard('{Shift>}{Enter}{/Shift}');
  expect(act).not.toHaveBeenCalled();
  act.mockResolvedValue({ kind: 'done', session: 'new-session' });
  await user.keyboard('{Enter}');
  expect(act).toHaveBeenCalledExactlyOnceWith({
    type: 'start', text: '检查订单', project: 'shop-core', who: 'native', mode: 'auto',
  });
  await waitFor(() => expect(location.hash).toBe('#/session/new-session'));
});

test('a rejected task keeps the draft and shows the refusal', async () => {
  const { input, act, user } = setup();
  const provider = '<em>openai</em> {{action}}';
  act.mockResolvedValue({
    kind: 'refused', reason: { code: 'project_consent_required', details: { provider, action: 'run', lng: 'en' } },
  });
  await user.click(screen.getByRole('button', { name: '审查改动' }));
  await user.click(screen.getByRole('button', { name: '发送任务' }));
  const alert = await screen.findByRole('alert');
  expect(alert.textContent).toContain('授权');
  expect(alert.textContent).toContain(provider);
  expect(alert.querySelector('em')).toBeNull();
  renderChange(() => setLanguage('en'));
  expect(alert.textContent).toContain('permission');
  expect(alert.textContent).toContain(provider);
  expect(act).toHaveBeenCalledOnce();
  expect((input as HTMLTextAreaElement).value).toContain('审查');
  expect(location.hash).toBe('');
});

test('the language changes around a draft without rewriting it or resetting permissions', async () => {
  const { input, user, act } = setup();
  await user.click(screen.getByRole('button', { name: /授权方式/ }));
  await user.click(screen.getByRole('menuitemradio', { name: '每次都问' }));
  const original = '只读：review src/file.rs <form>';
  await user.type(input, original);
  renderChange(() => setLanguage('en'));
  expect(screen.getByRole('textbox', { name: 'Task description' })).toBe(input);
  expect(document.activeElement).toBe(input);
  expect((input as HTMLTextAreaElement).value).toBe(original);
  expect(screen.getByRole('button', { name: 'Permissions, Ask every time' })).toBeTruthy();
  await screen.findByRole('heading', { name: 'Acceptance criteria' });
  act.mockResolvedValue({ kind: 'stale' });
  await user.keyboard('{Enter}');
  await screen.findByText('The task has changed. Review it again.');
  expect(act).toHaveBeenCalledWith(expect.objectContaining({ text: original, mode: 'each' }));
  renderChange(() => setLanguage('zh-CN'));
  expect(screen.getByRole('alert').textContent).toContain('任务已变化，请重新确认。');
  expect((input as HTMLTextAreaElement).value).toBe(original);
});

test('English shortcuts insert editable English prompts', async () => {
  const { input, user } = setup();
  renderChange(() => setLanguage('en'));
  await user.click(screen.getByRole('button', { name: 'Review changes' }));
  expect((input as HTMLTextAreaElement).value).toContain('compatibility issues');
  expect(document.activeElement).toBe(input);
});
