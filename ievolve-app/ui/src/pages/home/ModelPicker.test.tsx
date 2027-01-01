import { act, cleanup, fireEvent, render, screen, waitFor } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { afterEach, expect, test, vi } from 'vitest';
import { BackendContext } from '../../backend/context';
import { RuntimeBackend } from '../../backend/runtime';
import type { HomeArgs, ModelDetails, Preflight } from '../../domain/generated';
import { displayName } from '../../domain/native';
import { connections } from '../native/fixtures';
import { Home } from './Home';

const terra = 'gpt-6.1-terra';
const astra = 'gpt-6.3-astra';
const flash = 'deepseek-flash';
const pro = 'deepseek-v4-pro';
const efforts = ['low', 'medium', 'high', 'xhigh', 'max'];
const profiles: ModelDetails[] = [terra, astra, flash, pro].map(name => {
  const ds = name === flash || name === pro;
  return {name, context:ds ? '1048576' : '1050000', tools:true, images:name !== pro,
    efforts:ds ? ['none','low','high','max'] : name === terra ? ['none', ...efforts] : efforts,
    defaultEffort:ds ? 'high' : 'medium', destination:ds ? 'deepseek' : 'openai', results:null};
});

afterEach(cleanup);

function setup(beforeResponse?: (data: Preflight) => Promise<void> | void) {
  const previews: HomeArgs[] = [];
  const backend = new RuntimeBackend(async (command, params) => {
    if (command === 'act') return { kind: 'stale' };
    const { view, args } = params.request as { view: string; args: HomeArgs };
    if (view === 'projects') return { seq: 0, data: [] };
    if (view === 'nativeConnections') return {seq:0, data:connections('shop', profiles)};
    previews.push(args);
    const { model, effort } = args.modelChoice ?? { model: terra, effort: 'medium' };
    const external = args.who === 'codex';
    const revision = external ? 'external' : model + '-' + effort;
    const data: Preflight = {
      ...(external ? { model: 'gpt-5.4-mini' } : { model, effort, profiles }),
      revision, sample: '', executors: [{ id: 'native' }, { id: 'codex' }],
      criteria: [{ name: 'Check ' + revision, how: 'run', from: 'project', mark: 'folder' }],
      carried: [{ kind: 'mem', choice: 'mem1', text: 'Optional memory', note: 'M1' }],
    };
    await beforeResponse?.(data);
    return { seq: 0, data };
  });
  const submit = vi.spyOn(backend, 'act');
  render(<BackendContext value={backend}>
    <Home live project="shop" projects={[{ name: 'shop', id: 'shop', sessions: [] }]}/>
  </BackendContext>);
  const user = userEvent.setup();
  const expand = () => user.click(screen.getByRole('button',{name:'上下文与检查'}));
  const choose = async (name: string) => {
    await user.click(screen.getByRole('radio', { name:displayName(name) }));
  };
  return { user, submit, previews, choose, expand, input: screen.getByRole('textbox', { name: '任务描述' }) };
}

const picker = () => screen.findByRole('button', { name: /^模型与推理强度/ });
const slider = () => screen.getByRole<HTMLInputElement>('slider', { name: '推理强度' });
const send = () => screen.getByRole<HTMLButtonElement>('button', { name: '发送任务' });

