import { cleanup, fireEvent, render, screen, waitFor } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { afterEach, expect, test, vi } from 'vitest';
import { BackendContext } from '../../backend/context';
import { RuntimeBackend } from '../../backend/runtime';
import { setLanguage } from '../../i18n';
import { connections } from '../native/fixtures';
import { contextPrompt } from './Context';
import { Drafts } from './drafts';
import { Home } from './Home';

afterEach(() => {
  cleanup();
  localStorage.removeItem('ievolve.skillSuggestions.a');
  setLanguage('system');
  history.replaceState(null, '', '/');
});

function setup() {
  setLanguage('en');
  const previews: string[] = [];
  const lists: string[] = [];
  const backend = new RuntimeBackend(async (command, params) => {
    if (command === 'act') return { kind: 'stale' };
    const { view, args } = params.request as { view: string; args: { text: string; project: string; files?: boolean } };
    if (view === 'home') {
      previews.push(args.text);
      return { seq: 1, data: { revision:'preview', model:'gpt-6.1-terra', effort:'medium', criteria:[], carried:[] } };
    }
    if (view === 'nativeConnections') return { seq: 1, data: connections(args.project) };
    if (view === 'composer') {
      if (args.files) lists.push(args.project);
      return { seq: 1, data: { branch:'fix/session-switch', limited:false,
        files: args.files ? ['src/main.ts', 'src/main.test.ts', 'docs/test plan.md', 'one.png'] : [] } };
    }
    if (view === 'projectAccess') return { seq: 1, data: { skills: [
      { name: 'review', usage: 'manual', purpose: 'Review the diff' },
      { name: 'hidden', usage: 'off', purpose: 'Disabled' },
    ] } };
    return { seq: 1, data: [] };
  });
  const start = vi.spyOn(backend, 'act');
  const drafts = new Drafts();
  const projects = [{ id:'a', name:'One', sessions:[{ id:'first', name:'Previous', status:'done' as const }] },
    { id:'b', name:'Two', sessions:[] }];
  const page = (project: string) => <BackendContext value={backend}>
    <Home key={project} project={project} projects={projects} live drafts={drafts}/>
  </BackendContext>;
  const { rerender } = render(page('a'));
  return { user: userEvent.setup(), previews, lists, start, go: (project: string) => rerender(page(project)) };
}

const input = () => screen.getByRole<HTMLTextAreaElement>('textbox', { name: 'Task description' });
const send = () => screen.getByRole<HTMLButtonElement>('button', { name: 'Send task' });
const button = (name: RegExp | string) => screen.getByRole('button', { name });
const ready = () => waitFor(() => expect(send().disabled).toBe(false));

test('files are loaded only on request and changing workspaces never checks out a branch', async () => {
  const { user, lists, start } = setup();
  await user.click(await screen.findByRole('button', { name: /Current branch fix\/session-switch/ }));
  expect(lists).toEqual([]);
  await user.keyboard('{Escape}');
  const resume = screen.getByRole('link', { name: /Continue where you left off Previous/ });
  expect(resume.getAttribute('href')).toBe('#/session/first');
  await user.click(button('Task shortcuts'));
  await user.click(screen.getByRole('menuitem', { name: /Add project files/ }));
  const search = screen.getByRole('combobox', { name: 'Add project files' });
  await user.type(search, 'main');
  await user.keyboard('{Enter}{ArrowDown}{Enter}');
  expect(screen.getAllByRole('option', { selected: true })).toHaveLength(2);
  await user.keyboard('{Escape}');
  expect(screen.queryByRole('button', { name: /Remove src/ })).toBeNull();
  expect(lists).toEqual(['a']);
  expect(start).not.toHaveBeenCalled();
});

