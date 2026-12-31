import { cleanup, render, screen, waitFor, within } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { afterEach, expect, test, vi } from 'vitest';
import { BackendContext } from '../../backend/context';
import { SampleBackend } from '../../backend/mock/sample';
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

test('workspace setup can start directly with the selected project and learning off', async () => {
  const {backend, user} = open();
  await screen.findByRole('heading', { name: '设置本地工作区' });
  await user.click(screen.getByRole('button', { name: '开始' }));
  await waitFor(() => expect(location.hash).toBe('#/?project=shop-core'));
  expect((await backend.load('setup', {})).data.learning).toBe(false);
});

test('read-only survives navigation but is confined to this sample backend', async () => {
  const { user, backend } = open();
  await user.click(await screen.findByRole('button', { name: '本地只读会话' }));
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
  expect(screen.getByRole('heading', { name: 'Set up your workspace' })).toBeTruthy();
  expect(screen.getByRole('button', { name: 'Enable', pressed: true })).toBeTruthy();
  expect(screen.getByText('local-coder-14b')).toBeTruthy();
  expect(screen.getByText(/shop-admin/)).toBeTruthy();
  expect((await backend.load('setup', {})).data.learning).toBe(true);
  await user.click(screen.getByRole('button', { name: 'Start' }));
  await waitFor(() => expect(location.hash).toBe('#/?project=shop-admin'));
});

test('failed setup operations translate their alert without starting a session', async () => {
  const { user, backend } = open();
  vi.spyOn(backend, 'act').mockRejectedValueOnce(new Error('sample failure'));
  await user.click(await screen.findByRole('button', { name: '开始' }));
  expect(screen.getByRole('alert').textContent).toBe('操作失败，请重试。');
  await user.click(screen.getByRole('radio', { name: 'English' }));
  expect(screen.getByRole('alert').textContent).toBe('The operation failed. Try again.');
  expect(screen.getByRole('button', { name: 'Start' })).toBeTruthy();
  expect(location.hash).toBe('');
});
