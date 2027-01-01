import { act as update, cleanup, fireEvent, render, screen } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { afterEach, expect, test, vi } from 'vitest';
import type { Backend, SessionView } from '../../backend/contract';
import { BackendContext } from '../../backend/context';
import { setLanguage } from '../../i18n';
import { cloudProfile, connections, status } from '../native/fixtures';
import { Conversation, Reply } from './Conversation';

afterEach(() => {
  cleanup();
  setLanguage('system');
});

function setup(props: Partial<SessionView> = {}) {
  const act = vi.fn<Backend['act']>().mockResolvedValue({ kind: 'done' });
  const load = vi.fn();
  const backend: Backend = { act, load, follow: vi.fn(), onChanged: () => vi.fn() };
  const session: SessionView = {
    id: 'a', project: 'demo', name: '检查修改', who: 'native', mode: 'each',
    running: true, items: [], hint: '接着说', usage: '', tabs: [], panelOpen: false,
    checks: { passed: 0, total: 1, running: 1 }, files: [], commands: [], criteria: [],
    carried: [], scope: [], ...props,
  };
  const onOpen = vi.fn();
  const view = (sequence: number) => <BackendContext value={backend}>
    <Conversation session={session} onOpen={onOpen} sequence={sequence}/>
  </BackendContext>;
  const { rerender } = render(view(17));
  return { act, load, onOpen, user: userEvent.setup(), input: screen.getByRole('textbox', { name: '追加消息' }),
    advance: () => rerender(view(18)) };
}

const idle = { running: false, canControl: true, previewProject: 'opaque',
  modelChoice: { model: 'gpt-6.1-terra', effort: 'none' } };
const profiles = [cloudProfile('gpt-6.1-terra'), { ...cloudProfile('gpt-6.3-astra'), efforts: ['low', 'medium', 'max'] },
  cloudProfile('deepseek-flash', 'deepseek')];

test('a follow-up uses the selected model and supported effort with the displayed sequence', async () => {
  const { act, load, input, user } = setup(idle);
  load.mockResolvedValue({ seq: 0, data: connections('opaque', profiles) });
  await user.type(input, 'continue');
  const button = screen.getByRole('button', { name: '模型与推理强度 · GPT-6.1 Terra 关闭' });
  expect(load).not.toHaveBeenCalled();
  await user.click(button);
  expect(load).toHaveBeenCalledExactlyOnceWith('nativeConnections', { project: 'opaque' });
  expect(document.activeElement).toBe(await screen.findByRole('slider'));
  await user.click(screen.getByRole('button', { name: /选择模型/ }));
  expect(screen.getAllByRole('radio')).toHaveLength(2);
  expect(screen.queryByText('DeepSeek Flash')).toBeNull();
  await user.keyboard('{ArrowDown}{Enter}');
  expect(screen.getByRole('slider').getAttribute('aria-valuetext')).toBe('中等');
  fireEvent.change(screen.getByRole('slider'), { target: { value: '2' } });
  await user.keyboard('{Escape}');
  expect(document.activeElement).toBe(button);
  expect(button.textContent).toContain('GPT-6.3 Astra 最高');
  expect(act).not.toHaveBeenCalled();
  act.mockResolvedValueOnce({ kind: 'stale' });
  await user.click(input);
  await user.keyboard('{Enter}');
  expect((input as HTMLTextAreaElement).value).toBe('continue');
  expect(screen.getByRole('alert').textContent).toContain('会话已变更');
  await user.keyboard('{Enter}');
  const message = { type: 'message', id: 'a', text: 'continue', queue: false, after: 17,
    modelChoice: { model: 'gpt-6.3-astra', effort: 'max' } };
  expect(act.mock.calls).toEqual([[message], [message]]);
});

