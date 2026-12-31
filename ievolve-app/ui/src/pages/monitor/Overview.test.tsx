import { act, cleanup, render, screen, within } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { afterEach, expect, test, vi } from 'vitest';
import type { Backend } from '../../backend/contract';
import { BackendContext } from '../../backend/context';
import type { Overview as Summary } from '../../domain/monitor';
import { setLanguage } from '../../i18n';
import { Subtasks } from './Subtasks';
import { Overview } from './Overview';

afterEach(() => { cleanup(); setLanguage('system'); });

const overview: Summary = {
  running: 1, waiting: 1, doneToday: 0, blockedToday: 0,
  events: [], tokens: [], ticks: [{ label: '起点', x: 0 }, { label: '现在', x: 50 }],
  tasks: [
    {
      id: 'wait', name: '下载依赖', status: 'ask', route: '/session/wait', who: '甲',
      doing: '等待审批', used: '1 万', total: 2,
      points: [{ time: '14:01', x: 10, passed: 0, kind: 'ask', title: '需要授权' }],
    },
    {
      id: 'run', name: '测试版本', status: 'now', route: '/session/run', who: '乙',
      doing: '测试中', used: '2 万', total: 3,
      points: [
        { time: '14:00', x: 9, passed: 1, kind: 'ok', title: '通过' },
        { time: '14:02', x: 11, passed: 0, kind: 'bad', title: '测试失败' },
        { time: '14:03', x: 12, passed: 2, kind: 'ok', title: '重新通过' },
      ],
    },
  ],
};

async function setup() {
  const act = vi.fn<Backend['act']>().mockResolvedValue({ kind: 'done' });
  const backend: Backend = {
    load: vi.fn().mockResolvedValue({ seq: 0, data: overview }),
    act, follow: () => vi.fn(), onChanged: () => vi.fn(),
  };
  render(<BackendContext value={backend}><Overview/></BackendContext>);
  await screen.findByRole('heading', { name: '1 件等你决定，1 件在做' });
  return { act, user: userEvent.setup() };
}

test('every point is keyboard reachable with an accessible timestamp, outcome and count', async () => {
  const { user } = await setup();
  const group = screen.getByRole('group', { name: '测试版本的验收时间线' });
  const points = within(group).getAllByRole('button');
  expect(points).toHaveLength(3);
  expect(screen.getByRole('status').textContent).toContain('回退 1 项');
  screen.getByRole('link', { name: '回到会话' }).focus();
  for (const point of overview.tasks[1]!.points) {
    await user.tab();
    const label = '测试版本，' + point.time + '，' + point.title + '，通过 ' + point.passed + ' / 3 项';
    const expected = point.kind === 'bad' ? label + '，回退 1 项' : label;
    expect(within(group).getByRole('button', { name: expected, pressed: true })).toBe(document.activeElement);
    expect(screen.getByRole('status').textContent).toContain(point.time);
  }
  await user.keyboard('{Home}{ArrowRight}');
  expect(document.activeElement).toBe(points[1]);
  await user.keyboard('{End}{ArrowLeft}{ArrowLeft}');
  expect(document.activeElement).toBe(points[0]);
  await user.click(screen.getByRole('button', { name: /下载依赖/ }));
  expect(screen.getByRole('group', { name: '下载依赖的验收时间线' })).toBeTruthy();
  expect(screen.getByRole('status').textContent).toContain('需要授权');
});

test('running tasks interrupt through the backend, waiting tasks link to the owning session', async () => {
  const { user, act } = await setup();
  expect(screen.getByRole('link', { name: '去看看' }).getAttribute('href')).toBe('#/session/wait');
  await user.click(screen.getByRole('button', { name: '停下' }));
  await user.click(screen.getByRole('button', { name: '停止任务' }));
  expect(act).toHaveBeenCalledExactlyOnceWith({ type: 'interrupt', id: 'run' });
  expect(await screen.findByText('已停下「测试版本」')).toBeTruthy();
});

