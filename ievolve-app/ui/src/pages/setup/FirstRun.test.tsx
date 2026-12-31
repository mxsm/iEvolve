import { cleanup, render, screen, waitFor } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { afterEach, expect, test, vi } from 'vitest';
import { RuntimeApp } from '../../app/RuntimeApp';
import { BackendContext } from '../../backend/context';
import { RuntimeBackend } from '../../backend/runtime';
import type { Action, ApprovalRequest, NativeProvider, ProviderStatus } from '../../domain/generated';
import { providerName } from '../../domain/native';
import { setLanguage } from '../../i18n';
import { connections, status } from '../native/fixtures';

afterEach(() => { cleanup(); setLanguage('system'); location.hash = ''; });

function open(initial: ProviderStatus, options: {
  empty?: boolean; prompt?: boolean; fail?: string; startup?: string; route?: string;
} = {}) {
  setLanguage('en');
  location.hash = options.route ?? '#/setup';
  const project = {id:'cart', name:'Cart', available:true, sessions:[]};
  const projects = options.empty ? [] : [project];
  let row = initial;
  let fail = options.fail;
  let revision = 1;
  let pending: ApprovalRequest | null = null;
  let resolve: (allow: boolean) => void;
  const actions: Action[] = [];
  const invoke = vi.fn(async (command: string, args: Record<string, unknown>) => {
    if (command === 'approve') {
      const { allow } = args.answer as { allow:boolean };
      expect(args.answer).toMatchObject({request:pending?.id, digest:pending?.digest, id:pending?.session});
      pending = null;
      resolve(allow);
      return {kind:'done'};
    }
    if (command === 'act') {
      const action = args.action as Action;
      actions.push(action);
      if (action.type === 'chooseProject') projects.unshift(project);
      if (action.type === 'nativeConnection') {
        expect(action.revision).toBe('r' + revision);
        if (options.prompt) {
          pending = {id:'q' + revision, digest:'host', session:'knowledge-cart', who:'iEvolve',
            title:'', short:'', claim:'', task:'', live:true, facts:[],
            native:{provider:row.provider, project:'/projects/cart', host:row.host, op:action.op}};
          const allow = await new Promise<boolean>(done => { resolve = done; });
          if (!allow) return {kind:'refused', reason:{code:'approval_declined', details:{}}};
        }
        if (fail && action.op === 'import') {
          const code = fail;
          fail = undefined;
          return code === 'stale' ? {kind:'stale'} : {kind:'refused',reason:{code,details:{}}};
        }
        row = status(row.provider, row.granted || action.op === 'grant', row.hasKey || action.op === 'import');
        revision++;
      }
      return {kind:'done'};
    }
    const {view} = args.request as {view:string};
    const providers = (['openai','deepseek'] as const).map(p => p === row.provider ? row : status(p, false, false));
    const data: Record<string, unknown> = {
      projects:[...projects],
      preferences:{revision:'prefs', values:{startup:options.startup ?? 'initial',model:row.defaultModel, effort:'high'}},
      nativeConnections:{...connections('cart', undefined, providers), revision:'r' + revision},
      knowledgeReview:pending,
      home:{revision:'preview', model:row.defaultModel, effort:'high', criteria:[], carried:[]},
    };
    return {seq:0, data:data[view] ?? null};
  });
  render(<BackendContext value={new RuntimeBackend(invoke)}><RuntimeApp/></BackendContext>);
  return { actions, invoke, choose: () => screen.findByRole('button',{name:new RegExp('^' + providerName[initial.provider])}) };
}

for (const provider of ['openai','deepseek'] as NativeProvider[]) {
  test.each([[false,false],[true,false],[false,true],[true,true]])(
    provider + ' requests only missing steps with grant=%s and key=%s', async (grant, key) => {
      const { actions, choose } = open(status(provider,grant,key), {route:'#/settings/data'});
      const row = await choose();
      expect(row.textContent).toContain(provider === 'openai' ? 'GPT-6.1 Terra · Medium' : 'DeepSeek Flash · High');
      expect(screen.getByText(/default for new chats/)).toBeTruthy();
      expect(screen.queryByRole('checkbox')).toBeNull();
      expect(actions).toEqual([]);
      await userEvent.click(row);
      await waitFor(() => expect(location.hash).toBe('#/?project=cart'));
      const steps = [...(grant ? [] : ['grant']), ...(key ? [] : ['import'])];
      expect(actions).toEqual([
        ...steps.map((op, i) => ({type:'nativeConnection',op,provider,project:'cart',revision:'r' + (i+1)})),
        {type:'completeNativeSetup', project:'cart', provider, preferences:'prefs',revision:'r' + (steps.length+1)},
      ]);
    });
}