test('restore and a newer snapshot both discard a draft effort without changing the message', async () => {
  const { act, load, input, user, advance } = setup(idle);
  load.mockResolvedValue({ seq: 0, data: connections('opaque', profiles) });
  const button = screen.getByRole('button', { name: /模型与推理强度/ });
  await user.type(input, 'hello');
  await user.click(button);
  await user.click(await screen.findByRole('button', { name: '设为最高推理强度' }));
  expect(button.textContent).toContain('最高');
  await user.click(screen.getByRole('button', { name: /恢复当前会话/ }));
  expect(button.textContent).toContain('关闭');
  fireEvent.change(screen.getByRole('slider'), { target: { value: '2' } });
  expect(button.textContent).toContain('中等');
  await user.click(input);
  expect(screen.queryByRole('slider')).toBeNull();
  advance();
  expect(button.textContent).toContain('关闭');
  await user.keyboard('{Enter}');
  expect(act).toHaveBeenCalledExactlyOnceWith({ type: 'message', id: 'a', text: 'hello', queue: false });
});

test('live and queued tasks show the saved selection without opening the catalog', async () => {
  for (const state of [{ running: true }, { queueCount: 1, queued: 'later' }]) {
    const { user, load } = setup({ ...idle, ...state });
    const button = screen.getByRole('button', { name: /GPT-6.1 Terra/ });
    expect(button.hasAttribute('disabled')).toBe(true);
    await user.click(button);
    expect(load).not.toHaveBeenCalled();
    cleanup();
  }
  setup({ ...idle, who: 'codex' });
  expect(screen.queryByRole('button', { name: /模型与推理强度/ })).toBeNull();
});

test('a revoked grant never offers another provider in a conversation', async () => {
  const { user, load } = setup(idle);
  load.mockResolvedValue({ seq: 0, data: connections('opaque', profiles, [status('openai', false), status('deepseek')]) });
  await user.click(screen.getByRole('button', { name: /GPT-6.1 Terra/ }));
  expect(await screen.findByText('当前会话没有可切换的模型')).toBeTruthy();
  expect(screen.queryByRole('slider')).toBeNull();
  expect(screen.queryByRole('radio')).toBeNull();
});

test('an incompatible image restores the saved model and leaves the draft editable', async () => {
  const { act, load, user, input } = setup({ ...idle, modelChoice: { model: 'deepseek-flash', effort: 'high' } });
  const pro = { ...cloudProfile('deepseek-v4-pro', 'deepseek'), images: false };
  load.mockResolvedValue({ seq: 0, data: connections('opaque', [...profiles, pro]) });
  act.mockResolvedValueOnce({ kind: 'refused', reason: { code: 'images_unsupported', details: {} } });
  await user.type(input, 'check @photo.png');
  const button = screen.getByRole('button', { name: /DeepSeek Flash/ });
  await user.click(button);
  await user.click(await screen.findByRole('button', { name: /选择模型/ }));
  await user.click(screen.getByRole('radio', { name: 'DeepSeek V4 Pro' }));
  expect(button.textContent).toContain('DeepSeek V4 Pro');
  await user.click(input);
  await user.keyboard('{Enter}');
  expect(screen.getByRole('alert').textContent).toContain('请选择支持图片的模型');
  expect(button.textContent).toContain('DeepSeek Flash');
  expect((input as HTMLTextAreaElement).value).toBe('check @photo.png');
});

test('worker updates stay advisory and keep exact token totals when switching languages', () => {
  const { act } = setup({ who: 'dsh', items: [
    { kind: 'progress', seq: 1, step: { action: 'read', value: 1 } },
    { kind: 'progress', seq: 2, step: { action: 'hookWarning' } },
    { kind: 'progress', seq: 3, step: { action: 'usage', value: '9007199254740993' } },
    { kind: 'text', text: '<button>Review</button>' },
    { kind: 'progress', seq: 4, step: { action: 'completed', value: 1 } },
    { kind: 'progress', seq: 5, step: { action: 'checkFailed' } },
  ] });
  expect(screen.getByText('工具 1 · 读取')).toBeTruthy();
  expect(screen.getByText('个人钩子发出警告')).toBeTruthy();
  expect(screen.getByText('宿主检查失败')).toBeTruthy();
  expect(screen.queryByRole('button', { name: 'Review' })).toBeNull();
  update(() => setLanguage('en'));
  expect(screen.getByText('Tool 1 · Completed')).toBeTruthy();
  expect(screen.getByText('Reported token usage · 9007199254740993')).toBeTruthy();
  expect(screen.getByText('Host check failed')).toBeTruthy();
  expect(screen.getByText('<button>Review</button>')).toBeTruthy();
  expect(act).not.toHaveBeenCalled();
});

