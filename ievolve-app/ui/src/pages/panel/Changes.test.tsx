import { act, cleanup, render, screen } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { afterEach, expect, test } from 'vitest';
import { BackendContext } from '../../backend/context';
import { SampleBackend } from '../../backend/mock/sample';
import { setLanguage } from '../../i18n';
import { Changes } from './Changes';

afterEach(() => { cleanup(); setLanguage('system'); });

test('each change has a reason and keyboard comments enter the session', async () => {
  const backend = new SampleBackend();
  const { data } = await backend.load('session', { id: 'order' });
  render(<BackendContext value={backend}><Changes session={data} target="diff"/></BackendContext>);
  for (const file of data.files) expect(screen.getAllByText(file.why).length).toBeGreaterThan(0);
  const user = userEvent.setup();
  const [line] = await screen.findAllByTitle('添加行内意见');
  line!.focus();
  await user.keyboard('{Enter}');
  await user.type(screen.getByLabelText('行内意见'), '补充边界条件');
  await user.keyboard('{Control>}{Enter}{/Control}');
  await screen.findByText('已发到对话');
  const updated = await backend.load('session', { id: 'order' });
  expect(JSON.stringify(updated.data.items.at(-1))).toContain('补充边界条件');
});

test('switching languages preserves the open file, selected line, code and inline draft', async () => {
  const backend = new SampleBackend();
  const { data } = await backend.load('session', { id: 'order' });
  const file = data.files[0]!;
  const user = userEvent.setup();
  render(<BackendContext value={backend}><Changes session={{ ...data, files: [file] }} target="diff"/></BackendContext>);
  const line = (await screen.findAllByTitle('添加行内意见'))[0]!;
  const code = line.textContent;
  line.focus();
  await user.keyboard('{Enter}');
  const input = screen.getByRole('textbox', { name: '行内意见' }) as HTMLTextAreaElement;
  const draft = 'Keep 示例 & <tags> intact';
  await user.clear(input);
  await user.keyboard(draft);
  input.setSelectionRange(2, 5);
  act(() => { setLanguage('en'); });
  expect(document.activeElement).toBe(input);
  expect(screen.getByRole('textbox', { name: 'Inline comment' })).toBe(input);
  expect([input.selectionStart, input.selectionEnd, input.value]).toEqual([2, 5, draft]);
  expect(line.title).toBe('Add an inline comment');
  expect(line.getAttribute('aria-pressed')).toBe('true');
  expect(line.textContent).toBe(code);
  expect(screen.getByText(file.name)).toBeTruthy();
  expect(screen.getByText('1 file')).toBeTruthy();
  await user.keyboard('{Control>}{Enter}{/Control}');
  await screen.findByText('Sent to chat');
  const updated = await backend.load('session', { id: 'order' });
  expect(JSON.stringify(updated.data.items.at(-1))).toContain(draft);
  act(() => { setLanguage('zh-CN'); });
  expect(screen.getByText('已发到对话')).toBeTruthy();
});
