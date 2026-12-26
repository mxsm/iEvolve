import { cleanup, render, screen, waitFor, within } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { afterEach, expect, test, vi } from 'vitest';
import { BackendContext } from '../../backend/context';
import { SampleBackend } from '../../backend/mock/sample';
import { sandboxReady } from '../../domain/setup';
import { setLanguage } from '../../i18n';
import { Setup } from './Setup';

afterEach(() => {
  cleanup();
  setLanguage('system');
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

test('first-run choices stay selected while using the keyboard language picker', async () => {
  const { user, backend } = open();
  await user.click(await screen.findByRole('button', { name: '选别的文件夹' }));
  await user.click(screen.getByRole('button', { name: '换一个' }));
  await user.click(screen.getByRole('button', { name: '学' }));
  const picker = screen.getByRole('radiogroup', { name: '界面语言' });
  within(picker).getByRole('radio', { name: '跟随系统' }).focus();
  await user.keyboard('{ArrowRight}{ArrowRight}');
  expect(screen.getByRole('radiogroup', { name: 'Display language' })).toBe(picker);
  expect(within(picker).getByRole('radio', { name: 'English', checked: true })).toBe(document.activeElement);
  expect(localStorage.getItem('language')).toBe('en');
  expect(screen.getByRole('heading', { name: 'All sandbox checks passed' })).toBeTruthy();
  expect(screen.getByRole('button', { name: 'Enable', pressed: true })).toBeTruthy();
  expect(screen.getByText('local-coder-14b')).toBeTruthy();
  expect(screen.getByText(/shop-admin/)).toBeTruthy();
  expect((await backend.load('setup', {})).data.learning).toBe(true);
  await user.click(screen.getByRole('button', { name: 'Start' }));
  await waitFor(() => expect(location.hash).toBe('#/?project=shop-admin'));
});

test('failed sandbox checks keep the language control and all read-only safeguards', async () => {
  const { user, backend } = open('sandbox');
  await user.click(await screen.findByRole('radio', { name: 'English' }));
  const checks = screen.getByRole('list', { name: 'Sandbox checks (sample data)' });
  expect(within(checks).getAllByText('Unexpected result')).toHaveLength(3);
  expect(screen.getByText(/External agents such as/)).toBeTruthy();
  expect(screen.queryByRole('button', { name: 'Start' })).toBeNull();
  await user.click(screen.getByRole('button', { name: 'Check again' }));
  expect((await backend.act({ type: 'setup', op: 'start', scene: 'sandbox' })).kind).toBe('refused');
  await user.click(screen.getByRole('radio', { name: '简体中文' }));
  expect(screen.getAllByText('不符合预期')).toHaveLength(3);
  await user.keyboard('{ArrowRight}');
  await user.click(screen.getByRole('button', { name: 'Use read-only mode' }));
  await waitFor(() => expect(location.hash).toBe('#/?project=shop-core'));
  expect((await backend.load('setup', {})).data.readOnly).toBe(true);
  expect((await backend.act({ type: 'resolve', id: 'pay', choice: 0 })).kind).toBe('refused');
});

test('failed setup operations translate their alert without starting a session', async () => {
  const { user, backend } = open('sandbox');
  vi.spyOn(backend, 'act').mockRejectedValueOnce(new Error('sample failure'));
  await user.click(await screen.findByRole('button', { name: '用 WSL2' }));
  expect(screen.getByRole('alert').textContent).toBe('操作失败，请重试。');
  await user.click(screen.getByRole('radio', { name: 'English' }));
  expect(screen.getByRole('alert').textContent).toBe('The operation failed. Try again.');
  expect(screen.queryByRole('button', { name: 'Start' })).toBeNull();
  expect(location.hash).toBe('');
});
