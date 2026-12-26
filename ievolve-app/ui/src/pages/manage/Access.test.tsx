import { act, cleanup, render, screen } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { afterEach, expect, test } from 'vitest';
import { BackendContext } from '../../backend/context';
import { SampleBackend } from '../../backend/mock/sample';
import { setLanguage } from '../../i18n';
import { Access } from './Access';
import { Skills } from './Skills';

afterEach(() => {
  cleanup();
  setLanguage('system');
});

function show(Page: typeof Access, scene?: string) {
  const backend = new SampleBackend();
  render(<BackendContext value={backend}><Page scene={scene}/></BackendContext>);
  const read = async () => (await backend.load('access', {})).data;
  return { user: userEvent.setup(), read, backend };
}

test('connections expose destinations, counts, blocked hosts and the pending session by keyboard', async () => {
  const { user } = show(Access);
  const row = await screen.findByRole('button', { name: /^Codex\s*OpenAI\s*api\.openai\.com\s*1,284 次\s*已允许$/ });
  row.focus();
  await user.keyboard('{Enter}');
  expect(screen.getByRole('status').textContent).toContain('读到的代码');
  const blocked = screen.getByRole('button', { name: /构建脚本.*拦下 7 次/ });
  blocked.focus();
  await user.keyboard('{Enter}');
  expect(screen.getByText('metrics.example.org').parentElement?.textContent).toContain('拦下 5 次');
  expect(screen.getByText('build.example.org').parentElement?.textContent).toContain('拦下 2 次');
  expect(screen.getByRole('link', { name: '去处理' }).getAttribute('href')).toBe('#/session/tokio');
});

test('a permission change shows its scope first, can be cancelled and stays in memory only', async () => {
  const { user, read, backend } = show(Access);
  const revoke = await screen.findByRole('button', { name: '收回 api.openai.com' });
  await user.click(revoke);
  expect(screen.getByText(/将不能再访问 api.openai.com/)).toBeTruthy();
  await user.click(screen.getByText('取消'));
  expect((await read()).connections[0]?.status).toBe('granted');
  await user.click(revoke);
  await user.click(screen.getByText('确认收回'));
  await screen.findByText('代码会发给 1 家厂商');
  expect((await read()).connections[0]?.count).toBe(1284);
  const fresh = new SampleBackend();
  expect((await fresh.load('access', {})).data.connections[0]?.status).toBe('granted');
  await user.click(screen.getByRole('button', { name: '重新允许 api.openai.com' }));
  expect(screen.getByText(/可以再次向 api.openai.com 发送/)).toBeTruthy();
  expect((await read()).connections[0]?.status).toBe('revoked');
  await user.click(screen.getByText('确认允许'));
  await user.click(screen.getByText('仅本机'));
  expect((await read()).policy).toBe('listed');
  await user.click(screen.getByText('确认切换'));
  expect((await read()).policy).toBe('local');
  expect((await backend.act({ type: 'access', op: 'permit', agent: '构建脚本', host: '2 个地址', allow: true })).kind).toBe('stale');
});

test('skills disclose script requests, respond to keyboard mode changes and accept a sample skill', async () => {
  const { user, read } = show(Skills);
  expect(await screen.findByText('allowed-tools: Bash(kubectl:*)')).toBeTruthy();
  screen.getByRole('radio', { name: '它自己判断要不要用' }).focus();
  await user.keyboard('{ArrowDown}{ArrowDown}');
  expect((await read()).skills.at(-1)?.usage).toBe('off');
  expect(screen.getByText('停用')).toBeTruthy();
  await user.click(screen.getByRole('button', { name: 'review' }));
  expect(screen.getByRole('heading', { name: 'review' })).toBeTruthy();
  await user.click(screen.getByText('写一个新的'));
  await user.type(screen.getByLabelText('名称'), 'my-skill');
  await user.type(screen.getByLabelText('用途'), '核对类型');
  await user.type(screen.getByLabelText('步骤'), '列出错误');
  await user.click(screen.getByText('保存技能'));
  expect(await screen.findByRole('heading', { name: 'my-skill' })).toBeTruthy();
  expect((await read()).skills.at(-1)?.usage).toBe('manual');
});

test('both management views explain empty data', async () => {
  show(Skills, 'empty');
  await screen.findByText('还没有技能');
  cleanup();
  show(Access, 'empty');
  await screen.findByText('还没有外发记录');
  act(() => setLanguage('en'));
  expect(screen.getByText('No outbound requests yet')).toBeTruthy();
});

test('the confirmation switches languages while preserving the host and requested change', async () => {
  const { user, read } = show(Access);
  const revoke = await screen.findByRole('button', { name: '收回 api.openai.com' });
  await user.click(revoke);
  act(() => setLanguage('en'));
  expect(screen.getByRole('button', { name: 'Revoke api.openai.com' })).toBe(revoke);
  expect(document.activeElement).toBe(revoke);
  expect(screen.getByText(/Codex will lose access to api.openai.com/)).toBeTruthy();
  expect(screen.getByRole('button', { name: /1,284 requests/ })).toBeTruthy();
  expect((await read()).connections[0]?.status).toBe('granted');
  await user.click(screen.getByRole('button', { name: 'Confirm revocation' }));
  await screen.findByText('1 provider can receive code');
  act(() => setLanguage('zh-CN'));
  expect(screen.getByText('已更新示例授权，历史记录不变。')).toBeTruthy();
  await user.click(screen.getByText('仅本机'));
  act(() => setLanguage('en'));
  expect(screen.getByText(/Switch to “This device only”/)).toBeTruthy();
  await user.click(screen.getByRole('button', { name: 'Cancel' }));
  expect((await read()).policy).toBe('listed');
});
