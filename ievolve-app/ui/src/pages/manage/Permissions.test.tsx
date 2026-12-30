import { cleanup, render, screen, waitFor } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { afterEach, expect, test, vi } from 'vitest';
import { BackendContext } from '../../backend/context';
import { RuntimeBackend } from '../../backend/runtime';
import { setLanguage } from '../../i18n';
import { connections } from '../native/fixtures';
import { RuntimeApp } from '../../app/RuntimeApp';

afterEach(() => { cleanup(); setLanguage('system'); location.hash = ''; });

function start(page: string, logAvailable = true) {
  setLanguage('en');
  location.hash = '#/manage/' + page;
  const invoke = vi.fn(async (command: string, args: Record<string, unknown>) => {
    if (command === 'act') return {kind: 'done'};
    const {view} = args.request as {view: string};
    return {seq: 0, data: view === 'projects' ? [{id: 'shop', name: 'Shop', available: true, sessions: []}] :
      view === 'preferences' ? {revision:'pref',values:{startup:'checked'}} :
      view === 'nativeConnections' ? connections('shop') :
      view === 'projectSettings' ? {revision:'p',checks:[],instructions:false,folders:[],recall:true,learning:false} :
      view === 'projectAccess' ? {revision: 'seen', policy: 'listed', openai: true, search: false, fetch: false,
        domains: ['tools.example.org'], logAvailable, directoryBytes: 43,
        skills: [{name: 'cart-rule', purpose: '<button>Injected</button>', origin: 'user', usage: 'auto', bytes: 615, path: 'user/skills/cart-rule/SKILL.md'}],
        connections: logAvailable ? [
          {kind: 'mcp', domain: 'tools.example.org', outcome: 'blocked', count: 4},
          {kind: 'openai', domain: 'api.openai.com', outcome: 'attempt', count: 3},
        ] : []} : null};
  });
  render(<BackendContext value={new RuntimeBackend(invoke)}><RuntimeApp/></BackendContext>);
  return (change: object) => waitFor(() => expect(invoke).toHaveBeenCalledWith('act',
    {action: {type: 'manageAccess', project: 'shop', revision: 'seen', change}}));
}

test('skill usage can change without creation or HTML execution', async () => {
  const user = userEvent.setup();
  const sent = start('skills');
  expect(await screen.findByText('<button>Injected</button>')).toBeTruthy();
  expect(screen.queryByRole('button', {name: /write a skill|injected/i})).toBeNull();
  await user.selectOptions(screen.getByRole('combobox', {name: 'cart-rule'}), 'manual');
  await sent({op: 'skill', name: 'cart-rule', usage: 'manual'});
});

test('connection counts keep attempts separate from denials and local clears every grant', async () => {
  const user = userEvent.setup();
  const sent = start('access');
  await user.click(await screen.findByText('Connection history'));
  await user.click(await screen.findByText('Web search and domains'));
  expect(await screen.findByText('4 blocked')).toBeTruthy();
  expect(screen.getByText('3 requests')).toBeTruthy();
  await user.click(screen.getByRole('button', {name: 'This device only'}));
  await sent({op: 'local'});
});

test('an unreadable log never implies there was no traffic', async () => {
  const user = userEvent.setup();
  const sent = start('access', false);
  await user.click(await screen.findByText('Connection history'));
  await user.click(await screen.findByText('Web search and domains'));
  expect(await screen.findByText('Connection history unavailable')).toBeTruthy();
  expect(screen.queryByText('No outbound requests yet')).toBeNull();
  await user.click(screen.getByRole('button', {name: 'Revoke tools.example.org'}));
  await sent({op: 'revokeDomain', domain: 'tools.example.org'});
});
