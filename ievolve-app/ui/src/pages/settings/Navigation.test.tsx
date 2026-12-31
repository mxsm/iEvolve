import { cleanup, render, screen, waitFor, within } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { afterEach, expect, test } from 'vitest';
import { RuntimeApp } from '../../app/RuntimeApp';
import { BackendContext } from '../../backend/context';
import { RuntimeBackend } from '../../backend/runtime';
import type { Action, UserPreferences } from '../../domain/generated';
import { setLanguage } from '../../i18n';
import { connections, status } from '../native/fixtures';

afterEach(() => { cleanup(); location.hash = ''; setLanguage('system'); });

function start(path:string, foldersNeedReview = false) {
  location.hash = path;
  setLanguage('en');
  const actions:Action[] = [];
  let prefs: UserPreferences = {updateProject:null,startup:'local',model:'gpt-6.1-terra',effort:'medium',mode:'read',executor:'native',maxMicros:null,
    queue:false,modifiedEnter:false,theme:'dark',size:100,reduceMotion:false,closeToTray:true,
    notifyApproval:true,notifyCompletion:true,notifyFailure:true};
  const grants = {a:true,b:false};
  const learning = {a:false,b:false};
  const backend = new RuntimeBackend(async (command, args) => {
    if (command === 'act') {
      const action = args.action as Action;
      actions.push(action);
      if (action.type === 'configure') prefs = {...prefs,...action.values};
      if (action.type === 'nativeConnection') grants[action.project as 'a'|'b'] = action.op === 'grant';
      if (action.type === 'projectSetting' && action.change.op === 'learning') {
        learning[action.project as 'a'|'b'] = action.change.enabled;
      }
      return {kind:'done'};
    }
    const request = args.request as {view:string; args?:{project:'a'|'b'}};
    const key = request.args?.project ?? 'a';
    const a = key === 'a';
    const data:Record<string,unknown> = {
      projects:['a','b'].map(id => ({id,name:id.toUpperCase(),available:true,sessions:[]})),
      preferences:{revision:'prefs',values:prefs},
      projectAccess:{revision:'grant-' + key,policy:'listed',openai:a,deepseek:grants[key],domains:[key+'.test'],
        search:false,connections:[],logAvailable:true},
      nativeConnections:connections(key,undefined,[status('openai',a,true),status('deepseek',grants[key],true)]),
      projectSettings:{revision:'requirements-' + key,checks:[key+'-check'],instructions:a,folders:['/usr/shared'],foldersNeedReview,
        recall:a,learning:learning[key]},
      updates:{configured:true,authorized:false,enabled:false,current:'1'},
      userData:{directory:'profile',bytes:'7'},
      home:{revision:'preview',model:'gpt-6.1-terra',effort:'medium',criteria:[],carried:[]},
    };
    return {seq:0,data:data[request.view] ?? null};
  });
  render(<BackendContext value={backend}><RuntimeApp/></BackendContext>);
  return actions;
}
const nav = () => within(screen.getByRole('navigation',{name:'Settings'}));
const visit = async (name:string) => {
  await userEvent.click(nav().getByRole('link',{name}));
  await screen.findByRole('heading',{name,level:1});
};
const select = async (id:string) => {
  await userEvent.selectOptions(await screen.findByRole('combobox',{name:'Project'}),id);
  await waitFor(() => expect(location.hash).toContain('project=' + id));
};

