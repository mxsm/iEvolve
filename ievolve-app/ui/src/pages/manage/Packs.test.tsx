import { cleanup, render, screen } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { afterEach, expect, test } from 'vitest';
import { BackendContext } from '../../backend/context';
import { SampleBackend } from '../../backend/mock/sample';
import { Packs } from './Packs';

afterEach(cleanup);

test('shows both trial outcomes, unproven benefit and the effect before enabling', async () => {
  const backend = new SampleBackend();
  const user = userEvent.setup();
  render(<BackendContext value={backend}><Packs/></BackendContext>);
  await user.click(await screen.findByRole('button', { name: /退款金额复核/ }));
  expect(screen.getAllByText('效果尚未证实').length).toBeGreaterThan(0);
  expect(screen.getByText('不用时')).toBeTruthy();
  expect(screen.getByText('用上后')).toBeTruthy();
  expect(screen.getByText(/启用后/)).toBeTruthy();
  await user.click(screen.getByText('启用能力包'));
  await screen.findByText('停用能力包');
  const home = (await backend.load('home', { text: '核对退款' })).data;
  expect(home.carried.some(item => item.text === '退款金额复核')).toBe(true);
  expect((await new SampleBackend().load('packs', {})).data[1]?.enabled).toBe(false);
});

test('pinned corrections stay within their project and deletion stops future recall', async () => {
  const backend = new SampleBackend();
  const item = { type: 'memory', id: 'm-142', project: 'shop-core' } as const;
  await backend.act({ ...item, op: 'edit', text: '检查 v2.4' });
  await backend.act({ ...item, op: 'pin', pinned: true });
  const recall = async (project: string) =>
    (await backend.load('home', { project, text: '交付' })).data.carried.map(memory => memory.text);
  expect(await recall('shop-core')).toContain('检查 v2.4');
  expect(await recall('shop-admin')).not.toContain('检查 v2.4');
  await backend.act({ ...item, op: 'delete', confirmed: true });
  expect(await recall('shop-core')).not.toContain('检查 v2.4');
});

test('empty pack view has its own explanation', async () => {
  render(<BackendContext value={new SampleBackend()}><Packs scene="empty"/></BackendContext>);
  await screen.findByText('还没有能力包');
});
