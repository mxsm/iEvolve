import { act, cleanup, fireEvent, render, screen, waitFor } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { afterEach, expect, test } from 'vitest';
import { RuntimeApp } from '../../app/RuntimeApp';
import { BackendContext } from '../../backend/context';
import { RuntimeBackend } from '../../backend/runtime';
import type { Action, ModelChoice } from '../../domain/generated';
import { setLanguage } from '../../i18n';
import { connections, status } from '../native/fixtures';
import { Drafts } from './drafts';

afterEach(() => { cleanup(); history.replaceState(null,'','/'); setLanguage('system'); });

type Preview = {project:string; text:string; modelChoice?:ModelChoice};
function deferred<T>() {
  let resolve!: (result:T) => void;
  const promise = new Promise<T>(done => { resolve = done; });
  return {promise,resolve};
}
const saved = { model:'gpt-6.1-terra', effort:'medium' };
const ds = { model:'deepseek-flash', effort:'high' };

function mount(initial = saved) {
  location.hash = '#/?project=a';
  setLanguage('en');
  const actions: Action[] = [];
  const reads: Preview[] = [];
  const state = {
    defaults:initial, connected:false, decline:false, key:false, version:'v1',
    waitForPreview:async (_query:Preview) => {},
    start:async ():Promise<unknown> => ({kind:'stale'}),
    replace:undefined as Partial<ModelChoice> | undefined,
  };
  const backend = new RuntimeBackend(async (command, args) => {
    if (command === 'act') {
      const action = args.action as Action;
      actions.push(action);
      if (action.type === 'start') return state.start();
      if (action.type === 'nativeConnection') {
        if (state.decline) return {kind:'refused',reason:{code:'approval_declined',details:{}}};
        if (action.op === 'grant') state.connected = true;
        if (action.op === 'import') state.key = true;
      }
      return {kind:'done'};
    }
    const {view,args:query} = args.request as {view:string;args:Preview};
    const project = query?.project ?? 'a';
    const catalog = connections(project,undefined,[status('openai'),status('deepseek',project === 'a' && state.connected,state.key)]);
    if (view === 'home') {
      reads.push(query);
      const selected = query.modelChoice ?? state.defaults;
      const data = {...selected,...state.replace,profiles:catalog.profiles,revision:state.version,criteria:[],
        carried:[{kind:'mem',choice:'memory',text:'Project ' + project + ' ' + state.version,note:'example'}],
        executors:[{id:'native'}]};
      await state.waitForPreview(query);
      return {seq:0,data};
    }
    const views:Record<string,unknown> = {
      projects:['a','b'].map(id => ({id,name:id.toUpperCase(),available:true,sessions:[]})),
      preferences:{revision:'prefs',values:{startup:'local',mode:'read',executor:'native',...state.defaults}},
      nativeConnections:catalog,
    };
    return {seq:0,data:views[view] ?? null};
  });
  render(<BackendContext value={backend}><RuntimeApp/></BackendContext>);
  return {actions,reads,state};
}

const button = (name:RegExp|string) => screen.getByRole<HTMLButtonElement>('button',{name});
const input = () => screen.getByRole<HTMLTextAreaElement>('textbox',{name:'Task description'});
const send = () => button('Send task');
const ready = () => waitFor(() => expect(send().disabled).toBe(false));
async function visit(id:string) {
  location.hash = '#/?project=' + id;
  await waitFor(() => expect(document.querySelector('.home-target')?.textContent).toBe(id.toUpperCase()));
}
async function choose() {
  await userEvent.click(button(/^Model and reasoning effort/));
  await userEvent.click(screen.getByRole('radio',{name:'DeepSeek Flash'}));
}
function cannotSend() {
  expect(send().disabled).toBe(true);
  fireEvent.click(send());
  fireEvent.keyDown(input(),{key:'Enter'});
}

test('draft text, selection, plan and context follow a project across settings and default changes', async () => {
  const {state,actions} = mount();
  await visit('a');
  await userEvent.type(input(),'Draft A');
  expect(button('Context and checks').getAttribute('aria-expanded')).toBe('false');
  await userEvent.click(button('Task shortcuts'));
  await userEvent.click(screen.getByRole('menuitemcheckbox',{name:'Plan first'}));
  await userEvent.click(button('Context and checks'));
  await userEvent.click(await screen.findByRole('checkbox',{name:'Project a v1'}));
  await userEvent.click(button('Context and checks'));
  input().focus();
  input().setSelectionRange(1,4);
  fireEvent.select(input());
  await visit('b');
  expect(input().value).toBe('');
  expect(screen.queryByText('Plan first')).toBeNull();
  await userEvent.type(input(),'Other project');
  await visit('a');
  expect(input().value).toBe('Draft A');
  expect([input().selectionStart,input().selectionEnd]).toEqual([1,4]);
  expect(button(/^Plan first is on/)).toBeTruthy();
  location.hash = '#/settings/general?project=a';
  await screen.findByRole('heading',{name:'General',level:1});
  state.defaults = ds;
  await visit('a');
  await ready();
  await userEvent.click(button('Context and checks'));
  expect(screen.getByRole<HTMLInputElement>('checkbox',{name:'Project a v1'}).checked).toBe(false);
  await userEvent.click(send());
  expect(actions).toEqual([{type:'start',who:'native',mode:'read',project:'a',plan:true,text:'Draft A',
    selection:{revision:'v1',omit:['memory']},modelChoice:saved}]);
  await visit('b');
  expect(input().value).toBe('Other project');
});

