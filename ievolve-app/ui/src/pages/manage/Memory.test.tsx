import { act, cleanup, render, screen, within } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { afterEach, expect, test } from 'vitest';
import { BackendContext } from '../../backend/context';
import { SampleBackend } from '../../backend/mock/sample';
import { setLanguage } from '../../i18n';
import { Memory } from './Memory';

afterEach(() => {
  cleanup();
  setLanguage('system');
});

function setup(scene?: string) {
  const backend = new SampleBackend();
  render(<BackendContext value={backend}><Memory scene={scene}/></BackendContext>);
  return { backend, user: userEvent.setup() };
}

test('a project memory keeps its source and history across edits and requires confirmation before removal', async () => {
  const { user, backend } = setup();
  const detail = within(await screen.findByRole('complementary', { name: '记忆详情' }));
  const original = detail.getByRole('heading', { level: 2 }).textContent!;
  expect(detail.getByText(/线上还有客户在用/)).toBeTruthy();
  const button = (name: string) => detail.getByRole('button', { name });
  await user.click(button('编辑记忆'));
  const edit = detail.getByRole('textbox', { name: '记忆内容' });
  await user.clear(edit);
  await user.type(edit, '兼容旧版');
  await user.click(button('保存修改'));
  await detail.findByText('修改前：' + original);
  expect(detail.getByText(/线上还有客户在用/)).toBeTruthy();
  await user.click(button('置顶'));
  await user.click(button('确认置顶'));
  await detail.findByText('你置顶了这条记忆');
  await user.click(button('删干净'));
  expect(detail.getByText(/无法撤销/)).toBeTruthy();
  await user.keyboard('{Escape}');
  const before = await backend.load('memory', {});
  expect(before.data.records[0]).toMatchObject({ text: '兼容旧版', pinned: true });
  await user.click(button('删干净'));
  await user.click(button('永久删除'));
  await screen.findByText('已永久删除这条记忆和来历');
  expect((await backend.load('memory', {})).data.records.some(r => r.id === 'm-142')).toBe(false);
  expect((await new SampleBackend().load('memory', {})).data.records[0]?.text).toBe(original);
});

test('the waterline supports keyboard exploration and switches projects without leaking memories', async () => {
  const { user, backend } = setup();
  const chart = await screen.findByRole('radiogroup');
  const points = chart.querySelectorAll<SVGGElement>('[role="radio"]');
  expect(points).toHaveLength(168);
  points[0]?.focus();
  await user.keyboard('{ArrowRight}');
  expect(document.activeElement).toBe(points[1]);
  expect(points[1]?.getAttribute('aria-label')).toContain('金额一律用整数分');
  await user.keyboard('{End}');
  expect(document.activeElement).toBe(points[167]);
  await user.click(screen.getByRole('button', { name: '记忆项目，shop-core' }));
  await user.keyboard('{ArrowDown}{Enter}');
  await screen.findByRole('heading', { name: '对账单导出的列和页面一致' });
  expect((await backend.load('memory', {})).data.records).toHaveLength(1);
  expect((await backend.act({ type: 'memory', op: 'delete', project: 'shop-core', id: 'm-142', confirmed: true })).kind).toBe('stale');
});

test('a suggestion is only remembered after its effect is explained', async () => {
  const { user, backend } = setup();
  const proposals = await screen.findAllByRole('article');
  const proposal = within(proposals[0]!);
  await user.click(proposal.getByRole('button', { name: '记下' }));
  expect(proposal.getByText(/加入当前项目/)).toBeTruthy();
  expect((await backend.load('memory', {})).data.drafts).toHaveLength(3);
  await user.click(proposal.getByRole('button', { name: '确认记下' }));
  await screen.findByText('已加入项目记忆');
  expect((await backend.load('memory', {})).data.drafts).toHaveLength(2);
});

test('empty projects show guidance', async () => {
  setup('empty');
  await screen.findByText('这个项目还没有记忆');
  expect(screen.queryByRole('radiogroup')).toBeNull();
  act(() => setLanguage('en'));
  expect(screen.getByRole('heading', { name: 'No memories for this project yet' })).toBeTruthy();
});

test('translating the map keeps its selection, both drafts, and the saved result', async () => {
  const { user, backend } = setup();
  const chart = await screen.findByRole('radiogroup');
  const points = chart.querySelectorAll<SVGGElement>('[role=radio]');
  points[0]?.focus();
  await user.keyboard('{ArrowRight}');
  const proposal = within(screen.getAllByRole('article')[0]!);
  await user.click(proposal.getByRole('button', { name: '改一下' }));
  const suggestion = proposal.getByRole('textbox');
  await user.clear(suggestion);
  await user.type(suggestion, '待确认 text');
  await user.click(screen.getByRole('button', { name: '编辑记忆' }));
  const input = screen.getByRole('textbox', { name: '记忆内容' });
  await user.clear(input);
  await user.type(input, 'integer 分');
  act(() => setLanguage('en'));
  expect(document.activeElement).toBe(input);
  expect(screen.getByRole('textbox', { name: 'Memory text' })).toBe(input);
  expect(screen.getByDisplayValue('待确认 text')).toBe(suggestion);
  expect(screen.getByDisplayValue('integer 分')).toBe(input);
  expect(screen.getByRole('radiogroup', { name: /Memory map/ })).toBe(chart);
  expect(points[1]?.getAttribute('aria-checked')).toBe('true');
  expect(points[1]?.getAttribute('aria-label')).toContain('Above water');
  await user.click(screen.getByRole('button', { name: 'Save changes' }));
  await screen.findByText('Changes saved');
  act(() => setLanguage('zh-CN'));
  expect(screen.getByText('已保存修改')).toBeTruthy();
  const { records, drafts } = (await backend.load('memory', {})).data;
  expect(records[1]?.text).toBe('integer 分');
  expect(drafts[0]?.text).not.toBe('待确认 text');
});

test('switching the confirmation language cannot discard or delete data', async () => {
  const { user, backend } = setup();
  await user.click(await screen.findByRole('button', { name: '这批都不要' }));
  await user.click(screen.getByRole('button', { name: '删干净' }));
  act(() => setLanguage('en'));
  expect(screen.getByText(/You cannot undo this/)).toBeTruthy();
  expect(screen.getByRole('button', { name: 'Delete permanently' })).toBeTruthy();
  expect(screen.getByRole('button', { name: 'Confirm discard all' })).toBeTruthy();
  const { records, drafts } = (await backend.load('memory', {})).data;
  expect(records).toHaveLength(168);
  expect(drafts).toHaveLength(3);
});