test('switching language retains the focused timeline point, task selection and live notice', async () => {
  const { user } = await setup();
  await user.click(screen.getByRole('button', { name: '停下' }));
  await user.click(screen.getByRole('button', { name: '停止任务' }));
  await screen.findByText('已停下「测试版本」');
  const group = screen.getByRole('group', { name: '测试版本的验收时间线' });
  const points = within(group).getAllByRole('button');
  await user.click(points[0]!);
  await user.keyboard('{End}');
  act(() => setLanguage('en'));
  expect(screen.getByText('Stopped “测试版本”')).toBeTruthy();
  expect(screen.getByRole('group', { name: 'Acceptance timeline for 测试版本' })).toBe(group);
  expect(document.activeElement).toBe(points[2]);
  expect(within(group).getByRole('button', { pressed: true, name: /14:03, 重新通过, 2 of 3 checks passed/ })).toBe(points[2]);
  await user.keyboard('{ArrowLeft}');
  expect(document.activeElement).toBe(points[1]);
  expect(points[1]!.getAttribute('aria-label')).toContain('1 regression');
  act(() => setLanguage('zh-CN'));
  expect(within(group).getByRole('button', { pressed: true, name: /回退 1 项/ })).toBe(document.activeElement);
});

test('filtering only changes the task list and the inspected timeline', async () => {
  const { user, act } = await setup();
  await user.click(screen.getByRole('button', { name: /^任务状态/ }));
  await user.click(screen.getByRole('menuitemradio', { name: '等你决定' }));
  expect(screen.queryByRole('button', { name: '停下' })).toBeNull();
  expect(screen.getByRole('heading', { name: '1 件等你决定，1 件在做' })).toBeTruthy();
  expect(screen.getByRole('group', { name: '下载依赖的验收时间线' })).toBeTruthy();
  await user.click(screen.getByRole('button', { name: /^任务状态/ }));
  await user.click(screen.getByRole('menuitemradio', { name: '全部任务' }));
  expect(screen.getByRole('button', { name: '停下' })).toBeTruthy();
  expect(act).not.toHaveBeenCalled();
});

test('filters by summary counts and returns focus on cancelling an interrupt', async () => {
  const { user, act } = await setup();
  await user.click(screen.getByRole('button', { name: /等你决定\s*01/ }));
  expect(screen.queryByRole('button', { name: '停下' })).toBeNull();
  await user.click(screen.getByRole('button', { name: /等你决定\s*01/ }));
  const trigger = screen.getByRole('button', { name: '停下' });
  await user.click(trigger);
  await user.keyboard('{Escape}');
  expect(screen.queryByRole('dialog')).toBeNull();
  expect(document.activeElement).toBe(trigger);
  expect(act).not.toHaveBeenCalled();
});

test('opens reader records without merging totals or granting access to child transcripts', async () => {
  const user = userEvent.setup();
  const tasks = [...overview.tasks];
  tasks[1] = { ...tasks[1]!, readers: [
    { state: 'completed', requests: 2, input: '9007199254740992', output: '700', usdMicros: '910' },
    { state: 'unconfirmed', requests: 1, input: '1', output: '50', usdMicros: '500' },
  ] };
  const data = { ...overview, tasks };
  const backend: Backend = {
    load: vi.fn().mockResolvedValue({ seq: 0, data }),
    act: vi.fn(), follow: () => vi.fn(), onChanged: () => vi.fn(),
  };
  render(<BackendContext value={backend}><Subtasks initial="wait"/></BackendContext>);
  const current = await screen.findByRole('button', { name: /下载依赖/, pressed: true });
  expect(screen.getByText('这条会话还没有子任务记录。')).toBeTruthy();
  current.focus();
  await user.keyboard('{ArrowDown}');
  expect(document.activeElement).toBe(screen.getByRole('button', { name: /测试版本/, pressed: true }));
  expect(screen.getByText('9,007,199,254,740,993')).toBeTruthy();
  expect(screen.getByText('0.00141')).toBeTruthy();
  await user.click(screen.getByText('状态未确认'));
  expect(document.querySelector('details[open]')?.textContent).toContain('0.0005');
  expect(screen.getByRole('link', { name: '打开会话' }).getAttribute('href')).toBe('#/session/run');
  await user.click(current);
  expect(document.querySelector('.reader-usage')).toBeNull();
  expect(backend.act).not.toHaveBeenCalled();
});
