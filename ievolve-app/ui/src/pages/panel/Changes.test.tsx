import { cleanup, render, screen } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { afterEach, expect, test } from 'vitest';
import { BackendContext } from '../../backend/context';
import { SampleBackend } from '../../backend/mock/sample';
import { Changes } from './Changes';

afterEach(cleanup);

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
