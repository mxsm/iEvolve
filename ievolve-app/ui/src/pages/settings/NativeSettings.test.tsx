import { cleanup, render, screen, waitFor, within } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { afterEach, expect, test, vi } from 'vitest';
import { RuntimeApp } from '../../app/RuntimeApp';
import { BackendContext } from '../../backend/context';
import { RuntimeBackend } from '../../backend/runtime';
import type { Action, ProviderStatus } from '../../domain/generated';
import { setLanguage } from '../../i18n';
import { cloudProfile, connections, status } from '../native/fixtures';

afterEach(() => { cleanup(); setLanguage('system'); location.hash = ''; });

const terra = 'gpt-6.1-terra';
const flash = 'deepseek-flash';
const model = async () => {
  const control = await screen.findByRole<HTMLSelectElement>('combobox',{name:'Default model'});
  await within(control).findByRole('option',{name:/GPT-6.1 Terra/});
  return control;
};
const effort = () => screen.getByRole<HTMLSelectElement>('combobox',{name:'Reasoning effort'});

function open(options: {
  model?:string; second?:ProviderStatus; stale?:boolean; deny?:boolean; zh?:boolean;
  checked?:boolean; empty?:boolean; limit?:number;
} = {}) {
  location.hash = '#/settings/model?project=cart';
  setLanguage(options.zh ? 'zh-CN' : 'en');
  const projects = options.empty ? [] : [{id:'cart',name:'Cart',available:true,sessions:[]}];
  const profiles = [cloudProfile(terra),cloudProfile(flash,'deepseek'),{...cloudProfile('deepseek-v4-pro','deepseek'),images:false}];
  let second = options.second ?? status('deepseek',false,false);
  let revision = 1;
  let values = {model:options.model ?? terra,effort:'medium',startup:options.checked?'local':'readOnly',
    maxMicros:options.limit ?? null,executor:'native',mode:'read',notifyApproval:false,theme:'dark'};
  const actions: Action[] = [];
  const invoke = vi.fn(async (command:string, params:Record<string,unknown>) => {
    if (command === 'act') {
      const action = params.action as Action;
      actions.push(action);
      if (action.type === 'configure') {
        expect(action.revision).toBe('p' + revision++);
        if (options.stale) {
          values = {...values,model:flash,effort:'max',maxMicros:123,notifyApproval:true};
          return {kind:'stale'};
        }
        values = {...values,...action.values};
      } else if (action.type === 'nativeConnection') {
        if (options.deny) return {kind:'refused',reason:{code:'approval_declined',details:{}}};
        if (action.provider === 'deepseek') {
          if (action.op === 'grant') second = status('deepseek',true,second.hasKey);
          if (action.op === 'import') second = status('deepseek',true,true);
          if (action.op === 'revoke') second = status('deepseek',false,second.hasKey);
          if (action.op === 'remove') second = status('deepseek',second.granted,false);
        }
      }
      return {kind:'done'};
    }
    const data: Record<string,unknown> = {
      projects, preferences:{revision:'p' + revision, values},
      nativeConnections:connections('cart', profiles, [status('openai'),second]),
      userData:{profiles}, onboarding:{checks:null, missing:null},
    };
    return {seq:0,data:data[(params.request as {view:string}).view] ?? null};
  });
  render(<BackendContext value={new RuntimeBackend(invoke)}><RuntimeApp/></BackendContext>);
  return actions;
}

test('connecting a second provider never changes the default. Host operations have no file, key or address', async () => {
  const actions = open();
  await userEvent.click(await screen.findByRole('button',{name:/^DeepSeek Connect to use/}));
  await screen.findByRole('button',{name:/^DeepSeek Project allowed/});
  expect((await model()).value).toBe(terra);
  expect(screen.getAllByText('Configured')).toHaveLength(2);
  expect(document.querySelector('input[type="file"],input[type="password"]')).toBeNull();
  await userEvent.click(screen.getByRole('button',{name:'DeepSeek connection details'}));
  expect(screen.getByText('api.deepseek.com')).toBeTruthy();
  for (const name of ['Test connection','Replace key','Revoke project access','Remove key']) {
    await userEvent.click(await screen.findByRole('button',{name}));
  }
  await waitFor(() => expect(actions).toEqual(['grant','import','test','replace','revoke','remove'].map(op =>
    ({type:'nativeConnection',provider:'deepseek',project:'cart',op,revision:'connections'}))));
  expect((await model()).value).toBe(terra);
});

test('the model menu groups providers and only offers Connect when a connection can start', async () => {
  const actions = open({second:{...status('deepseek',false,false),next:null,operations:[]}});
  const menu = within(await model());
  expect(menu.getAllByRole('group').map(group => group.getAttribute('label'))).toEqual(['OpenAI','DeepSeek']);
  expect(menu.getByRole<HTMLOptionElement>('option',{name:'GPT-6.1 Terra'}).selected).toBe(true);
  const disabled = menu.getByRole<HTMLOptionElement>('option',{name:'DeepSeek Flash · Unavailable'});
  expect(disabled.disabled).toBe(true);
  expect(menu.queryByText('Connect')).toBeNull();
  expect(actions).toEqual([]);
});

