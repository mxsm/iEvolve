import { cleanup, fireEvent, render, screen, within } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { afterEach, beforeEach, expect, test, vi } from 'vitest';
import { BackendContext } from '../backend/context';
import { SampleBackend } from '../backend/mock/sample';
import { setLanguage } from '../i18n';
import { App } from './App';
import { chordOf, decodeBindings, defaults, storeBindings } from './shortcuts';

beforeEach(() => {
  setLanguage('en');
  vi.stubGlobal('matchMedia', () => Object.assign(new EventTarget(), { matches: false }));
});
afterEach(() => {
  cleanup();
  vi.restoreAllMocks();
  vi.unstubAllGlobals();
  localStorage.clear();
  history.replaceState(null, '', '/');
  setLanguage('system');
});

function open(path: string) {
  history.replaceState(null, '', path);
  render(<BackendContext value={new SampleBackend()}><App/></BackendContext>);
}

test('rejects duplicate or unsafe bindings and ignores IME, repeated and approval keystrokes', () => {
  for (const encoded of ['{', 'null', '{}', '[]',
    JSON.stringify({ ...defaults, newSession: 'Control+Enter' }),
    JSON.stringify({ ...defaults, newSession: 'Control+Z' }),
    JSON.stringify({ ...defaults, terminal: defaults.search }),
  ]) expect(decodeBindings(encoded)).toBe(defaults);
  expect(storeBindings({ ...defaults, search: 'Control+V' })).toBe(false);
  const key = (args: KeyboardEventInit) => chordOf(new KeyboardEvent('keydown', { ctrlKey: true, key: 'n', ...args }));
  for (const args of [{ key: 'Enter' }, { repeat: true }, { isComposing: true }, { altKey: true }, { metaKey: true }]) {
    expect(key(args)).toBeUndefined();
  }
  expect(key({ code: 'Comma', key: '，' })).toBe(defaults.settings);
  expect(key({ code: 'Backquote', key: '·' })).toBe(defaults.terminal);
  expect(key({ shiftKey: true, key: 'k' })).toBe('Control+Shift+K');
});

test('edits navigation chords without firing actions, survives a reload and restores defaults', async () => {
  const user = userEvent.setup();
  open('#/settings/shortcuts');
  const action = await screen.findByRole('button', { name: /Change shortcut for Search sessions/ });
  await user.click(action);
  const dialog = within(screen.getByRole('dialog'));
  const save = dialog.getByRole<HTMLButtonElement>('button', { name: 'Save' });
  await user.keyboard('{Control>}n{/Control}');
  expect(save.disabled).toBe(true);
  expect(dialog.getByRole('status').textContent).toContain('New session');
  await user.keyboard('{Control>}{Enter}{/Control}');
  expect(save.disabled).toBe(true);
  expect(location.hash).toBe('#/settings/shortcuts');
  await user.keyboard('{Control>}{Shift>}j{/Shift}{/Control}');
  expect(save.disabled).toBe(false);
  await user.keyboard('{Enter}');
  expect(document.activeElement).toBe(action);
  expect(screen.queryByRole('dialog')).toBeNull();
  cleanup();
  open('#/');
  await screen.findByRole('textbox', { name: 'Task description' });
  await user.keyboard('{Control>}k{/Control}');
  expect(screen.queryByRole('dialog')).toBeNull();
  await user.keyboard('{Control>}{Shift>}j{/Shift}{/Control}');
  expect(await screen.findByRole('combobox', { name: 'Keywords' })).toBe(document.activeElement);
  await user.keyboard('{Escape}{F1}');
  await user.click(await screen.findByRole('button', { name: 'Restore default shortcuts' }));
  await user.keyboard('{Control>}k{/Control}');
  expect(await screen.findByRole('combobox', { name: 'Keywords' })).toBe(document.activeElement);
});

test('surfaces storage failures, closes key capture without side effects and filters shortcuts', async () => {
  open('#/settings/shortcuts');
  const user = userEvent.setup();
  const field = await screen.findByRole('searchbox');
  await user.type(field, 'ctrl+k');
  expect(screen.getAllByRole('button', { name: /Change shortcut/ })).toHaveLength(1);
  const action = screen.getByRole('button', { name: /Change shortcut/ });
  await user.click(action);
  vi.spyOn(Storage.prototype, 'setItem').mockImplementation(() => { throw new Error('read only'); });
  await user.keyboard('{Control>}m{/Control}{Enter}');
  expect(within(screen.getByRole('dialog')).getByRole('status').textContent).toContain('Unable to save');
  await user.keyboard('{Escape}');
  expect(document.activeElement).toBe(action);
  await user.keyboard('{Control>}b{/Control}');
  expect(screen.getByRole('button', { name: 'Search sessions' }).getAttribute('aria-keyshortcuts')).toBe('Control+K');
  await user.keyboard('{Control>}b{/Control}');
  await user.clear(field);
  await user.type(field, 'unmatched');
  expect(screen.getByText('No matching shortcuts')).toBeTruthy();
});

test('Ctrl+B preserves the draft and a modal blocks terminal, navigation and F1', async () => {
  open('#/session/order');
  const user = userEvent.setup();
  const field = await screen.findByRole('textbox', { name: 'Follow-up message' });
  await user.type(field, 'Draft');
  await user.keyboard('{Control>}b{/Control}');
  expect(screen.queryByRole('navigation', { name: 'Sidebar' })).toBeNull();
  expect(screen.getByDisplayValue('Draft')).toBe(field);
  await user.keyboard('{Control>}k{/Control}');
  const search = screen.getByRole('combobox', { name: 'Keywords' });
  fireEvent.keyDown(search, { key: '`', code: 'Backquote', ctrlKey: true });
  await user.keyboard('{F1}{Control>}b{/Control}');
  expect(location.hash).toBe('#/session/order');
  expect(screen.queryByRole('navigation', { name: 'Sidebar' })).toBeNull();
  expect(screen.getByRole('complementary', { name: 'Summary' })).toBeTruthy();
  expect(screen.getByRole('button', { name: 'Changes' })).toBeTruthy();
  expect(screen.queryByRole('tab', { name: 'Terminal', selected: true })).toBeNull();
  await user.keyboard('{Escape}');
  expect(screen.getByDisplayValue('Draft')).toBe(field);
  fireEvent.keyDown(field, { key: '`', code: 'Backquote', ctrlKey: true });
  const selected = await screen.findByRole('tab', { name: 'Terminal', selected: true });
  field.focus();
  fireEvent.keyDown(field, { key: '`', code: 'Backquote', ctrlKey: true });
  expect(document.activeElement).toBe(selected);
});