test('access, settings and tool pages keep their own routes and follow the selected project', async () => {
  const actions = start('#/manage/access?project=b');
  const read = await screen.findByRole('link', { name: /Read-only session/ });
  expect(read.getAttribute('href')).toBe('#/?project=b&scene=readonly');
  expect(location.hash).toBe('#/manage/access?project=b');
  expect(nav().getByRole('link',{name:'Permissions & sharing'}).getAttribute('aria-current')).toBe('page');
  expect(screen.getByRole('link',{name:/Run local commands/}).getAttribute('href')).toContain('source=permissions');
  expect(screen.queryByText('b-check')).toBeNull();
  await visit('Project settings');
  await screen.findByText('b-check');
  expect(location.hash).toBe('#/settings/project?project=b');
  expect(screen.queryByText('a-check')).toBeNull();
  const items = nav().getAllByRole('link');
  expect(items).toHaveLength(13);
  for (const link of items) expect(link.getAttribute('href')).toContain('project=b');
  expect(screen.getAllByText('Not allowed')).toHaveLength(2);
  await select('a');
  await screen.findByText('a-check');
  expect(screen.queryByText('b-check')).toBeNull();
  expect(screen.getAllByText('Allowed')).toHaveLength(2);
  const disclosure = screen.getByText('DeepSeek');
  await userEvent.click(disclosure);
  await userEvent.click(within(disclosure.closest('details')!).getByRole('button',{name:'Revoke project access'}));
  expect(actions).toEqual([{type:'nativeConnection',provider:'deepseek',op:'revoke',revision:'connections',project:'a'}]);
  await visit('Models and services');
  expect(await screen.findByText('Permission needed')).toBeTruthy();
  expect(screen.getByText('Configured')).toBeTruthy();
  await visit('Learning & memory');
  const learn = await screen.findByRole<HTMLInputElement>('checkbox',{name:'Learn from tasks'});
  expect(learn.checked).toBe(false);
  await userEvent.click(learn);
  expect(actions.at(-1)).toMatchObject({project:'a',revision:'requirements-a',change:{op:'learning',enabled:true}});
  await select('b');
  expect((await screen.findByRole<HTMLInputElement>('checkbox',{name:'Learn from tasks'})).checked).toBe(false);
  expect(screen.getByRole<HTMLInputElement>('checkbox',{name:/Recall project/}).checked).toBe(false);
  await visit('General');
  await userEvent.selectOptions(screen.getByRole('combobox',{name:'Send with'}),'modified');
  expect(actions.at(-1)).toMatchObject({type:'configure',values:{modifiedEnter:true,mode:'read'}});
  await visit('Appearance & notifications');
  await userEvent.click(screen.getByRole('button', { name: 'Light' }));
  await waitFor(() => expect(document.documentElement.dataset.theme).toBe('light'));
  await userEvent.click(screen.getByRole('checkbox',{name:'Reduce motion'}));
  expect(document.documentElement.dataset.calm).toBe('true');
  await visit('Data & updates');
  expect((await screen.findByRole('link',{name:'Review project permissions'})).getAttribute('href')).toBe('#/settings/project?project=b');
  expect(nav().getByRole('link',{name:'Back to workspace'}).getAttribute('href')).toBe('#/?project=b');
});

test('stale tool folders require review and submit Windows paths unchanged', async () => {
  const actions = start('#/settings/project?project=a',true);
  expect(await screen.findByText('Review required')).toBeTruthy();
  await userEvent.click(screen.getByText('Read-only dependency folders'));
  expect(screen.getByRole('alert').textContent).toContain('Commands are disabled');
  const field = screen.getByRole('textbox',{name:/tool folders/});
  const path = 'C:\\Program Files\\Git';
  await userEvent.clear(field);
  await userEvent.type(field,path);
  expect(actions).toEqual([]);
  await userEvent.click(screen.getByRole('button',{name:'Review folders'}));
  expect(actions).toEqual([{type:'projectSetting',project:'a',revision:'requirements-a',
    change:{op:'folders',paths:[path]}}]);
});

test('network and directory drafts cannot cross project boundaries', async () => {
  const actions = start('#/settings/project?project=a');
  await userEvent.click(await screen.findByText('Web search and domains'));
  await userEvent.type(screen.getByRole('textbox',{name:/Exact domains/}),'{Enter}new.test');
  await userEvent.click(screen.getByText('Read-only dependency folders'));
  await userEvent.type(screen.getByRole('textbox',{name:/tool folders/}),'{Enter}/opt/tmp');
  await select('b');
  await screen.findByText('b-check');
  expect(screen.queryByDisplayValue(/new.test|\/opt\/tmp/)).toBeNull();
  expect(actions).toEqual([]);
  await userEvent.click(screen.getByText('Web search and domains'));
  await userEvent.click(screen.getByRole('button',{name:'Review selected destinations'}));
  expect(actions).toEqual([{type:'manageAccess',project:'b',revision:'grant-b',
    change:{op:'selected',openai:false,search:false,domains:['b.test']}}]);
  expect(screen.getByRole<HTMLInputElement>('checkbox',{name:'Allow approved web searches'}).disabled).toBe(true);
});

test('category navigation supports arrow keys, Home and End without saving', async () => {
  const actions = start('#/settings/general');
  const first = await screen.findByRole('link',{name:'General'});
  first.focus();
  await userEvent.keyboard('{End}');
  expect(document.activeElement).toBe(nav().getByRole('link',{name:'Permissions & sharing'}));
  await userEvent.keyboard('{Home}{ArrowRight}{ArrowRight}{Enter}');
  await screen.findByRole('heading',{level:1,name:'Models and services'});
  expect(actions).toEqual([]);
});
