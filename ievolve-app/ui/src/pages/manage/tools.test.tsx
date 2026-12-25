import { cleanup, render, screen, within } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { afterEach, expect, test } from 'vitest';
import { BackendContext } from '../../backend/context';
import { SampleBackend } from '../../backend/mock/sample';
import { Executors } from './Executors';
import { Mcp } from './Mcp';

afterEach(cleanup);

function show(Page: typeof Mcp, scene?: string) {
  const backend = new SampleBackend();
  render(<BackendContext value={backend}><Page scene={scene}/></BackendContext>);
  return { user: userEvent.setup(), backend };
}

test('repository commands require explicit approval and environment opt-in', async () => {
  const { user, backend } = show(Mcp);
  const read = async () => (await backend.load('tools', {})).data.repository;
  const command = 'node tools/db-inspector/server.js --schema public';
  await screen.findByText(command);
  expect(screen.queryByText('已启动')).toBeNull();
  expect(screen.getByText(/只模拟启动这条命令/)).toBeTruthy();
  const checkbox = screen.getByRole<HTMLInputElement>('checkbox', { name: /DATABASE_URL/ });
  expect(checkbox.checked).toBe(false);
  await user.click(screen.getByRole('button', { name: '看配置文件' }));
  expect(screen.getByText(/requestedEnv/).textContent).toContain(command);
  await user.click(screen.getByRole('button', { name: '不用它' }));
  await screen.findByText('已停用');
  expect((await read())?.granted).toEqual([]);
  await user.click(screen.getByRole('button', { name: '重新查看请求' }));
  await user.click(await screen.findByRole('button', { name: '允许启动' }));
  await screen.findByText('已启动');
  expect((await read())?.granted).toEqual([]);
  await user.click(screen.getByRole('button', { name: '停用服务' }));
  await user.click(await screen.findByRole('button', { name: '重新查看请求' }));
  await user.click(await screen.findByRole('checkbox'));
  await user.click(screen.getByRole('button', { name: '允许启动' }));
  await screen.findByText('已启动');
  expect((await read())?.granted).toEqual(['DATABASE_URL']);
  expect((await new SampleBackend().load('tools', {})).data.repository?.state).toBe('pending');
});

test('a changed command or an unrequested environment variable cannot start a service', async () => {
  const backend = new SampleBackend();
  const command = (await backend.load('tools', {})).data.repository!.command;
  expect((await backend.act({ type: 'tools', op: 'approve', command: command + ' changed', granted: [] })).kind).toBe('stale');
  expect((await backend.act({ type: 'tools', op: 'approve', command, granted: ['OTHER'] })).kind).toBe('refused');
  expect((await backend.load('tools', {})).data.repository?.state).toBe('pending');
});

test('tool claims and registered effects appear side by side, including unregistered tools', async () => {
  const { user } = show(Mcp);
  const table = within(await screen.findByRole('table', { name: '工单系统的工具' }));
  const row = within(table.getByRole('row', { name: /add_comment/ }));
  expect(row.getAllByRole('cell').map(cell => cell.textContent)).toEqual([
    '在工单下面留言', '会写入', '发到外面，收不回来', '每次先问你',
  ]);
  expect(table.getByRole('row', { name: /close_ticket.*还没登记.*每次先问你/ })).toBeTruthy();
  await user.click(screen.getByRole('button', { name: /docs-search/ }));
  expect(screen.getByRole('table', { name: 'docs-search的工具' })).toBeTruthy();
  await user.click(screen.getByRole('button', { name: '加一个服务' }));
  expect(screen.getByText(/模拟接入 project-index/)).toBeTruthy();
  await user.click(screen.getByRole('button', { name: '确认添加' }));
  await screen.findByRole('button', { name: /project-index/ });
});

test('a version trial must pass before switching the sample executor', async () => {
  const { user, backend } = show(Executors);
  await screen.findByText('固定在 0.176.0');
  expect((await backend.act({ type: 'tools', op: 'upgrade', name: 'Codex' })).kind).toBe('refused');
  await user.click(screen.getByRole('button', { name: '先跑一次小任务' }));
  await screen.findByText(/正在做的任务不变/);
  await user.click(screen.getByRole('button', { name: '切换到新版本' }));
  await screen.findByText('固定在 0.177.0');
  await user.click(screen.getByRole('button', { name: /Claude Code/ }));
  expect(screen.getByText(/示例不会收集密钥/)).toBeTruthy();
  await user.click(screen.getByRole('button', { name: '接一个新的' }));
  expect(screen.getByText(/不会安装软件或发送数据/)).toBeTruthy();
  await user.click(screen.getByRole('button', { name: '确认接入' }));
  await screen.findByText('4 家能用，2 家还没接');
});

test.each([[Mcp, '还没有 MCP 服务'], [Executors, '还没有执行器']] as const)('empty tools page %s', async (Page, text) => {
  show(Page, 'empty');
  await screen.findByRole('heading', { name: text });
  expect(screen.queryByRole('button')).toBeNull();
});
