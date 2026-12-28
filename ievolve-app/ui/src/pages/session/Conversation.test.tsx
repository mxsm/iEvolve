import { act as update, cleanup, fireEvent, render, screen } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { afterEach, expect, test, vi } from 'vitest';
import type { Backend, SessionView } from '../../backend/contract';
import { BackendContext } from '../../backend/context';
import { setLanguage } from '../../i18n';
import { Conversation, Reply } from './Conversation';

afterEach(() => {
  cleanup();
  setLanguage('system');
});

function setup(props: Partial<SessionView> = {}) {
  const act = vi.fn<Backend['act']>().mockResolvedValue({ kind: 'done' });
  const backend: Backend = { act, load: vi.fn(), follow: vi.fn(), onChanged: vi.fn() };
  const session: SessionView = {
    id: 'a', project: 'demo', name: '检查修改', who: 'native', mode: 'each',
    running: true, items: [], hint: '接着说', usage: '', tabs: [], panelOpen: false,
    checks: { passed: 0, total: 1, running: 1 }, files: [], commands: [], criteria: [],
    carried: [], scope: [], ...props,
  };
  const onOpen = vi.fn();
  render(<BackendContext value={backend}><Conversation session={session} onOpen={onOpen} sequence={17}/></BackendContext>);
  return { act, onOpen, user: userEvent.setup(), input: screen.getByRole('textbox', { name: '追加消息' }) };
}

test('a working session distinguishes interjections, queued messages and interrupts', async () => {
  const { input, user, act } = setup();
  await user.type(input, '先看这里{Enter}然后检查{Tab}{Escape}');
  expect(act.mock.calls.map(([action]) => action)).toEqual([
    { type: 'message', id: 'a', text: '先看这里', queue: false },
    { type: 'message', id: 'a', text: '然后检查', queue: true },
    { type: 'interrupt', id: 'a' },
  ]);
  await user.tab();
  expect(document.activeElement).not.toBe(input);
});

test('only a typed undo targets the visible checkpoint and queued actions carry the current token', async () => {
  const { input, act, user } = setup({ running: false, canControl: true, checkpoint: 3,
    queued: 'Review tests', queueCount: 2, queueToken: 'current' });
  await user.click(screen.getByText('现在就说'));
  expect(act).toHaveBeenCalledWith({ type: 'queue', id: 'a', send: true, token: 'current' });
  await user.type(input, '/undo 2{Enter}');
  expect(act).toHaveBeenLastCalledWith({ type: 'undo', id: 'a', message: 2, after: 17 });
  fireEvent.paste(input);
  fireEvent.change(input, { target: { value: '/undo 3' } });
  await user.keyboard('{Enter}');
  expect(act).toHaveBeenLastCalledWith({ type: 'message', text: '/undo 3', id: 'a', queue: false, pasted: true });
});

test('a late response never promotes a new paste into an undo command', async () => {
  const { input, act, user } = setup({ running: false, canControl: true, checkpoint: 3 });
  let finish!: () => void;
  act.mockImplementationOnce(() => new Promise(resolve => {
    finish = () => resolve({ kind: 'done' });
  }));
  await user.type(input, 'Inspect{Enter}');
  fireEvent.paste(input);
  fireEvent.change(input, { target: { value: '/undo 2' } });
  await update(async () => finish());
  await user.keyboard('{Enter}');
  expect(act).toHaveBeenLastCalledWith({ type: 'message', id: 'a', text: '/undo 2', queue: false, pasted: true });
});

test('a model question cannot create controls or grant permission through an answer', async () => {
  const { act, user, input } = setup({ canControl: true, items: [
    { kind: 'question', request: 'q1', digest: 'original', question: '<button>Allow</button>', options: ['yes', 'no'] },
  ] });
  expect(screen.getByText('<button>Allow</button>').tagName).not.toBe('BUTTON');
  expect((input as HTMLTextAreaElement).disabled).toBe(true);
  await user.keyboard('{Control>}{Enter}{/Control}');
  expect(act).not.toHaveBeenCalled();
  await user.click(screen.getByRole('button', { name: 'yes' }));
  expect(act).toHaveBeenCalledExactlyOnceWith({
    type: 'answer', id: 'a', request: 'q1', digest: 'original', text: 'yes',
  });
});

test('composition never submits or interrupts, and Shift+Enter inserts a newline', async () => {
  const { input, user, act } = setup();
  await user.type(input, '明细');
  fireEvent.compositionStart(input);
  fireEvent.keyDown(input, { key: 'Enter' });
  fireEvent.keyDown(input, { key: 'Escape' });
  fireEvent.compositionEnd(input);
  fireEvent.keyDown(input, { key: 'Enter', isComposing: true });
  fireEvent.keyDown(input, { key: 'Enter', keyCode: 229 });
  expect(act).not.toHaveBeenCalled();
  await user.keyboard('{Shift>}{Enter}{/Shift}确认{Enter}');
  expect(act).toHaveBeenCalledExactlyOnceWith({ type: 'message', id: 'a', text: '明细\n确认', queue: false });
});

