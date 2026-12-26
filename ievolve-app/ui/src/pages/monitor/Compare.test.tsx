import { act, cleanup, render, screen, within } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { afterEach, expect, test } from 'vitest';
import { BackendContext } from '../../backend/context';
import { SampleBackend } from '../../backend/mock/sample';
import { setLanguage } from '../../i18n';
import { Compare } from './Compare';

afterEach(() => { cleanup(); setLanguage('system'); });

test('differences precede shared results and a keyboard choice settles the pending task', async () => {
  const backend = new SampleBackend();
  const { data } = await backend.load('overview', {});
  render(<BackendContext value={backend}><Compare/></BackendContext>);
  const options = await screen.findByRole('region', { name: '结果差异' });
  expect(options.compareDocumentPosition(screen.getByText('相同的地方')) & Node.DOCUMENT_POSITION_FOLLOWING).toBeTruthy();
  const buttons = within(options).getAllByRole('button');
  expect(buttons.length).toBeGreaterThan(1);
  buttons[0]!.focus();
  await userEvent.keyboard('{Enter}');
  await screen.findByText(/已移出待决定列表/);
  expect(buttons.every(button => button.hasAttribute('disabled'))).toBe(true);
  expect((await backend.load('overview', {})).data.waiting).toBe(data.waiting - 1);
});

test('comparison localizes meter descriptions and selection without changing code', async () => {
  const backend = new SampleBackend();
  render(<BackendContext value={backend}><Compare/></BackendContext>);
  const card = within(await screen.findByRole('article', { name: 'Codex' }));
  const code = card.getByRole('region', { name: 'Codex 的关键改动' }).textContent;
  const native = within(screen.getByRole('article', { name: '原生内核' })).getByRole('button');
  native.focus();
  act(() => setLanguage('en'));
  expect(await screen.findByRole('button', { name: 'Choose Native kernel' })).toBe(native);
  expect(document.activeElement).toBe(native);
  expect(card.getByRole('region', { name: 'Key changes by Codex' }).textContent).toBe(code);
  expect(card.getByRole('meter', { name: 'Peak memory' }).getAttribute('aria-valuetext')).toBe('1.6 GB, limit 2 GB');
  card.getByRole('button', { name: 'Choose Codex' }).focus();
  await userEvent.keyboard('{Enter}');
  await screen.findByText(/Selected the result from Codex/);
  act(() => setLanguage('zh-CN'));
  expect(card.getByRole('button', { name: '已选 Codex' }).hasAttribute('disabled')).toBe(true);
  expect(screen.getByText(/已选用 Codex 的结果/)).toBeTruthy();
});