test('explicit model selection connects first and saves only after success. Effort follows model support', async () => {
  const actions = open({checked:true});
  const picker = await model();
  await userEvent.selectOptions(picker,within(picker).getByRole('option',{name:'DeepSeek Flash · Connect'}));
  await waitFor(() => expect(effort().value).toBe('high'));
  expect(actions.map(a=>a.type)).toEqual(['nativeConnection','nativeConnection','configure']);
  expect(actions[2]).toMatchObject({values:{model:flash,effort:'high',notifyApproval:false}});
  expect(within(effort()).queryByRole('option',{name:'Medium'})).toBeNull();
  await userEvent.selectOptions(effort(),'max');
  await userEvent.selectOptions(await model(),terra);
  expect(effort().value).toBe('max');
  await userEvent.selectOptions(screen.getByRole('combobox',{name:'Permissions'}),'each');
  expect(actions.at(-1)).toMatchObject({values:{model:terra,mode:'each',effort:'max'}});
});

test('cancelling an unconfigured model leaves preferences untouched', async () => {
  const actions = open({deny:true});
  await userEvent.selectOptions(await model(),flash);
  await screen.findByText(/Completed steps/);
  expect((await model()).value).toBe(terra);
  expect(actions).toHaveLength(1);
  expect(actions[0]).toMatchObject({type:'nativeConnection',op:'grant'});
});

test('conflicting settings are reloaded and never retried', async () => {
  const actions = open({stale:true});
  await model();
  await userEvent.selectOptions(effort(),'low');
  await screen.findByText(/Settings changed/);
  expect((await model()).value).toBe(flash);
  expect(effort().value).toBe('max');
  expect(actions).toHaveLength(1);
});

test('cost is an explicit edit, never rounded up or included with other changes', async () => {
  const actions = open();
  await userEvent.click(await screen.findByText('Advanced settings'));
  const cap = screen.getByRole('textbox',{name:/USD/});
  const save = screen.getByRole<HTMLButtonElement>('button',{name:'Save limit'});
  await userEvent.type(cap,'0.1234567');
  expect(save.disabled).toBe(true);
  expect(cap.getAttribute('aria-invalid')).toBe('true');
  await userEvent.keyboard('{Backspace}');
  expect(actions).toEqual([]);
  await userEvent.selectOptions(effort(),'high');
  expect(actions[0]).toMatchObject({values:{effort:'high',maxMicros:null}});
  expect(screen.getByDisplayValue('0.123456')).toBe(cap);
  await userEvent.click(save);
  expect(actions[1]).toMatchObject({revision:'p2',values:{maxMicros:123456,effort:'high'}});
  const edit = async (text:string) => {
    const field = screen.getByRole('textbox',{name:/USD/});
    await userEvent.clear(field);
    if (text) await userEvent.type(field,text);
    await userEvent.click(screen.getByRole('button',{name:'Save limit'}));
  };
  await edit('4294.967296');
  expect(actions).toHaveLength(2);
  await edit('0');
  expect(actions.at(-1)).toMatchObject({values:{maxMicros:0}});
  await edit('');
  expect(actions.at(-1)).toMatchObject({values:{maxMicros:null}});
});

test('model profiles can be inspected in Chinese without changing the default', async () => {
  const actions = open({zh:true});
  await userEvent.click(await screen.findByRole('button',{name:'OpenAI 连接详情'}));
  expect(screen.getByText('api.openai.com')).toBeTruthy();
  expect(screen.getByRole('button',{name:'测试连接'})).toBeTruthy();
  expect(screen.getByRole('button',{name:'更换密钥'})).toBeTruthy();
  await userEvent.click(screen.getByRole('button',{name:'完成'}));
  await userEvent.click(screen.getByText('高级设置'));
  await userEvent.selectOptions(screen.getByRole('combobox',{name:'模型详情'}),'deepseek-v4-pro');
  expect(screen.getByText(/DeepSeek 任务暂不/)).toBeTruthy();
  expect(screen.getByText('否')).toBeTruthy();
  expect(actions).toEqual([]);
});

test('a saved terminal model is not shown as a desktop choice or silently changed', async () => {
  const actions = open({model:'qwen3:1.7b'});
  await screen.findByText(/saved model is unavailable/);
  expect(screen.queryByRole('option',{name:/qwen|ollama/i})).toBeNull();
  expect(effort().disabled).toBe(true);
  expect(actions).toEqual([]);
});

test('without a project it is possible to review details but not initiate a grant', async () => {
  const actions = open({empty:true});
  expect((await model()).disabled).toBe(true);
  expect(screen.getByRole('button',{name:'Open a folder'})).toBeTruthy();
  await userEvent.click(screen.getByText('Advanced settings'));
  expect(screen.getByRole('combobox',{name:'Model details'})).toBeTruthy();
  expect(actions).toEqual([]);
});