test('a cancelled connection keeps the original model and a completed one changes only this draft', async () => {
  const {state,actions} = mount();
  await visit('a');
  await userEvent.type(input(),'Before connecting');
  await ready();
  state.decline = true;
  await choose();
  await screen.findByText(/Cancelled. Completed steps/);
  await userEvent.keyboard('{Escape}');
  expect(input().value).toBe('Before connecting');
  expect(button(/^Model and reasoning effort/).textContent).toContain('Terra');
  state.decline = false;
  await choose();
  await screen.findByText('Connection updated.');
  await userEvent.keyboard('{Escape}');
  await ready();
  expect(actions.map(a => a.type === 'nativeConnection' ? a.op : a.type)).toEqual(['grant','grant','import']);
  await visit('b');
  await screen.findByRole('button',{name:/Model and reasoning effort.*Terra/});
  await visit('a');
  await ready();
  await userEvent.click(send());
  expect(actions.at(-1)).toMatchObject({type:'start',project:'a',modelChoice:ds,text:'Before connecting'});
});

test('old, incomplete and mismatched previews cannot enable Enter or send, even when the prompt returns to A', async () => {
  const {state,actions,reads} = mount();
  await visit('a');
  fireEvent.change(input(),{target:{value:'A'}});
  await ready();
  const late = deferred<void>();
  state.waitForPreview = async q => { if (q.text === 'B') await late.promise; };
  fireEvent.change(input(),{target:{value:'B'}});
  cannotSend();
  await waitFor(() => expect(reads.at(-1)?.text).toBe('B'));
  state.replace = {effort:undefined};
  fireEvent.change(input(),{target:{value:'A'}});
  cannotSend();
  await screen.findByText(/preview used a different/);
  await act(async () => { late.resolve(); });
  cannotSend();
  state.replace = {model:ds.model};
  fireEvent.change(input(),{target:{value:'C'}});
  await screen.findByText(/preview used a different/);
  cannotSend();
  expect(actions).toEqual([]);
  state.replace = undefined;
  fireEvent.change(input(),{target:{value:'D'}});
  await ready();
  state.version = 'v2';
  await userEvent.click(send());
  await screen.findByText('Project a v2');
  cannotSend();
  expect(actions).toHaveLength(1);
  await userEvent.click(button(/reviewed the changes/));
  await ready();
  fireEvent.keyDown(input(),{key:'Enter'});
  expect(actions.at(-1)).toMatchObject({type:'start',selection:{revision:'v2',omit:[]}});
});

test('a delayed start locks one draft and its success cannot redirect a different project', async () => {
  const {state,actions} = mount();
  const task = deferred<unknown>();
  state.start = () => task.promise;
  await visit('a');
  await userEvent.type(input(),'First');
  await ready();
  fireEvent.keyDown(input(),{key:'Enter'});
  cannotSend();
  await visit('b');
  await userEvent.type(input(),'Second');
  await visit('a');
  expect(input().readOnly).toBe(true);
  cannotSend();
  await visit('b');
  await act(async () => task.resolve({kind:'done',session:'one'}));
  expect(actions).toHaveLength(1);
  expect(location.hash).toBe('#/?project=b');
  expect(input().value).toBe('Second');
  await visit('a');
  expect(input().value).toBe('');
});

test('an unsupported saved model requires an explicit cloud choice and can never send by fallback', async () => {
  const {actions} = mount({model:'legacy-local',effort:'none'});
  await visit('a');
  await userEvent.type(input(),'Keep local until selected');
  await screen.findByText('Choose a supported model for this draft.');
  cannotSend();
  await userEvent.click(button(/Model and reasoning effort.*Choose model/));
  expect(screen.getAllByRole('radio')).toHaveLength(2);
  expect(screen.queryByRole('radio',{checked:true})).toBeNull();
  await userEvent.keyboard('{End}{Escape}');
  expect(actions).toEqual([]);
  cannotSend();
  await userEvent.click(button(/Model and reasoning effort.*Choose model/));
  await userEvent.click(screen.getByRole('radio',{name:'GPT-6.1 Terra'}));
  await userEvent.keyboard('{Escape}');
  await ready();
  await userEvent.click(send());
  expect(actions).toEqual([expect.objectContaining({type:'start',modelChoice:saved})]);
});

test('a forgotten project cannot be restored by a late refusal', () => {
  const book = new Drafts();
  const finish = book.begin('a',{who:'native',plan:false,mode:'read',text:'old draft',omit:[]});
  book.forget('a');
  expect(finish?.('failed')).toBe(false);
  expect(book.read('a')).toBeUndefined();
});

test('the permission page opens the same draft as a native read-only task without saving defaults', async () => {
  const {actions} = mount();
  await visit('a');
  await userEvent.type(input(), 'Check the project');
  await userEvent.click(document.querySelector('.draft-permission')!);
  await userEvent.click(screen.getByRole('menuitemradio', {name:'Ask for approval'}));
  location.hash = '#/manage/access?project=a';
  await userEvent.click(await screen.findByRole('link',{name:/Read-only session/}));
  await screen.findByRole('textbox', {name:'Task description'});
  expect(input().value).toBe('Check the project');
  await ready();
  await userEvent.click(send());
  expect(actions).toHaveLength(1);
  expect(actions[0]).toMatchObject({type:'start',project:'a',text:'Check the project',mode:'read',who:'native'});
});
