import { act, cleanup, render, screen, within } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { afterEach, expect, test, vi } from 'vitest';
import { Workspace } from '../../app/Workspace';
import { BackendContext } from '../../backend/context';
import { SampleBackend } from '../../backend/mock/sample';
import { setLanguage } from '../../i18n';
import { Inspector } from './Inspector';

afterEach(() => { cleanup(); setLanguage('system'); });

test('keyboard focus follows the inspector, returns to its caller and survives closing the pane', async () => {
  const user = userEvent.setup();
  const backend = new SampleBackend();
  const { data } = await backend.load('session', { id: 'order' });
  render(<BackendContext value={backend}>
    <Workspace session={data} toolbar={document.body}/>
  </BackendContext>);
  await user.click(screen.getByRole('button', { name: '显示任务详情' }));
  await user.click(within(screen.getByRole('complementary')).getByRole('button', { name: /version.rs/ }));
  expect(screen.getByRole('tab', { name: '变更', selected: true })).toBeTruthy();
  expect(screen.getByRole('button', { name: '查看完整文件' })).toBeTruthy();
  await user.click(screen.getByRole('button', { name: '会话概览' }));
  expect(screen.getByText(data.note!)).toBeTruthy();
  screen.getByRole('button', { name: '查看全部改动' }).focus();
  await user.keyboard('{Enter}');
  expect(document.activeElement).toBe(screen.getByRole('tab', { name: '变更', selected: true }));
  await user.click(screen.getByRole('button', { name: '会话概览' }));
  expect(document.activeElement).toBe(screen.getByRole('button', { name: '查看全部改动' }));
  await user.keyboard('{Enter}');
  await user.click(screen.getByRole('button', { name: '关闭面板' }));
  expect(document.activeElement).toBe(screen.getByRole('button', { name: '会话面板' }));
});

test('the compact session summary links to the selected file, checks and command history', async () => {
  const user = userEvent.setup();
  const { data } = await new SampleBackend().load('session', { id: 'order' });
  const open = vi.fn();
  render(<Inspector details session={data} readOnly={false} onOpen={open}/>);
  expect(screen.getByRole('link', { name: /本机权限.*已启用/ }).getAttribute('href')).toBe('#/setup');
  expect(screen.getByRole('link', { name: /项目记忆.*2 条/ })).toBeTruthy();
  expect(screen.getByRole('link', { name: /能力包.*1 个/ })).toBeTruthy();
  await user.click(screen.getByText('version.rs'));
  expect(open).toHaveBeenLastCalledWith('review:src/message/version.rs');
  await user.click(screen.getByText('查看全部改动'));
  expect(open).toHaveBeenLastCalledWith('diff');
  await user.click(screen.getByText(data.criteria[0]!.name));
  expect(open).toHaveBeenLastCalledWith('check');
  await user.click(screen.getByRole('button', { name: /6 条已结束.*2 条失败/ }));
  expect(open).toHaveBeenLastCalledWith('term');
  const files = screen.getByRole('button', { name: /文件改动/, expanded: true });
  files.focus();
  await user.keyboard('{Enter}');
  act(() => { setLanguage('en'); });
  expect(screen.getByRole('button', { name: /Changed files/, expanded: false })).toBe(files);
  expect(screen.queryByText('version.rs')).toBeNull();
  expect(document.activeElement).toBe(files);
});

test('the inspector respects available tabs, project identity and unverified results', async () => {
  const user = userEvent.setup();
  const { data } = await new SampleBackend().load('session', { id: 'order' });
  const open = vi.fn();
  const input = '<img src="project">';
  const { container } = render(<Inspector details readOnly session={{
    ...data, project: input, previewProject: 'another&project', canControl: false, tabs: ['check'],
    verdict: 'notVerified', criteria: [{ name: input, state: 'idle', from: 'session' }],
  }} onOpen={open}/>);
  expect(screen.getByRole('link', { name: /项目记忆/ }).getAttribute('href')).toBe('#/manage/memory?project=another%26project');
  expect(screen.getByText('仅查看')).toBeTruthy();
  expect(screen.queryByText('文件改动')).toBeNull();
  expect(screen.queryByText('运行记录')).toBeNull();
  expect(screen.getByText('任务未验证')).toBeTruthy();
  expect(screen.getAllByText(input)).toHaveLength(2);
  expect(container.querySelector('img')).toBeNull();
  await user.click(screen.getByText('证据不足'));
  expect(open).toHaveBeenCalledExactlyOnceWith('check');
});
