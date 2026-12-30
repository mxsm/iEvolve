import { cleanup, render, screen, waitFor } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { afterEach, expect, test, vi } from 'vitest';
import { BackendContext } from '../../backend/context';
import { RuntimeBackend } from '../../backend/runtime';
import { setLanguage } from '../../i18n';
import { RuntimeApp } from '../../app/RuntimeApp';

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

test.each(['wsl','bubblewrap','python','inconclusive'])('missing %s cannot authorize normal tasks or key import', async missing => {
  const invoke=open(null,missing);
  await screen.findByText('Sandbox unavailable. Do not run commands.');
  expect(screen.queryByRole('button',{name:/Import OpenAI/})).toBeNull();
  expect(screen.queryByRole('checkbox',{name:/learn/i})).toBeNull();
  expect(screen.getByRole('button',{name:'Start'}).hasAttribute('disabled')).toBe(true);
  await userEvent.click(screen.getByRole('button',{name:'Use read-only mode'}));
  await waitFor(()=>expect(invoke).toHaveBeenCalledWith('act',{action:{type:'finishSetup',revision:'r',project:'cart',readOnly:true}}));
  expect(invoke.mock.calls.filter(([cmd])=>cmd==='act').map(([,a])=>a.action)).toEqual([
    {type:'inspectSandbox'},expect.objectContaining({type:'finishSetup'})]);
});

test('one unblocked probe or a missing result cannot appear ready',async()=>{
  for(const flags of [[true,true,false,true],[true,true,true]]) {
    open(flags,null);
    await screen.findByText('Sandbox unavailable. Do not run commands.');
    expect(screen.queryByText('All sandbox checks passed')).toBeNull();
    expect(screen.getByRole('button',{name:'Start'}).hasAttribute('disabled')).toBe(true);
    cleanup();
  }
});