test('a new effort needs its own reviewed preview and keeps the draft, plan and context choices', async () => {
  let release!: () => void;
  const pending = new Promise<void>(resolve => { release = resolve; });
  const { user, submit, previews, input, expand } = setup(data => data.effort === 'max' ? pending : undefined);
  await user.type(input, 'Check totals');
  await expand();
  await user.click(await screen.findByRole('checkbox', { name: 'Optional memory' }));
  await user.click(screen.getByRole('button',{name:'快捷任务'}));
  await user.click(screen.getByRole('menuitemcheckbox',{name:'先制定计划'}));
  const trigger = await picker();
  trigger.focus();
  await user.keyboard('{Enter}');
  expect(screen.getByRole('dialog')).toBeTruthy();
  expect(slider().max).toBe('5');
  expect(document.activeElement).toBe(screen.getByRole('radio',{checked:true}));
  await user.tab();
  expect(document.activeElement).toBe(slider());
  fireEvent.change(slider(), { target: { value: '5' } });
  const modelChoice = { model: terra, effort: 'max' };
  await waitFor(() => expect(previews.at(-1)).toMatchObject({ text: 'Check totals', modelChoice }));
  await user.keyboard('{Escape}');
  expect(document.activeElement).toBe(trigger);
  expect(send().disabled).toBe(true);
  await user.click(input);
  await user.keyboard('{Enter}');
  expect(submit).not.toHaveBeenCalled();
  await act(async () => release());
  await screen.findByText('Check ' + terra + '-max');
  await user.click(send());
  expect(submit).toHaveBeenCalledExactlyOnceWith({
    type: 'start', project: 'shop', text: 'Check totals', plan: true, mode: 'read', who: 'native', modelChoice,
    selection: { revision: terra + '-max', omit: ['mem1'] },
  });
  await screen.findByRole('alert');
  expect(screen.getByDisplayValue('Check totals')).toBe(input);
});

test('the selected profile controls the available efforts and reset returns to the saved default', async () => {
  const { user, choose, previews, submit } = setup();
  await user.click(await picker());
  expect(document.activeElement).toBe(screen.getByRole('radio', { name: displayName(terra), checked: true }));
  expect(screen.getAllByRole('radio')).toHaveLength(4);
  await user.keyboard('{ArrowUp}');
  expect(document.activeElement).toBe(screen.getByRole('radio', { name: displayName(pro), checked: false }));
  expect(previews.at(-1)).not.toHaveProperty('modelChoice');
  await user.keyboard('{Enter}');
  expect(previews.at(-1)?.modelChoice).toEqual({ model: pro, effort: 'high' });
  expect(slider().max).toBe('3');
  expect(slider().value).toBe('2');
  fireEvent.change(slider(), {target:{value:'0'}});
  await choose(astra);
  expect(previews.at(-1)?.modelChoice).toEqual({ model: astra, effort: 'medium' });
  expect(slider().max).toBe('4');
  expect(slider().value).toBe('1');
  fireEvent.change(slider(), { target: { value: '2' } });
  await choose(terra);
  expect(previews.at(-1)?.modelChoice).toEqual({ model: terra, effort: 'high' });
  await user.click(screen.getByRole('button', { name: '恢复默认模型与强度' }));
  expect(previews.at(-1)).not.toHaveProperty('modelChoice');
  expect(submit).not.toHaveBeenCalled();
});

test('a mismatched effort in a fresh response blocks sending until reset', async () => {
  const { user, input, submit } = setup(data => {
    if (data.effort === 'max') data.effort = 'medium';
  });
  await user.type(input, 'Explain');
  await user.click(screen.getByRole('button',{name:'上下文与检查'}));
  await screen.findByText('Check ' + terra + '-medium');
  await user.click(await picker());
  await user.click(screen.getByRole('button', { name: '设为最高推理强度' }));
  expect((await screen.findByRole('alert')).textContent).toContain('不一致');
  expect(send().disabled).toBe(true);
  await user.click(input);
  await user.keyboard('{Enter}');
  expect(submit).not.toHaveBeenCalled();
  await user.click(await picker());
  await user.click(screen.getByRole('button', { name: '恢复默认模型与强度' }));
  await screen.findByText('Check ' + terra + '-medium');
  expect(send().disabled).toBe(false);
});

test('a slow response from an earlier slider position cannot replace the current review', async () => {
  let release!: () => void;
  const pending = new Promise<void>(resolve => { release = resolve; });
  const { user, input, previews, submit } = setup(data => data.effort === 'high' ? pending : undefined);
  await user.type(input, 'Compare');
  await user.click(screen.getByRole('button',{name:'上下文与检查'}));
  await screen.findByText('Check ' + terra + '-medium');
  await user.click(await picker());
  fireEvent.change(slider(), { target: { value: '3' } });
  await waitFor(() => expect(previews.at(-1)?.modelChoice?.effort).toBe('high'));
  fireEvent.change(slider(), { target: { value: '4' } });
  await screen.findByText('Check ' + terra + '-xhigh');
  await act(async () => release());
  await user.click(send());
  expect(submit).toHaveBeenCalledExactlyOnceWith(expect.objectContaining({
    modelChoice: { model: terra, effort: 'xhigh' }, selection: { revision: terra + '-xhigh', omit: [] },
  }));
});