test('skip before choosing a project and reopen the picker without running command probes', async () => {
  const {actions} = open(status('openai'), {empty:true});
  await userEvent.click(await screen.findByRole('button',{name:/Set up later/}));
  expect(actions).toEqual([{type:'finishSetup',readOnly:true,project:null,revision:'prefs'}]);
  expect(location.hash).toBe('#/settings/model');
  cleanup();
  const resumed = open(status('openai'), {empty:true, startup:'readOnly'});
  await userEvent.click(await screen.findByRole('button',{name:/Open a folder/}));
  await resumed.choose();
  expect(resumed.actions).toEqual([{type:'chooseProject'}]);
});

test.each([['approval_declined',/Completed steps/],['invalid_api_key',/Check the API key/],['stale',/Settings changed/]] as const)(
  'resume after %s during key import without repeating project consent', async (fail, notice) => {
    const {actions, choose} = open(status('deepseek',false,false), {fail});
    await userEvent.click(await choose());
    await screen.findByText(notice);
    expect(actions).toHaveLength(2);
    await userEvent.click(await choose());
    await waitFor(() => expect(actions.at(-1)?.type).toBe('completeNativeSetup'));
    expect(actions.filter(a => a.type === 'nativeConnection').map(a=>a.op)).toEqual(['grant','import','import']);
  });

test('render the host destination, deny without side effects and retry each approval separately', async () => {
  const {actions, choose} = open(status('deepseek',false,false), {prompt:true});
  await userEvent.click(await choose());
  await screen.findByRole('dialog');
  expect(screen.getByText('api.deepseek.com')).toBeTruthy();
  expect(screen.getByText('/projects/cart')).toBeTruthy();
  expect(screen.getByText(/Project memory, OpenAI search/)).toBeTruthy();
  await userEvent.keyboard('{Escape}');
  await screen.findByText(/Completed steps/);
  expect(actions).toHaveLength(1);
  await userEvent.click(await choose());
  await userEvent.click(await screen.findByRole('button',{name:'Allow this project'}));
  await userEvent.click(await screen.findByRole('button',{name:'Choose key file'}));
  await waitFor(() => expect(actions.at(-1)?.type).toBe('completeNativeSetup'));
});

test('an enrolled user never silently loses write access or changes defaults on return', async () => {
  const {actions, choose} = open(status('openai'), {startup:'local'});
  await userEvent.click(await choose());
  expect(actions).toEqual([]);
  expect(location.hash).toBe('#/settings/model?project=cart');
});

test('a skipped provider cannot send from the keyboard or the button', async () => {
  const {actions} = open(status('deepseek',true,false), {startup:'readOnly',route:'#/?project=cart'});
  await userEvent.type(await screen.findByRole('textbox'), 'Inspect{Enter}');
  await screen.findByRole('button', {name:'DeepSeek · Import a key'});
  const send = screen.getByRole<HTMLButtonElement>('button',{name:'Send task'});
  expect(send.disabled).toBe(true);
  await userEvent.click(send);
  expect(actions).toEqual([]);
});

test('choosing a folder from an empty workspace never grants model or command access', async () => {
  const { actions } = open(status('openai'), { empty:true, startup:'readOnly', route:'#/' });
  await userEvent.click(await screen.findByRole('button', { name:/Open a folder/ }));
  await screen.findByRole('textbox', { name:'Task description' });
  expect(actions).toEqual([{type:'chooseProject'}]);
});

test('drafting from first run leaves project access read-only without sending anything', async () => {
  const { actions } = open(status('openai',false,false));
  await userEvent.click(await screen.findByRole('button', { name:'Draft a read-only chat' }));
  expect(actions).toEqual([{type:'finishSetup',readOnly:true,project:'cart',revision:'prefs'}]);
  expect(location.hash).toContain('scene=readonly');
});

test('an absent setup project is never replaced silently with the most recent folder', async () => {
  const { actions } = open(status('openai'), { route:'#/setup?project=missing' });
  const picker = await screen.findByRole('combobox', { name: 'Project' });
  expect(screen.queryByRole('button',{name:/^OpenAI/})).toBeNull();
  await userEvent.selectOptions(picker, 'cart');
  await screen.findByRole('button',{name:/^OpenAI/});
  expect(actions).toEqual([]);
});