test('file and skill chips share one reviewed request and stay in their own draft', async () => {
  const { user, previews, start, lists, go } = setup();
  await user.type(input(), 'Review @main');
  await screen.findByRole('option', { name: /main.test.ts/ });
  await user.keyboard('{ArrowDown}{Enter}');
  expect(input().value).toBe('Review ');
  expect(input().selectionStart).toBe(7);
  expect(button('Remove src/main.test.ts')).toBeTruthy();
  await user.keyboard('/rev');
  await screen.findByRole('option', { name: /review/ });
  await user.keyboard('{Enter}');
  expect(button('Remove /review')).toBeTruthy();
  expect(start).not.toHaveBeenCalled();
  go('b');
  expect(input().value).toBe('');
  expect(screen.queryByRole('button', { name: /Remove/ })).toBeNull();
  go('a');
  expect(input().value).toBe('Review ');
  expect(lists).toEqual(['a']);
  await ready();
  const text = '/review Review\n@src/main.test.ts';
  expect(previews.at(-1)).toBe(text);
  await user.click(send());
  expect(start).toHaveBeenCalledExactlyOnceWith(expect.objectContaining({ text, project:'a' }));
  await screen.findByRole('alert');
  expect(button('Remove /review')).toBeTruthy();
  expect(send().disabled).toBe(true);
});

test('the dialog stages one enabled skill and files with spaces, and removal updates the preview', async () => {
  const { user, previews, start } = setup();
  await user.type(input(), 'Explain');
  await user.click(button('Browse project skills'));
  await user.click(await screen.findByRole('option', { name: /review/ }));
  expect(screen.queryByText('/hidden')).toBeNull();
  await user.click(button('Done'));
  expect(document.activeElement).toBe(input());
  await user.click(button('Task shortcuts'));
  await user.click(screen.getByRole('menuitem', { name: /Add project files/ }));
  await user.click(await screen.findByRole('option', { name: /test plan/ }));
  await user.click(button('Done'));
  await ready();
  expect(previews.at(-1)).toBe('/review Explain\n@"docs/test plan.md"');
  await user.click(button('Remove docs/test plan.md'));
  await user.click(button('Remove /review'));
  await ready();
  expect(previews.at(-1)).toBe('Explain');
  expect(start).not.toHaveBeenCalled();
});

test('paste does not start a file search or allow an image attachment on the first turn', async () => {
  const { user, start, lists } = setup();
  await user.click(input());
  await user.paste('Check @one.png');
  await user.keyboard(' now');
  expect(lists).toEqual([]);
  await ready();
  await user.click(send());
  expect(start).toHaveBeenCalledExactlyOnceWith(expect.objectContaining({ text:'Check @one.png now', pasted:true }));
});

test('Escape preserves literal paths, IME and email do not open suggestions or send', async () => {
  const { user, start, lists } = setup();
  await user.type(input(), 'email@example.test https://example.test');
  fireEvent.compositionStart(input());
  fireEvent.change(input(), {target:{value:'Inspect @'}});
  fireEvent.keyDown(input(), {key:'Enter', isComposing:true});
  fireEvent.compositionEnd(input());
  expect(lists).toEqual([]);
  await user.clear(input());
  await user.type(input(), 'Inspect /review');
  await screen.findByRole('listbox');
  await user.keyboard('{Escape}');
  expect(input().value).toBe('Inspect /review');
  expect(screen.queryByRole('listbox')).toBeNull();
  expect(start).not.toHaveBeenCalled();
  expect(contextPrompt('', {skill:'review',files:['one.png']})).toBe('');
});

test('disabling slash suggestions affects only this project and leaves manual selection available', async () => {
  localStorage.setItem('ievolve.skillSuggestions.a', 'off');
  const { user, go } = setup();
  await user.type(input(), '/rev');
  expect(screen.queryByRole('listbox')).toBeNull();
  await user.click(button('Browse project skills'));
  expect(await screen.findByRole('option', { name: /review/ })).toBeTruthy();
  await user.keyboard('{Escape}');
  go('b');
  await user.type(input(), '/rev');
  expect(await screen.findByRole('option', { name: /review/ })).toBeTruthy();
});