test('an external executor never receives the native model override', async () => {
  const { user, input, previews, submit } = setup();
  await user.click(await picker());
  fireEvent.change(slider(), { target: { value: '3' } });
  await waitFor(() => expect(previews.at(-1)?.modelChoice?.effort).toBe('high'));
  await user.keyboard('{Escape}');
  await user.click(screen.getByRole('button', { name: /授权方式/ }));
  await user.click(screen.getByRole('menuitemradio', { name: '请求批准' }));
  await user.click(screen.getByRole('button',{name:'快捷任务'}));
  await user.click(await screen.findByRole('menuitemradio',{name:'Codex'}));
  await user.type(input, 'Inspect');
  await user.click(screen.getByRole('button',{name:'上下文与检查'}));
  await screen.findByText('Check external');
  expect(screen.queryByRole('button', { name: /^模型与推理强度/ })).toBeNull();
  expect(previews.filter(p => p.who === 'codex').every(p => !p.modelChoice)).toBe(true);
  await user.click(send());
  expect(submit).toHaveBeenCalledExactlyOnceWith({
    type: 'start', project: 'shop', text: 'Inspect', mode: 'each', who: 'codex',
    selection: { revision: 'external', omit: [] },
  });
});

test('Home, End and explicit activation navigate models without initiating a grant', async () => {
  const {user,submit,previews} = setup();
  const trigger = await picker();
  expect(trigger.querySelectorAll('svg[aria-hidden=true]')).toHaveLength(2);
  expect(trigger.getAttribute('aria-haspopup')).toBe('dialog');
  await user.click(trigger);
  expect(screen.getByRole('link',{name:'管理模型连接'}).getAttribute('href')).toBe('#/settings/model?project=shop');
  await user.keyboard('{End}{Home}{End}{ArrowUp}');
  expect(document.activeElement).toBe(screen.getByRole('radio',{name:'DeepSeek Flash'}));
  expect(previews.at(-1)).not.toHaveProperty('modelChoice');
  await user.keyboard(' ');
  expect(previews.at(-1)?.modelChoice).toEqual({model:flash,effort:'high'});
  expect(slider().getAttribute('aria-valuetext')).toBe('高');
  fireEvent.change(slider(), {target:{value:'0'}});
  expect(document.querySelector('.effort-flow')).toBeNull();
  const max = screen.getByRole('button',{name:'设为最高推理强度'});
  await user.click(max);
  expect(previews.at(-1)?.modelChoice).toEqual({model:flash,effort:'max'});
  expect(document.querySelector('.effort-flow')).toBeTruthy();
  expect(max.getAttribute('aria-pressed')).toBe('true');
  await user.click(max);
  expect(slider().value).toBe('3');
  expect(submit).not.toHaveBeenCalled();
  await user.keyboard('{Escape}');
  expect(document.activeElement).toBe(trigger);
  expect(screen.queryByRole('dialog')).toBeNull();
});

test('reset clears only the overrides and preserves plan, omissions and the unsent text', async () => {
  const {user,input,choose,expand,submit} = setup();
  await user.type(input, 'Preserve text');
  await expand();
  await user.click(await screen.findByRole('checkbox',{name:'Optional memory'}));
  await user.click(screen.getByRole('button',{name:'快捷任务'}));
  await user.click(screen.getByRole('menuitemcheckbox',{name:'先制定计划'}));
  await user.click(await picker());
  await choose(astra);
  await user.click(screen.getByRole('button',{name:'设为最高推理强度'}));
  await user.click(screen.getByRole('button',{name:'恢复默认模型与强度'}));
  await screen.findByText('Check ' + terra + '-medium');
  await user.keyboard('{Escape}');
  expect(screen.getByDisplayValue('Preserve text')).toBe(input);
  await user.click(send());
  expect(submit).toHaveBeenCalledExactlyOnceWith({type:'start',project:'shop',plan:true,mode:'read',who:'native',
    text:'Preserve text',selection:{revision:terra + '-medium',omit:['mem1']}});
});
