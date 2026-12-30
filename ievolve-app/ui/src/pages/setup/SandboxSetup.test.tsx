import { cleanup, render, screen, waitFor } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { afterEach, expect, test, vi } from 'vitest';
import { BackendContext } from '../../backend/context';
import { RuntimeBackend } from '../../backend/runtime';
import { setLanguage } from '../../i18n';
import { RuntimeApp } from '../../app/RuntimeApp';
import type { Action, ApprovalRequest } from '../../domain/generated';
import { connections } from '../native/fixtures';

afterEach(() => { cleanup(); setLanguage('system'); location.hash = ''; });

function open(checks: boolean[] | null, missing: string | null) {
  setLanguage('en');
  location.hash = '#/setup?scene=sandbox';
  const invoke = vi.fn(async (command: string, args: Record<string, unknown>) => {
    if (command === 'act') return {kind:'done'};
    const {view} = args.request as {view:string};
    const data: Record<string, unknown> = {
      projects:[{id:'cart', name:'Cart', available:true, sessions:[]}],
      preferences:{revision:'r', values:{startup:'readOnly',model:'gpt-6-luna', effort:'none'}},
      onboarding:{checks,missing},
      home:{revision:'preview',model:'gpt-6-luna',criteria:[],carried:[]},
      userData:{profiles:[{name:'gpt-6-luna',efforts:['none'],destination:'openai'}],available:false},
      projectAccess:{policy:'local',openai:false,search:false,domains:[],revision:'access'},
      projectSettings:{revision:'project',allowImport:false,learning:null},
    };
    return {seq:0, data:data[view] ?? null};
  });
  render(<BackendContext value={new RuntimeBackend(invoke)}><RuntimeApp/></BackendContext>);
  return invoke;
}

test.each(['windows','unsupported','bubblewrap','python','inconclusive'])('missing %s cannot authorize normal tasks or key import', async missing => {
  const invoke=open(null,missing);
  await screen.findByText('Sandbox checks failed');
  expect(screen.queryByRole('button',{name:/Import OpenAI/})).toBeNull();
  expect(screen.queryByRole('checkbox',{name:/learn/i})).toBeNull();
  expect(screen.getByRole('button',{name:'Review and enable'}).hasAttribute('disabled')).toBe(true);
  await userEvent.click(screen.getByRole('button',{name:'Stay read-only'}));
  await waitFor(()=>expect(location.hash).toBe('#/?project=cart'));
  expect(invoke.mock.calls.filter(([cmd])=>cmd==='act').map(([,a])=>a.action)).toEqual([
    {type:'inspectSandbox'}]);
});

test('one unblocked probe or a missing result cannot appear ready',async()=>{
  for(const flags of [[true,true,false,true],[true,true,true]]) {
    open(flags,null);
    await screen.findByText('Sandbox checks failed');
    expect(screen.queryByText('All four sandbox checks passed')).toBeNull();
    expect(screen.getByRole('button',{name:'Review and enable'}).hasAttribute('disabled')).toBe(true);
    cleanup();
  }
});

function flow(path:string, failOnce = false) {
  setLanguage('en');
  location.hash = path;
  let response:((allowed:boolean) => void) | undefined;
  let pending:ApprovalRequest|null = null;
  const actions:Action[] = [];
  const answers:boolean[] = [];
  let probes = 0;
  let prefs = {startup:'readOnly',model:'gpt-6.1-terra',effort:'medium',executor:'native',mode:'read'};
  const backend = new RuntimeBackend(async (command,args) => {
    if (command === 'approve') {
      const answer = args.answer as {allow:boolean};
      answers.push(answer.allow);
      pending = null;
      response?.(answer.allow);
      return {kind:'done'};
    }
    if (command === 'act') {
      const action = args.action as Action;
      actions.push(action);
      if (action.type === 'inspectSandbox') probes++;
      if (action.type === 'finishSetup' && !action.readOnly) {
        pending = {session:'knowledge-b',who:'iEvolve',task:'Setup',live:true,id:'sandbox-' + actions.length,
          digest:'hash',title:'',short:'',claim:'',facts:[],sandbox:{project:'/examples/B',setDefault:!!action.setDefault}};
        const allowed = await new Promise<boolean>(resolve => { response = resolve; });
        if (!allowed) return {kind:'refused',reason:{code:'approval_declined',details:{}}};
        prefs = {...prefs,startup:'checked',mode:action.setDefault ? 'each' : 'read'};
      }
      return {kind:'done'};
    }
    const {view,args:query} = args.request as {view:string;args?:{project:string}};
    const data:Record<string,unknown> = {
      preferences:{revision:'current',values:prefs},
      projects:['a','b'].map(id => ({id,name:id.toUpperCase(),available:true,sessions:[]})),
      nativeConnections:connections(query?.project ?? 'a'),
      home:{...prefs,revision:'local',criteria:[],carried:[],executors:[{id:'native'}]},
      knowledgeReview:pending,
      onboarding:{checks:[true,true,!failOnce || probes > 1,true],missing:null},
    };
    return {seq:0,data:data[view] ?? null};
  });
  render(<BackendContext value={backend}><RuntimeApp/></BackendContext>);
  return {actions,answers,defaults:()=>prefs};
}

