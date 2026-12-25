import { cleanup, render, screen, within } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { afterEach, expect, test } from 'vitest';
import { BackendContext } from '../../backend/context';
import { SampleBackend } from '../../backend/mock/sample';
import { Compare } from './Compare';

afterEach(cleanup);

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
