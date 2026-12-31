import { cleanup, render, screen, waitFor } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { afterEach, expect, test, vi } from 'vitest';
import { BackendContext } from '../../backend/context';
import { RuntimeBackend } from '../../backend/runtime';
import { setLanguage } from '../../i18n';
import { cloudProfile, connections } from '../native/fixtures';
import { RuntimeApp } from '../../app/RuntimeApp';

afterEach(() => { cleanup(); setLanguage('system'); location.hash = ''; });

const values = {model:'gpt-6-luna', effort:'none', maxMicros:null, executor:'native', mode:'read', modifiedEnter:true,
  queue:false, closeToTray:true, notifyApproval:true, notifyCompletion:true, notifyFailure:true,
  theme:'system', size:100, reduceMotion:false};

function start(page: string, allowImport: boolean, authorized = false, model = values.model) {
  setLanguage('en');
  location.hash = page;
  const invoke = vi.fn(async (command: string, args: Record<string, unknown>) => {
    if (command === 'act') return {kind:'done'};
    const {view} = args.request as {view:string};
    const data: Record<string, unknown> = {
      projects:[{id:'shop', name:'Shop', available:true, sessions:[]}],
      preferences:{revision:'user', values:{...values, model}},
      updates:{configured:true,authorized,enabled:true,current:'0.1.0',available:'0.1.1',failed:false},
      nativeConnections:connections('shop', [cloudProfile('gpt-6-luna')]),
      home:{model,effort:'none',carried:[],criteria:[],revision:'home'},
      userData:{directory:'data', bytes:'800', available:true, importedAt:null,
        profiles:[{name:'gpt-6-luna', efforts:['none','low'], context:'1050000', tools:true, images:true, destination:'openai', results:null}]},
      projectSettings:{revision:'project', checks:[], instructions:false, folders:[], recall:true, learning:null, allowImport},
    };
    return {seq:0, data:data[view] ?? null};
  });
  render(<BackendContext value={new RuntimeBackend(invoke)}><RuntimeApp/></BackendContext>);
  return invoke;
}

test('an unavailable learning build cannot enable learning or disable recall implicitly',async()=>{
  const invoke=start('#/settings/learning',false);
  const recall=await screen.findByRole('checkbox',{name:/recall/i});
  expect(screen.queryByRole('checkbox',{name:/learn/i})).toBeNull();
  await userEvent.click(recall);
  await waitFor(()=>expect(invoke).toHaveBeenCalledWith('act',{action:{type:'projectSetting',project:'shop',revision:'project',change:{op:'recall',enabled:false}}}));
});

test('plain Enter cannot send when Ctrl+Enter is required',async()=>{
  const invoke=start('#/',false);
  const user=userEvent.setup();
  const draft=await screen.findByRole('textbox',{name:'Task description'});
  await user.type(draft,'hello');
  await waitFor(()=>expect(invoke).toHaveBeenCalledWith('load_view',{request:{view:'home',args:{project:'shop',mode:'read',who:'native',text:'hello'}}}));
  await user.keyboard('{Enter}');
  expect(invoke.mock.calls.some(([cmd])=>cmd==='act')).toBe(false);
  await user.keyboard('{Control>}{Enter}{/Control}');
  await waitFor(()=>expect(invoke.mock.calls.some(([cmd])=>cmd==='act')).toBe(true));
});

test('revoked access still allows disabling checks and never offers to install',async()=>{
  const invoke=start('#/settings/data',false);
  const toggle=await screen.findByRole('checkbox',{name:/check for desktop updates/i});
  expect(screen.queryByRole('button',{name:/install/i})).toBeNull();
  expect(invoke.mock.calls.some(([cmd])=>cmd==='act')).toBe(false);
  await userEvent.click(toggle);
  await waitFor(()=>expect(invoke).toHaveBeenCalledWith('act',{action:{type:'updates',project:'shop',op:'disable'}}));
});

test('installation requests carry no download address, version, signature or path',async()=>{
  const invoke=start('#/settings/data',false,true);
  await userEvent.click(await screen.findByRole('button',{name:/review installation/i}));
  await waitFor(()=>expect(invoke).toHaveBeenCalledWith('act',{action:{type:'updates',project:'shop',op:'install'}}));
});

test('the appearance settings save only the theme and restore the new task', async () => {
  const invoke = start('#/', false);
  const user = userEvent.setup();
  const field = await screen.findByRole('textbox', { name: 'Task description' });
  await user.type(field, 'Keep this draft');
  expect(screen.queryByRole('button', { name: 'Change theme' })).toBeNull();
  await user.click(screen.getByRole('link', { name: 'Settings' }));
  await user.click(await screen.findByRole('link', { name: 'Appearance & notifications' }));
  await user.selectOptions(await screen.findByRole('combobox', { name: 'Theme' }), 'dark');
  expect(invoke).toHaveBeenCalledWith('act', { action: {
    type: 'configure', revision: 'user', values: { ...values, theme: 'dark' },
  } });
  await user.click(screen.getByRole('link', { name: 'Back to workspace' }));
  expect(await screen.findByDisplayValue('Keep this draft')).toBeTruthy();
});