const button = (name:string|RegExp) => screen.getByRole<HTMLButtonElement>('button',{name});
const enabled = async () => screen.findByRole('button',{name:'Enable sandbox'});

test('checking a draft uses the selected project and requires a separate approval after the retry succeeds', async () => {
  const {actions,answers,defaults} = flow('#/?project=b',true);
  const input = await screen.findByRole('textbox',{name:'Task description'});
  await userEvent.type(input,'Do not send');
  await userEvent.click(button('Permissions, Read only'));
  expect(screen.getAllByRole('menuitemradio')).toHaveLength(2);
  expect(actions).toHaveLength(0);
  await userEvent.keyboard('{End}{Enter}');
  await screen.findByText('Sandbox checks failed');
  expect(document.querySelector('[data-passed=false]')?.textContent).toContain('Connect to an isolated network endpoint');
  expect(button('Review and enable').disabled).toBe(true);
  expect(actions).toEqual([{type:'inspectSandbox'}]);
  await userEvent.click(button('Check again'));
  await screen.findByText('All four sandbox checks passed');
  expect(screen.queryByRole('dialog')).toBeNull();
  expect(actions).toEqual([{type:'inspectSandbox'},{type:'inspectSandbox'}]);
  await userEvent.click(button('Review and enable'));
  await enabled();
  expect(screen.getByText('/examples/B')).toBeTruthy();
  expect(actions.at(-1)).toEqual({type:'finishSetup',project:'b',readOnly:false,revision:'current'});
  await userEvent.keyboard('{Escape}');
  await screen.findByText(/Sandbox access was not enabled/);
  expect(defaults().startup).toBe('readOnly');
  expect(answers).toEqual([false]);
  await userEvent.click(button('Review and enable'));
  await userEvent.click(await enabled());
  await screen.findByRole('button',{name:'Permissions, Ask for approval'});
  expect(location.hash).toBe('#/?project=b');
  expect(screen.getByDisplayValue('Do not send')).toBeTruthy();
  expect(answers).toEqual([false,true]);
  expect(defaults()).toMatchObject({startup:'checked',mode:'read'});
  await userEvent.click(button('Permissions, Ask for approval'));
  await userEvent.click(screen.getByRole('menuitemradio',{name:'Read only'}));
  await userEvent.click(button('Permissions, Read only'));
  await userEvent.click(screen.getByRole('menuitemradio',{name:'Ask for approval'}));
  expect(actions).toHaveLength(4);
  location.hash = '#/?project=a';
  await screen.findByRole('button',{name:'Permissions, Read only'});
  expect(screen.queryByDisplayValue('Do not send')).toBeNull();
});

test('leaving a failed sandbox check keeps the draft, performs no writes and never sends', async () => {
  const {actions} = flow('#/?project=b',true);
  await userEvent.type(await screen.findByRole('textbox',{name:'Task description'}),'Unsent');
  await userEvent.click(button('Permissions, Read only'));
  await userEvent.click(screen.getByRole('menuitemradio',{name:'Ask for approval'}));
  await screen.findByText('Sandbox checks failed');
  await userEvent.click(button('Stay read-only'));
  await screen.findByDisplayValue('Unsent');
  expect(button('Permissions, Read only')).toBeTruthy();
  expect(actions).toEqual([{type:'inspectSandbox'}]);
});

test('only selecting the default in Settings requests a host-confirmed change to new chats', async () => {
  const {actions,defaults} = flow('#/settings/model?project=b');
  await userEvent.selectOptions(await screen.findByRole('combobox',{name:'Permissions'}),'each');
  await screen.findByText('All four sandbox checks passed');
  await userEvent.click(button('Review and enable'));
  const approve = await enabled();
  expect(screen.getByRole('dialog').textContent).toContain('by default for new native chats');
  expect(defaults().mode).toBe('read');
  await userEvent.click(approve);
  expect(actions).toEqual([{type:'inspectSandbox'},{type:'finishSetup',project:'b',readOnly:false,revision:'current',setDefault:true}]);
  await waitFor(() => expect(screen.getByRole<HTMLSelectElement>('combobox',{name:'Permissions'}).value).toBe('each'));
  expect(location.hash).toBe('#/settings/model?project=b');
  await userEvent.click(screen.getByText('Advanced settings'));
  await userEvent.click(screen.getByRole('link',{name:'Sandbox checks'}));
  await screen.findByText('All four sandbox checks passed');
  await userEvent.click(screen.getByRole('link',{name:'Go back'}));
  await screen.findByRole('combobox',{name:'Permissions'});
  expect(location.hash).toBe('#/settings/model?project=b');
  expect(actions.at(-1)).toEqual({type:'inspectSandbox'});
});
