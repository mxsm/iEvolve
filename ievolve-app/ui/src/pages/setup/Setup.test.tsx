import { cleanup, render, screen, waitFor, within } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { afterEach, expect, test } from 'vitest';
import { BackendContext } from '../../backend/context';
import { SampleBackend } from '../../backend/mock/sample';
import { sandboxReady } from '../../domain/setup';
import { Setup } from './Setup';

afterEach(() => {
  cleanup();
  history.replaceState(null, '', '/');
});

function open(scene?: string) {
  const backend = new SampleBackend();
  render(<BackendContext value={backend}><Setup scene={scene}/></BackendContext>);
  return { backend, user: userEvent.setup() };
}

test('all four expected outcomes are necessary, including the positive control', async () => {
  const { data } = await new SampleBackend().load('setup', {});
  expect(sandboxReady(data.checks)).toBe(true);
  expect(sandboxReady([])).toBe(false);
  expect(sandboxReady(data.checks.slice(1))).toBe(false);
  for (const index of data.checks.keys()) {
    const checks = structuredClone(data.checks);
    const test = checks[index]!;
    test.outcome = test.outcome === 'blocked' ? 'allowed' : 'blocked';
    expect(sandboxReady(checks)).toBe(false);
  }
});

test('the sample results and setup choices are visible before starting', async () => {
  const { user, backend } = open();
  const list = within(await screen.findByRole('list', { name: '沙箱检查结果（示例数据）' }));
  expect(list.getAllByRole('listitem')).toHaveLength(4);
  expect(list.getAllByText('拦住了')).toHaveLength(3);
  expect(list.getByText('能改')).toBeTruthy();
  await user.click(screen.getByRole('button', { name: '换一个' }));
  await screen.findByText('local-coder-14b');
  await user.click(screen.getByRole('button', { name: '选别的文件夹' }));
  await screen.findByText(/shop-admin/);
  await user.click(screen.getByRole('button', { name: '学' }));
  expect((await backend.load('setup', {})).data.learning).toBe(true);
  await user.click(screen.getByRole('button', { name: '开始' }));
  await waitFor(() => expect(location.hash).toBe('#/?project=shop-admin'));
});

test('failed checks show alternatives and cannot be bypassed by a retry', async () => {
  const { user, backend } = open('sandbox');
  await screen.findByText(/Windows 版本是 26100.4061/);
  expect(screen.queryByText('该拦的都拦住了')).toBeNull();
  expect(screen.getAllByText('不符合预期')).toHaveLength(3);
  expect(screen.queryByRole('button', { name: '开始' })).toBeNull();
  await user.click(screen.getByRole('button', { name: '查看更新步骤' }));
  await screen.findByText(/不会打开系统设置/);
  await user.click(screen.getByRole('button', { name: '看怎么装' }));
  await screen.findByText(/不会安装软件/);
  await user.click(screen.getByRole('button', { name: '再检查一次' }));
  await screen.findByText(/复查仍未通过/);
  expect((await backend.act({ type: 'setup', op: 'start', scene: 'sandbox' })).kind).toBe('refused');
  await user.click(screen.getByRole('button', { name: '用 WSL2' }));
  await screen.findByText('该拦的都拦住了');
  expect(screen.getByRole('button', { name: '开始' })).toBeTruthy();
});

test('read-only survives navigation but is confined to this sample backend', async () => {
  const { user, backend } = open('sandbox');
  await user.click(await screen.findByRole('button', { name: '先这样用' }));
  await waitFor(() => expect(location.hash).toBe('#/?project=shop-core'));
  expect((await backend.load('setup', {})).data.readOnly).toBe(true);
  expect((await backend.act({ type: 'resolve', id: 'pay', choice: 0 })).kind).toBe('refused');
  expect((await new SampleBackend().load('setup', {})).data.readOnly).toBe(false);
});
