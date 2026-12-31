import { act as renderChange, cleanup, fireEvent, render, screen, waitFor } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { afterEach, expect, test, vi } from 'vitest';
import { BackendContext } from '../../backend/context';
import { RuntimeBackend } from '../../backend/runtime';
import { SampleBackend } from '../../backend/mock/sample';
import { setLanguage } from '../../i18n';
import { cloudProfile, connections } from '../native/fixtures';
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

test('the localized question opens the current project menu and the shortcut menu preserves the draft', async () => {
  const { user, input, act } = setup();
  const heading = screen.getByRole('heading', { level: 1 });
  expect(heading.textContent).toBe('今天想在 shop-core 里做什么？');
  await user.click(screen.getByRole('button', { name: 'shop-core' }));
  expect(screen.getByRole('menuitemradio', { name: 'shop-core', checked: true })).toBeTruthy();
  await user.keyboard('{Escape}');
  expect(screen.queryByRole('menu')).toBeNull();
  expect(document.activeElement).toBe(screen.getByRole('button', { name: 'shop-core' }));
  renderChange(() => setLanguage('en'));
  expect(heading.textContent).toBe('What would you like to build in shop-core?');
  await user.type(input, 'Keep this draft.');
  await user.click(screen.getByRole('button', { name: 'Task shortcuts' }));
  await user.click(screen.getByRole('menuitem', { name: 'Update docs' }));
  expect((input as HTMLTextAreaElement).value).toMatch(/^Keep this draft\.\nDocument/);
  expect(document.activeElement).toBe(input);
  expect(act).not.toHaveBeenCalled();
});

test('preflight exposes criteria and memories before the task starts', async () => {
  const { input, act } = setup('confirm');
  await screen.findByText('2.3 版客户端还能读');
  expect(screen.getByText('对外消息加字段，2.3 也要能读')).toBeTruthy();
  expect((input as HTMLTextAreaElement).value).toContain('discount_lines');
  expect(act).not.toHaveBeenCalled();
});

test('the context summary and the criteria button toggle the same review without losing a draft', async () => {
  const { user, input, act } = setup();
  await user.type(input, 'Review my changes');
  const criteria = screen.getByRole('button', { name: '查看完成标准' });
  const context = screen.getByRole('button', { name: /条记忆和/ });
  await user.click(criteria);
  await screen.findByRole('heading', { name: '完成标准' });
  await user.click(context);
  expect(criteria.getAttribute('aria-expanded')).toBe('false');
  expect(screen.queryByRole('heading', { name: '完成标准' })).toBeNull();
  await user.click(criteria);
  expect(context.getAttribute('aria-expanded')).toBe('true');
  expect((input as HTMLTextAreaElement).value).toBe('Review my changes');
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
  await user.click(screen.getByRole('button', { name: '快捷任务' }));
  await user.click(screen.getByRole('menuitem', { name: '审查改动' }));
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
  await user.click(screen.getByRole('button', {name:'View acceptance criteria'}));
  await screen.findByRole('heading', { name: 'Acceptance criteria' });
  await user.click(input);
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
  await user.click(screen.getByRole('button', { name: 'Task shortcuts' }));
  await user.click(screen.getByRole('menuitem', { name: 'Review changes' }));
  expect((input as HTMLTextAreaElement).value).toContain('compatibility issues');
  expect(document.activeElement).toBe(input);
});

test('only reviewed context identifiers cross the start boundary and a stale draft stays editable', async () => {
  const invoke = vi.fn(async (command: string, params: Record<string, unknown>) => {
    if (command === 'act') return { kind: 'stale' };
    if ((params.request as { view: string }).view === 'nativeConnections') return { seq:0, data:connections('opaque', [cloudProfile('test-model')]) };
    if ((params.request as { view: string }).view === 'projects') return { seq: 0, data: [] };
    return { seq: 0, data: {
      revision: 'preview', model: 'test-model', effort:'medium', sample: '', carried: [
        { kind: 'mem', choice: 'mem1', text: 'Totals', note: 'M1' },
        { kind: 'pack', choice: 'pack1', text: 'Compatibility', note: 'v1 · benefit unproven' },
      ], criteria: [
        { name: 'Required', how: 'must run', from: 'project', mark: 'folder' },
        { name: 'Optional', how: 'extra', from: 'settings', mark: 'you', choice: 'check2' },
      ],
    } };
  });
  const backend = new RuntimeBackend(invoke);
  render(<BackendContext value={backend}>
    <Home live project="opaque" projects={[{ name: 'shop', id: 'opaque', sessions: [] }]}/>
  </BackendContext>);
  const user = userEvent.setup();
  const input = screen.getByRole('textbox');
  await user.type(input, 'Inspect');
  await user.click(screen.getByRole('button',{name:'上下文与检查'}));
  await screen.findByText('Required');
  await user.click(screen.getByRole('button',{name:'快捷任务'}));
  await user.click(screen.getByRole('menuitemcheckbox',{name:'先制定计划'}));
  expect(screen.queryByRole('checkbox', { name: 'Required' })).toBeNull();
  expect(screen.queryByRole('button', { name: '插入示例任务' })).toBeNull();
  for (const name of ['Totals', 'Optional', 'Compatibility']) {
    await user.click(screen.getByRole('checkbox', { name }));
  }
  await user.click(screen.getByRole('button', { name: '发送任务' }));
  await screen.findByRole('alert');
  expect((input as HTMLTextAreaElement).value).toBe('Inspect');
  expect(invoke.mock.calls.filter(([cmd]) => cmd === 'act')).toEqual([['act', { action: {
    type: 'start', project: 'opaque', who: 'native', mode: 'read', text: 'Inspect', plan: true,
    selection: { revision: 'preview', omit: ['mem1', 'check2', 'pack1'] },
  } }]]);
});