test('a working session distinguishes interjections, queued messages and interrupts', async () => {
  const { input, user, act } = setup();
  await user.type(input, '先看这里{Enter}然后检查{Tab}{Escape}');
  expect(act).toHaveBeenCalledTimes(2);
  await user.click(screen.getByRole('button', { name:'停止任务' }));
  expect(act.mock.calls.map(([action]) => action)).toEqual([
    { type: 'message', id: 'a', text: '先看这里', queue: false },
    { type: 'message', id: 'a', text: '然后检查', queue: true },
    { type: 'interrupt', id: 'a' },
  ]);
  await user.tab();
  expect(document.activeElement).not.toBe(input);
});

test('pause and resume target the current native run and leave drafts alone', async () => {
  const running = setup({ runControl: { phase: 'running', token: '11' }, queued: 'later' });
  await running.user.type(running.input, 'my draft');
  await running.user.click(screen.getByRole('button', { name: '暂停任务' }));
  expect(running.act).toHaveBeenCalledExactlyOnceWith({ type: 'pauseRun', id: 'a', token: '11' });
  expect((running.input as HTMLTextAreaElement).value).toBe('my draft');
  expect(screen.getByText('later')).toBeTruthy();
  cleanup();
  setup({ runControl: { phase: 'requested' } });
  expect(screen.queryByRole('button', { name: /暂停任务|继续任务/ })).toBeNull();
  expect(screen.getByText(/正在暂停/)).toBeTruthy();
  cleanup();
  const paused = setup({ runControl: { phase: 'paused', token: '12' } });
  await paused.user.click(screen.getByRole('button', { name: '继续任务' }));
  expect(paused.act).toHaveBeenCalledExactlyOnceWith({ type: 'resumeRun', id: 'a', token: '12' });
  cleanup();
  setup({ who: 'pi', runControl: { phase: 'running', token: '11' } });
  expect(screen.queryByRole('button', { name: /暂停任务|继续任务/ })).toBeNull();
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

function nativeCall(text: string, open?: string) {
  return { kind: 'step', icon: 'eye', text, open } as const;
}

test('an execution phase opens from the keyboard with the original order and terminal links', async () => {
  const calls = [nativeCall('shell', 'term'), nativeCall('shell', 'term'),
    ...Array.from({ length: 5 }, () => nativeCall('search')),
    ...Array.from({ length: 10 }, () => nativeCall('search_scope')),
    nativeCall('read'), nativeCall('read_range'), nativeCall('read')];
  const { user, act, onOpen } = setup({ running: false, items: [
    { kind: 'user', text: '检查文件' }, ...calls, { kind: 'text', text: '检查结果' },
  ] });
  const summary = screen.getByRole('button', { name: /2 条命令.*15 次搜索.*3 次读取/, expanded: false });
  expect(screen.queryByText('search_scope')).toBeNull();
  expect(screen.getByText('检查结果')).toBeTruthy();
  summary.focus();
  await user.keyboard('{Enter}');
  update(() => setLanguage('en'));
  expect(screen.getByRole('button', { name: /2 commands.*15 searches.*3 reads/, expanded: true })).toBe(summary);
  const steps = screen.getByRole('log').querySelectorAll('.chat-step');
  expect(Array.from(steps, step => step.textContent)).toEqual(calls.map(call => call.text));
  await user.click(screen.getAllByRole('button', { name: 'shell' })[1]!);
  expect(onOpen).toHaveBeenCalledExactlyOnceWith('term');
  expect(act).not.toHaveBeenCalled();
});

test('each phase opens independently and keeps failures, rich steps and approvals visible', async () => {
  const { user, onOpen, act } = setup({ items: [
    nativeCall('process', 'term'), nativeCall('run_check', 'term'),
    { kind: 'step', icon: 'bad', text: '检查失败' },
    nativeCall('search'), nativeCall('search_scope'),
    { kind: 'text', text: '准备修改' },
    nativeCall('edit', 'diff'), nativeCall('write', 'diff'),
    { ...nativeCall('read'), detail: ['<button>literal</button>'] },
    nativeCall('shell', 'term'),
    { kind: 'approval', request: { id: 'r', session: 'a', digest: 'original', who: 'iEvolve',
      task: '修改', title: '访问请求', short: '确认', facts: [], claim: '' } },
  ] });
  expect(screen.getByText('检查失败')).toBeTruthy();
  expect(screen.getByText('准备修改')).toBeTruthy();
  expect(screen.getByRole('heading', { name: /访问请求/ })).toBeTruthy();
  expect(screen.getByRole('button', { name: 'shell' })).toBeTruthy();
  await user.click(screen.getByRole('button', { name: /2 条命令/ }));
  await user.click(screen.getByRole('button', { name: 'read' }));
  expect(screen.getByText('<button>literal</button>')).toBeTruthy();
  expect(screen.queryByRole('button', { name: 'literal' })).toBeNull();
  expect(screen.getByRole('button', { name: /2 次搜索/, expanded: false })).toBeTruthy();
  await user.click(screen.getByRole('button', { name: /2 次编辑/ }));
  await user.click(screen.getByRole('button', { name: 'write' }));
  expect(onOpen).toHaveBeenCalledExactlyOnceWith('diff');
  expect(screen.getByRole('button', { name: 'run_check' })).toBeTruthy();
  expect(act).not.toHaveBeenCalled();
});

test('worker status updates do not inflate call totals or hide failure and cancellation', async () => {
  const { user } = setup({ who: 'dsh', items: [
    { kind: 'progress', seq: 1, step: { action: 'command', value: 7 } },
    { kind: 'progress', seq: 2, step: { action: 'running', value: 7 } },
    { kind: 'progress', seq: 3, step: { action: 'completed', value: 7 } },
    { kind: 'progress', seq: 4, step: { action: 'command', value: 8 } },
    { kind: 'progress', seq: 5, step: { action: 'failed', value: 8 } },
    { kind: 'progress', seq: 6, step: { action: 'read', value: 9 } },
    { kind: 'progress', seq: 7, step: { action: 'cancelled', value: 9 } },
  ] });
  expect(screen.getByText('工具 8 · 失败')).toBeTruthy();
  expect(screen.getByText('工具 9 · 已取消')).toBeTruthy();
  await user.click(screen.getByRole('button', { name: /2 条命令/, expanded: false }));
  expect(screen.getByText('工具 7 · 运行中')).toBeTruthy();
  expect(screen.getByText('工具 7 · 已完成')).toBeTruthy();
});

test('grouping precedes virtualization and leaves memory actions indexed by the original transcript', async () => {
  const { user, act } = setup({ items: [
    ...Array.from({ length: 125 }, () => nativeCall('read')),
    { kind: 'memory', text: '记忆内容', used: '应用原因', skipped: '已忽略' },
  ] });
  expect(screen.getByRole('button', { name: /125 次读取/, expanded: false })).toBeTruthy();
  expect(screen.queryByText('read')).toBeNull();
  await user.click(screen.getByText('这次不适用'));
  expect(act).toHaveBeenCalledExactlyOnceWith({ type: 'skipMemory', id: 'a', index: 125 });
});

test('an edit summary preserves the individual files and the original memory index', async () => {
  const { user, onOpen, act } = setup({ items: [
    { kind: 'step', icon: 'edit', text: '文件 A', open: 'diff:a.rs', add: 3, del: 1 },
    { kind: 'step', icon: 'edit', text: '文件 B', open: 'diff:b.rs', add: 4, del: 2 },
    { kind: 'memory', text: '记忆内容', used: '应用原因', skipped: '已忽略' },
  ] });
  const summary = screen.getByRole('button', { name: /修改了 2 个文件/, expanded: false });
  expect(summary.textContent).toContain('+7−3');
  await user.click(summary);
  await user.click(screen.getByText('文件 B'));
  expect(onOpen).toHaveBeenCalledExactlyOnceWith('diff:b.rs');
  await user.click(screen.getByText('这次不适用'));
  expect(act).toHaveBeenCalledExactlyOnceWith({ type: 'skipMemory', id: 'a', index: 2 });
});

test('the inline plan shows saved steps as inert text without claiming verification', async () => {
  const command = 'echo `hostname`';
  const { user, onOpen, act } = setup({
    plan: ['<button>Run</button>'], canControl: true, tabs: ['term', 'plan'],
    commands: [{ cmd: command, state: 'now', result: '' }],
    criteria: [{ name: '其他验收要求', from: 'session', state: 'ok' }],
  });
  expect(screen.getByText('<button>Run</button>').tagName).toBe('LI');
  expect(screen.queryByText('其他验收要求')).toBeNull();
  await user.click(screen.getByRole('button', { name: '任务计划', expanded: true }));
  expect(screen.queryByText('<button>Run</button>')).toBeNull();
  await user.click(screen.getByText(command));
  expect(onOpen).toHaveBeenCalledExactlyOnceWith('term');
  expect(act).not.toHaveBeenCalled();
});

test('context and execution controls preserve the draft and never interrupt on menu dismissal', async () => {
  const { user, input, act, onOpen } = setup({
    tabs: ['check'], scope: [{ icon: 'folder', text: '当前项目' }], usage: '已用 9%',
    canControl: true, criteria: [
      { name: '读取', state: 'now', from: 'session' },
      { name: '写入', state: 'ok', from: 'session' },
    ],
  });
  expect(screen.getByRole('button', { name: /完成标准 1 \/ 2/, expanded: true })).toBeTruthy();
  await user.type(input, '保存这句话');
  await user.click(screen.getByRole('button', { name: '任务上下文' }));
  expect(screen.getAllByRole('menuitem')).toHaveLength(1);
  await user.click(screen.getByRole('menuitem', { name: '验收' }));
  expect(onOpen).toHaveBeenCalledExactlyOnceWith('check');
  await user.click(screen.getByRole('button', { name: /^执行设置/ }));
  expect(screen.getByRole('img', { name: '已用 9%' })).toBeTruthy();
  expect(screen.getByText('当前项目')).toBeTruthy();
  await user.keyboard('{Escape}');
  expect(screen.queryByText('当前项目')).toBeNull();
  expect(screen.getByDisplayValue('保存这句话')).toBe(input);
  expect(act).not.toHaveBeenCalled();
  await user.click(screen.getByRole('button', { name: '发送' }));
  expect(act).toHaveBeenCalledExactlyOnceWith({ type: 'message', id: 'a', text: '保存这句话', queue: false });
});

test('Escape closes execution settings before it can answer a pending approval', async () => {
  const { user, act } = setup({ items: [{ kind: 'approval', request: {
    id: 'review', session: 'a', digest: 'original', who: 'Codex', task: '检查', title: '访问请求',
    short: '确认连接', facts: [], claim: '',
  } }] });
  await user.click(screen.getByRole('button', { name: /^执行设置/ }));
  await user.keyboard('{Escape}');
  expect(act).not.toHaveBeenCalled();
  await user.keyboard('{Escape}');
  expect(act).toHaveBeenCalledExactlyOnceWith({
    type: 'approve', id: 'a', request: 'review', digest: 'original', allow: false,
  });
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

test('only the recovery actions offered by the runtime can be selected', async () => {
  const { user, act } = setup({ running: false, canControl: true, who: 'native', hint: 'deepseek-v4-pro · low',
    problem: { code: 'rate_limit', choices: ['retry'] } });
  expect(screen.getByText(/再次发送给 deepseek-v4-pro · low/)).toBeTruthy();
  expect(screen.getByText('请求受到限速')).toBeTruthy();
  expect(screen.queryByText('从头开始')).toBeNull();
  await user.click(screen.getByRole('button', { name: '重试本轮' }));
  expect(act).toHaveBeenCalledExactlyOnceWith({ type: 'recoverTask', id: 'a', after: 17, choice: 'retry' });
});

test('a status line from a model cannot create a retry action', () => {
  setup({ running: false, items: [{ kind: 'text', text: 'Task stopped (rate_limit)' }] });
  expect(screen.queryByRole('button', { name: '重试本轮' })).toBeNull();
});

test.each([
  ['invalid_api_key', '服务商密钥不可用'],
  ['insufficient_quota', '服务商额度已用完'],
  ['original_model_unknown', '此会话仅供查看'],
  ['local_model_required', '本机模型不可用'],
  ['disk_low', '磁盘空间不足'],
  ['command_unavailable', '本机命令未启动'],
  ['time_limit', '本轮时间已用完'],
  ['publish_conflict', '提案未能写回'],
  ['recovery_required', '需要核对中断的操作'],
  ['terminal', '正在终端中运行'],
  ['provider_busy', '服务暂时不可用'],
  ['<script>bad()</script>', '任务已停止'],
])('renders a scoped failure without inventing recovery actions for %s', (code, title) => {
  const { act } = setup({ running: false, problem: { code: code!, choices: [] } });
  expect(screen.getByText(title!)).toBeTruthy();
  expect(screen.queryByRole('button', { name: '重试本轮' })).toBeNull();
  expect(act).not.toHaveBeenCalled();
});

test('a local handoff shows remaining limits and sends the chosen action only', async () => {
  const { act, user } = setup({ running: false, who: 'pi', problem: {
    code: 'worker_stopped', choices: ['continue', 'restart', 'discard'],
    remaining: { seconds: 34, turns: 5, tokens: 1729 },
  } });
  expect(screen.getByText(/34 秒.*5 轮.*1729/)).toBeTruthy();
  await user.click(screen.getByRole('button', { name: '用本机内核继续' }));
  expect(act).toHaveBeenCalledExactlyOnceWith({ type: 'recoverTask', id: 'a', after: 17, choice: 'continue' });
});

test('a terminal must release its session before takeover and the default is read only', async () => {
  const act = vi.fn<Backend['act']>().mockResolvedValue({ kind: 'done' });
  const backend: Backend = { act, load: vi.fn(), follow: vi.fn(), onChanged: vi.fn() };
  const user = userEvent.setup();
  const view = (held: boolean) => <BackendContext value={backend}><Conversation
    readOnly sequence={held ? 1 : 2} session={{
      id: 'shop', project: 'shop', name: 'A', who: 'native', mode: 'read',
      running: held, items: [{ kind: 'text', text: 'progress' }], hint: '', usage: '', tabs: [], panelOpen: false,
      checks: { passed: 0, total: 1, running: 0 }, files: [], commands: [], criteria: [],
      carried: [], scope: [], canControl: false, canTakeOver: !held,
      ...(held && { problem: { code: 'terminal', choices: [] } }),
    }}/>
  </BackendContext>;
  const { rerender } = render(view(true));
  expect(screen.getByText('progress')).toBeTruthy();
  expect(screen.queryByRole('textbox')).toBeNull();
  expect(screen.queryByRole('button', { name: '接手会话' })).toBeNull();
  rerender(view(false));
  await user.click(screen.getByRole('button', { name: '接手会话' }));
  expect(act).toHaveBeenCalledExactlyOnceWith({ type: 'takeOver', id: 'shop', after: 2, mode: 'read' });
});

test('stopping while a question is open cancels the turn without sending an answer', async () => {
  const { user, act } = setup({ running: true, canControl: true, who: 'native',
    items: [{ kind: 'question', request: 'req-123', digest: 'digest', question: 'Choose', options: [] }] });
  expect(screen.getByText('req-123')).toBeTruthy();
  await user.click(screen.getByTitle(/停止本轮会取消/));
  expect(act).not.toHaveBeenCalled();
  await user.click(screen.getByRole('button', { name:'停止任务' }));
  expect(act).toHaveBeenCalledExactlyOnceWith({ type: 'interrupt', id: 'a' });
});

test('leaving the stop dialog preserves a pending answer and ignores approval shortcuts', async () => {
  const { user, act } = setup({ items: [{ kind:'approval', request: {
    id:'review', session:'a', digest:'q', who:'Codex', task:'task', title:'title', short:'', facts:[], claim:'',
  } }] });
  const trigger = screen.getByRole('button', { name:'中断' });
  await user.click(trigger);
  expect(document.activeElement).toBe(screen.getByRole('button', { name:'继续运行' }));
  await user.keyboard('{Control>}{Enter}{/Control}');
  expect(act).not.toHaveBeenCalled();
  expect(screen.getByRole('dialog')).toBeTruthy();
  await user.keyboard('{Escape}');
  expect(screen.queryByRole('dialog')).toBeNull();
  expect(document.activeElement).toBe(trigger);
  expect(act).not.toHaveBeenCalled();
});

test('a completed run dismisses the stop question without interrupting a later turn', async () => {
  const act = vi.fn();
  const backend: Backend = { act, load:vi.fn(), follow:vi.fn(), onChanged:() => vi.fn() };
  const view = (running: boolean) => <BackendContext value={backend}><Conversation session={{
    id:'one', project:'demo', name:'Request', who:'native', mode:'read', running,
    items:[], hint:'', usage:'', tabs:[], panelOpen:false, checks:{ passed:0, total:0, running:0 },
    files:[], commands:[], criteria:[], carried:[], scope:[],
  }}/></BackendContext>;
  const { rerender } = render(view(true));
  await userEvent.keyboard('{Escape}');
  expect(screen.getByRole('dialog')).toBeTruthy();
  rerender(view(false));
  rerender(view(true));
  expect(screen.queryByRole('dialog')).toBeNull();
  expect(act).not.toHaveBeenCalled();
});

test('native follow-ups keep a file reference out of a pasted command and a later message', async () => {
  const { user, input, act, load } = setup({ ...idle, checkpoint:2 });
  load.mockResolvedValue({seq:0, data:{files:['src/Cart.tsx'], limited:false, branch:'main'}});
  await user.type(input, 'Review @cart');
  await screen.findByRole('option', { name:/Cart.tsx/ });
  await user.keyboard('{Enter}');
  expect(load).toHaveBeenCalledExactlyOnceWith('composer', {project:'opaque',files:true});
  expect(act).not.toHaveBeenCalled();
  expect(screen.getByRole('button', {name:'移除 src/Cart.tsx'})).toBeTruthy();
  await user.keyboard('{Enter}');
  expect(act).toHaveBeenCalledExactlyOnceWith({type:'message', id:'a', text:'Review\n@src/Cart.tsx', queue:false});
  expect(screen.queryByRole('button', {name:'移除 src/Cart.tsx'})).toBeNull();
  await user.paste('/undo 1');
  await user.keyboard('{Enter}');
  expect(act).toHaveBeenLastCalledWith({type:'message', id:'a', text:'/undo 1', pasted:true, queue:false});
});

test('the verification summary reports real counts, and opening evidence does not retry work', async () => {
  const { user, onOpen, act } = setup({ running:false, verdict:'failed',
    checks:{passed:2,total:5,running:0}, tabs:['term','check','diff'] });
  const progress = screen.getByRole<HTMLProgressElement>('progressbar');
  expect([progress.value,progress.max]).toEqual([2,5]);
  await user.click(screen.getByRole('button',{name:'查看输出'}));
  expect(onOpen).toHaveBeenCalledWith('term');
  await user.click(screen.getByRole('button',{name:'查看变更'}));
  expect(onOpen).toHaveBeenCalledWith('diff');
  expect(act).not.toHaveBeenCalled();
});

test('model recovery links to the same project and never retries on mount or navigation', async () => {
  const { user, act } = setup({ ...idle, problem: {code:'provider_busy',choices:['retry']} });
  const models = screen.getByRole('link', { name: /模型与服务/ });
  expect(models.getAttribute('href')).toBe('#/settings/model?project=opaque');
  expect(act).not.toHaveBeenCalled();
  await user.click(screen.getByRole('button', { name:'重试本轮' }));
  expect(act).toHaveBeenCalledExactlyOnceWith({type:'recoverTask', id:'a', after:17, choice:'retry'});
});

test('an interrupted task can open saved changes without requesting a retry', async () => {
  const { user, onOpen, act } = setup({ ...idle, problem:{code:'interrupted',choices:[]},
    tabs:['diff'], files:[{name:'draft.ts', dir:'src/', add:2, del:1, why:'', count:3}] });
  expect(screen.queryByRole('button', { name:'重试本轮' })).toBeNull();
  await user.click(screen.getByRole('button', { name:'查看变更' }));
  expect(onOpen).toHaveBeenCalledWith('diff');
  expect(act).not.toHaveBeenCalled();
});
