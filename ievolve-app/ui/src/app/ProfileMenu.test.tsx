import { cleanup, render, screen, within } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { afterEach, expect, test } from 'vitest';
import { setLanguage } from '../i18n';
import { Sidebar } from './Sidebar';
import { parse } from './routes';
import { LocalUser } from './shared';

function show(name: string | null = 'Lin') {
  render(<LocalUser value={name}>
    <Sidebar route={parse('#/')} projects={[{ id: 'work', name: 'Work', available: true, sessions: [] }]}
      openPicker={() => {}} collapsed={false} drawer={false} collapse={() => {}} forget={() => {}}/>
  </LocalUser>);
}

afterEach(() => {
  cleanup();
  setLanguage('system');
  localStorage.clear();
  history.replaceState(null, '', '/');
});

test('the user menu preserves the selected project, keyboard focus and direct settings shortcut', async () => {
  const user = userEvent.setup();
  show();
  const button = screen.getByRole('button', { name: 'Lin 本地账户 的用户菜单' });
  await user.click(button);
  const menu = within(screen.getByRole('menu'));
  expect(menu.getByRole('menuitem', { name: '模型与服务' }).getAttribute('href')).toBe('#/settings/model?project=work');
  expect(menu.queryByRole('menuitem', { name: '个性化' })).toBeNull();
  expect(menu.queryByRole('menuitem', { name: '帮助' })).toBeNull();
  const settings = screen.getByRole('link', { name: '设置' });
  expect(menu.getByRole('menuitem', { name: '设置' }).getAttribute('href')).toBe(settings.getAttribute('href'));
  await user.keyboard('{Escape}');
  expect(screen.queryByRole('dialog')).toBeNull();
  expect(document.activeElement).toBe(button);
  await user.keyboard('{Control>},{/Control}');
  expect(location.hash).toBe('#/settings/general?project=work');
});

test('profile edits stay local, can be cancelled and can be reset to the current system user', async () => {
  const user = userEvent.setup();
  async function edit(label: string) {
    await user.click(screen.getByRole('button', { name: label + ' 本地账户 的用户菜单' }));
    await user.click(screen.getByRole('menuitem', { name: '个人资料' }));
    return screen.getByRole('textbox', { name: '显示名称' });
  }
  show();
  await user.type(await edit('Lin'), '  星河  ');
  await user.click(screen.getByRole('radio', { name: '小虎' }));
  await user.click(screen.getByRole('button', { name: '保存' }));
  cleanup();
  show('Mei');
  const button = screen.getByRole('button', { name: '星河 本地账户 的用户菜单' });
  expect(button.querySelector('.side-avatar')?.getAttribute('data-symbol')).toBe('🐯');
  expect(button.textContent).toBe('星河 本地账户');
  await user.clear(await edit('星河'));
  await user.keyboard('{Control>}k{/Control}{Escape}');
  expect(screen.queryByRole('textbox')).toBeNull();
  await user.clear(await edit('星河'));
  await user.click(screen.getByRole('radio', { name: '首字母' }));
  await user.click(screen.getByRole('button', { name: '保存' }));
  expect(screen.getByRole('button', { name: 'Mei 本地账户 的用户菜单' })).toBeTruthy();
  expect(localStorage.getItem('sidebarProfile')).toBeNull();
});

test('missing user names and invalid profile preferences fall back without hiding the footer', async () => {
  setLanguage('en');
  localStorage.setItem('sidebarProfile', '{"avatar":"__proto__","name":"wrong"}');
  show(null);
  const button = screen.getByRole('button', { name: 'User menu for Local user Local account' });
  await userEvent.click(button);
  expect(screen.getByRole('menuitem', { name: 'Profile' })).toBeTruthy();
  await userEvent.click(document.body);
  expect(screen.queryByRole('menu')).toBeNull();
  expect(screen.queryByRole('link', { name: 'Change theme' })).toBeNull();
  expect(screen.getByRole('link', { name: 'Settings' })).toBeTruthy();
});
