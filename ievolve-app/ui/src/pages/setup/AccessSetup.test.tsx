import { cleanup, render, screen, waitFor } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { afterEach, expect, test } from 'vitest';
import { BackendContext } from '../../backend/context';
import { RuntimeBackend } from '../../backend/runtime';
import { setLanguage } from '../../i18n';
import { RuntimeApp } from '../../app/RuntimeApp';
import type { Action, ApprovalRequest } from '../../domain/generated';
import { connections } from '../native/fixtures';

afterEach(() => { cleanup(); setLanguage('system'); location.hash = ''; });

function flow(path:string) {
  setLanguage('en');
  location.hash = path;
  let response:((allowed:boolean) => void) | undefined;
  let pending:ApprovalRequest|null = null;
  const actions:Action[] = [];
  const answers:boolean[] = [];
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
      if (action.type === 'reviewFiles' || (action.type === 'finishSetup' && !action.readOnly)) {
        const filesOnly = action.type === 'reviewFiles';
        pending = {session:'knowledge-b',who:'iEvolve',task:'Setup',live:true,id:'access-' + actions.length,
          digest:'hash',title:'',short:'',claim:'',facts:[],access:{project:'/examples/B',filesOnly,setDefault:!!action.setDefault}};
        const allowed = await new Promise<boolean>(resolve => { response = resolve; });
        if (!allowed) return {kind:'refused',reason:{code:'approval_declined',details:{}}};
        prefs = {...prefs,startup:filesOnly ? 'fileReview' : 'local',mode:action.setDefault ? 'each' : 'read'};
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
    };
    return {seq:0,data:data[view] ?? null};
  });
  render(<BackendContext value={backend}><RuntimeApp/></BackendContext>);
  return {actions,answers,defaults:()=>prefs};
}

const button = (name:string|RegExp) => screen.getByRole<HTMLButtonElement>('button',{name});
const enabled = async () => screen.findByRole('button',{name:'Enable command requests'});

test('a draft uses the selected project and requires separate approval for local commands', async () => {
  const {actions,answers,defaults} = flow('#/?project=b');
  const input = await screen.findByRole('textbox',{name:'Task description'});
  await userEvent.type(input,'Do not send');
  await userEvent.click(button('Permissions, Read only'));
  expect(screen.getAllByRole('menuitemradio')).toHaveLength(2);
  expect(actions).toHaveLength(0);
  await userEvent.keyboard('{End}{Enter}');
  await screen.findByText('Allow requests to run local commands?');
  expect(screen.getByText(/access files outside the project/)).toBeTruthy();
  expect(screen.queryByRole('dialog')).toBeNull();
  expect(actions).toHaveLength(0);
  await userEvent.click(button('Review and enable'));
  await enabled();
  expect(screen.getByText('/examples/B')).toBeTruthy();
  expect(actions.at(-1)).toEqual({type:'finishSetup',project:'b',readOnly:false,revision:'current'});
  await userEvent.keyboard('{Escape}');
  await screen.findByText(/Local commands were not enabled/);
  expect(defaults().startup).toBe('readOnly');
  expect(answers).toEqual([false]);
  await userEvent.click(button('Review and enable'));
  await userEvent.click(await enabled());
  await screen.findByRole('button',{name:'Permissions, Ask for approval'});
  expect(location.hash).toBe('#/?project=b');
  expect(screen.getByDisplayValue('Do not send')).toBeTruthy();
  expect(answers).toEqual([false,true]);
  expect(defaults()).toMatchObject({startup:'local',mode:'read'});
  await userEvent.click(button('Permissions, Ask for approval'));
  await userEvent.click(screen.getByRole('menuitemradio',{name:'Read only'}));
  await userEvent.click(button('Permissions, Read only'));
  await userEvent.click(screen.getByRole('menuitemradio',{name:'Ask for approval'}));
  expect(actions).toHaveLength(2);
  location.hash = '#/?project=a';
  await screen.findByRole('button',{name:'Permissions, Read only'});
  expect(screen.queryByDisplayValue('Do not send')).toBeNull();
});

test('leaving local access unchanged keeps the draft, performs no writes and never sends', async () => {
  const {actions} = flow('#/?project=b');
  await userEvent.type(await screen.findByRole('textbox',{name:'Task description'}),'Unsent');
  await userEvent.click(button('Permissions, Read only'));
  await userEvent.click(screen.getByRole('menuitemradio',{name:'Ask for approval'}));
  await screen.findByText('Allow requests to run local commands?');
  await userEvent.click(button('Stay read-only'));
  await screen.findByDisplayValue('Unsent');
  expect(button('Permissions, Read only')).toBeTruthy();
  expect(actions).toEqual([]);
});

test('only selecting the default in Settings requests a host-confirmed change to new chats', async () => {
  const {actions,defaults} = flow('#/settings/model?project=b');
  await userEvent.selectOptions(await screen.findByRole('combobox',{name:'Permissions'}),'each');
  await screen.findByText('Allow requests to run local commands?');
  await userEvent.click(button('Review and enable'));
  const approve = await enabled();
  expect(screen.getByRole('dialog').textContent).toContain('by default for new native chats');
  expect(defaults().mode).toBe('read');
  await userEvent.click(approve);
  expect(actions).toEqual([{type:'finishSetup',project:'b',readOnly:false,revision:'current',setDefault:true}]);
  await waitFor(() => expect(screen.getByRole<HTMLSelectElement>('combobox',{name:'Permissions'}).value).toBe('each'));
  expect(location.hash).toBe('#/settings/model?project=b');
  await userEvent.click(screen.getByText('Advanced settings'));
  await userEvent.click(screen.getByRole('link',{name:'Local command access'}));
  await screen.findByText('Allow requests to run local commands?');
  await userEvent.click(screen.getByRole('link',{name:'Go back'}));
  await screen.findByRole('combobox',{name:'Permissions'});
  expect(location.hash).toBe('#/settings/model?project=b');
  expect(actions).toHaveLength(1);
});

test('file review needs its own live decision and keeps the draft', async () => {
  const {actions, answers, defaults} = flow('#/?project=b');
  await userEvent.type(await screen.findByRole('textbox', {name:'Task description'}), 'Keep this draft');
  await userEvent.click(button('Permissions, Read only'));
  await userEvent.click(screen.getByRole('menuitemradio', {name:'Ask for approval'}));
  await screen.findByText('Allow requests to run local commands?');
  await userEvent.click(button('Review edits only'));
  const allow = await screen.findByRole('button', {name:'Allow file reviews'});
  expect(screen.getByRole('dialog').textContent).toContain('Commands, verification and external workers stay off');
  expect(screen.queryByRole('button', {name:'Enable command requests'})).toBeNull();
  expect(defaults().startup).toBe('readOnly');
  expect(allow).toBeTruthy();
  await userEvent.keyboard('{Escape}');
  await screen.findByText(/File review was declined/);
  expect(defaults().startup).toBe('readOnly');
  await userEvent.click(button('Review edits only'));
  await userEvent.click(await screen.findByRole('button', {name:'Allow file reviews'}));
  await screen.findByRole('button', {name:'Permissions, Review edits only'});
  expect(screen.getByDisplayValue('Keep this draft')).toBeTruthy();
  expect(screen.getByText(/Commands and checks are disabled/)).toBeTruthy();
  expect(defaults()).toMatchObject({startup:'fileReview',mode:'read'});
  expect(answers).toEqual([false,true]);
  expect(actions.map(action => action.type)).toEqual(['reviewFiles','reviewFiles']);
  expect(actions.at(-1)).toEqual({type:'reviewFiles',project:'b',revision:'current',setDefault:false});
});
