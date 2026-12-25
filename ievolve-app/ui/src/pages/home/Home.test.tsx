import { cleanup, fireEvent, render, screen, waitFor } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { afterEach, expect, test, vi } from 'vitest';
import { BackendContext } from '../../backend/context';
import { SampleBackend } from '../../backend/mock/sample';
import { Home } from './Home';

afterEach(() => {
  cleanup();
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
  act.mockResolvedValue({ kind: 'refused', reason: '不能在此项目开始任务' });
  await user.click(screen.getByRole('button', { name: '审查改动' }));
  await user.click(screen.getByRole('button', { name: '发送任务' }));
  await screen.findByText('不能在此项目开始任务');
  expect((input as HTMLTextAreaElement).value).toContain('审查');
  expect(location.hash).toBe('');
});