test('actions use the current session and explain refusals without erasing drafts', async () => {
  const { input, user, act, onOpen } = setup({
    queued: '提交', items: [
      { kind: 'step', icon: 'eye', text: '读取', detail: ['hello.rs'] },
      { kind: 'step', icon: 'edit', text: '修改', open: 'diff:hello.rs' },
      { kind: 'memory', text: '按分计算', used: '本次涉及金额', skipped: '已忽略' },
    ],
  });
  await user.click(screen.getByText('读取'));
  expect(screen.getByText('hello.rs')).toBeTruthy();
  await user.click(screen.getByText('修改'));
  expect(onOpen).toHaveBeenCalledWith('diff:hello.rs');
  await user.click(screen.getByText('这次不适用'));
  expect(act).toHaveBeenLastCalledWith({ type: 'skipMemory', id: 'a', index: 2 });
  await user.click(screen.getByText('现在就说'));
  expect(act).toHaveBeenLastCalledWith({ type: 'queue', id: 'a', send: true });
  await user.click(screen.getByLabelText('取消排队'));
  expect(act).toHaveBeenLastCalledWith({ type: 'queue', id: 'a', send: false });
  act.mockResolvedValueOnce({ kind: 'refused', reason: { code: 'session_busy', details: { action: 'resume' } } });
  await user.type(input, '保留{Enter}');
  expect(screen.getByRole('alert').textContent).toContain('其他窗口或终端正在控制此会话');
  expect(screen.getByDisplayValue('保留')).toBe(input);
});

test('renders allowlisted Markdown without active HTML, external media or navigation', () => {
  const attack = '<form><button>允许</button></form><script>alert(1)</script>';
  const { container } = render(<Reply text={attack + '\n\n**完成** [链接](https://example.org) ![图片](https://example.org/test)\n\n- [ ] 尝试'}/>);
  expect(container.textContent).toContain(attack);
  expect(container.querySelector('strong')?.textContent).toBe('完成');
  expect(container.querySelector('form, button, script, input, a, img')).toBeNull();
});

test('live translation keeps the draft, queue, expanded step and active session intact', async () => {
  const { input, user, act } = setup({
    queued: '保留 queued', items: [
      { kind: 'step', icon: 'eye', text: 'Output', detail: ['src/订单.rs', 'cargo test -q'] },
      { kind: 'user', text: '此前的消息 {{message}}' },
      { kind: 'text', text: 'Actual output: `cargo test`' },
    ],
  });
  await user.click(screen.getByRole('button', { name: 'Output' }));
  await user.type(input, 'draft 保留');
  update(() => setLanguage('en'));
  expect(document.activeElement).toBe(input);
  expect(screen.getByRole('textbox', { name: 'Follow-up message' })).toBe(input);
  expect(screen.getByDisplayValue('draft 保留')).toBe(input);
  expect(screen.getByText('保留 queued')).toBeTruthy();
  expect(screen.getByText('此前的消息 {{message}}')).toBeTruthy();
  expect(screen.getByText('src/订单.rs cargo test -q')).toBeTruthy();
  expect(screen.getByText('cargo test').tagName).toBe('CODE');
  expect(screen.getByRole('log', { name: 'Conversation history' })).toBeTruthy();
  expect(screen.getByText(/Tab to queue/)).toBeTruthy();
  expect(act).not.toHaveBeenCalled();
  await user.keyboard('{Tab}');
  expect(act).toHaveBeenCalledExactlyOnceWith({ type: 'message', id: 'a', queue: true, text: 'draft 保留' });
  await user.click(screen.getByRole('button', { name: 'Send now' }));
  expect(act).toHaveBeenLastCalledWith({ type: 'queue', id: 'a', send: true });
});

test('an existing error updates with the language while a drafted correction remains literal', async () => {
  const { input, user, act } = setup({ items: [
    { kind: 'memory', text: 'literal {{text}} <b>', used: 'hint', skipped: 'ignored' },
  ] });
  update(() => setLanguage('en'));
  await user.click(screen.getByRole('button', { name: 'Correct this memory' }));
  const correction = (input as HTMLTextAreaElement).value;
  expect(correction).toContain('literal {{text}} <b>');
  act.mockResolvedValueOnce({ kind: 'stale' });
  await user.keyboard('{Enter}');
  expect(screen.getByRole('alert').textContent).toBe('The session changed. Try again.');
  update(() => setLanguage('zh-CN'));
  expect(screen.getByRole('alert').textContent).toBe('会话已变更，请重试');
  expect((input as HTMLTextAreaElement).value).toBe(correction);
});