test('an unavailable executor stays disabled and a ready choice needs a fresh reviewed preview', async () => {
  const invoke = vi.fn(async (command: string, params: Record<string, unknown>) => {
    if (command === 'act') return { kind: 'stale' };
    const query = params.request as { view: string; args?: { who?: string; mode?: string } };
    if (query.view === 'projects') return { seq: 0, data: [] };
    if (query.view === 'nativeConnections') return { seq:0, data:connections('shop', ['model-native','read','each'].map(name => cloudProfile(name))) };
    const model = query.args?.who ?? 'native';
    return { seq: 0, data: {
      model: 'model-' + model, effort:'medium', revision: model + '-' + query.args?.mode, criteria: [], carried: [],
      executors: [{ id: 'native' }, { id: 'dsh', reason: 'executor_missing' },
        { id: 'pi', reason: 'local_model_required' }, { id: 'codex' }],
    } };
  });
  render(<BackendContext value={new RuntimeBackend(invoke)}>
    <Home live project="shop" projects={[{ name: 'shop', id: 'shop', sessions: [] }]}/>
  </BackendContext>);
  const user = userEvent.setup();
  await screen.findByText('model-native');
  await user.click(screen.getByRole('button', { name: /授权方式/ }));
  await user.click(screen.getByRole('menuitemradio', { name: '请求批准' }));
  await user.click(screen.getByRole('button',{name:'快捷任务'}));
  expect((await screen.findByRole<HTMLButtonElement>('menuitemradio',{name:'DSH'})).disabled).toBe(true);
  expect(screen.getByRole<HTMLButtonElement>('menuitemradio',{name:'Pi'}).disabled).toBe(true);
  await user.click(screen.getByRole('menuitemradio',{name:'Codex'}));
  await user.type(screen.getByRole('textbox'), 'Fix');
  await screen.findByText(/model-codex/);
  expect(screen.queryByRole('checkbox', {name:'制定计划'})).toBeNull();
  const send = screen.getByRole<HTMLButtonElement>('button', { name: '发送任务' });
  await waitFor(() => expect(send.disabled).toBe(false));
  await user.click(send);
  expect(invoke).toHaveBeenCalledWith('act', { action: expect.objectContaining({
    who: 'codex', mode: 'each', selection: { revision: 'codex-each', omit: [] },
  }) });
});

test('live editing explicitly requests review and the preview follows the permission choice', async () => {
  const invoke = vi.fn(async (name: string, params: Record<string, unknown>) => {
    if (name === 'act') return { kind: 'stale' };
    const query = params.request as { view: string; args?: { mode: string } };
    if (query.view === 'projects') return { seq: 0, data: [] };
    if (query.view === 'nativeConnections') return { seq:0, data:connections('shop', ['model-native','read','each'].map(name => cloudProfile(name))) };
    return { seq: 0, data: { model: query.args?.mode, effort:'medium', revision: query.args?.mode, sample: '', carried: [], criteria: [] } };
  });
  render(<BackendContext value={new RuntimeBackend(invoke)}>
    <Home live project="shop" projects={[{ name: 'shop', id: 'shop', sessions: [] }]}/>
  </BackendContext>);
  const user = userEvent.setup();
  await screen.findByText('read');
  await user.click(screen.getByRole('button', { name: /授权方式/ }));
  expect(screen.getAllByRole('menuitemradio')).toHaveLength(2);
  await user.click(screen.getByRole('menuitemradio', { name: '请求批准' }));
  await user.type(screen.getByRole('textbox'), 'Fix');
  await screen.findByText('each');
  const send = screen.getByRole<HTMLButtonElement>('button', { name: '发送任务' });
  await waitFor(() => expect(send.disabled).toBe(false));
  await user.click(send);
  expect(invoke).toHaveBeenCalledWith('act', { action: expect.objectContaining({
    mode: 'each', selection: { revision: 'each', omit: [] },
  }) });
});
