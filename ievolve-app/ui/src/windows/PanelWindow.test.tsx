import { cleanup, render, screen } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { afterEach, beforeEach, expect, test, vi } from 'vitest';
import { SampleBackend } from '../backend/mock/sample';
import { TOKIO_APPROVAL } from '../backend/mock/sessions';
import type { PanelState } from '../backend/windows';
import * as shell from '../platform/shell';
import { PanelWindow } from './PanelWindow';

vi.mock('../platform/shell');
beforeEach(() => {
  vi.stubGlobal('matchMedia', () => Object.assign(new EventTarget(), { matches: true }));
  vi.mocked(shell.inShell).mockReturnValue(true);
  vi.mocked(shell.quit).mockResolvedValue(undefined);
});
afterEach(() => { cleanup(); vi.resetAllMocks(); vi.unstubAllGlobals(); });

function setup(kind: 'approval' | 'tray') {
  const backend = new SampleBackend();
  const act = vi.spyOn(backend, 'act');
  const state: PanelState = {
    tasks: [
      { id: 'tokio', project: 'shop-core', name: TOKIO_APPROVAL.task, status: 'ask' },
      { id: 'recon', project: 'shop-core', name: '对账', status: 'ask', route: '/monitor/compare' },
      { id: 'order', project: 'shop-core', name: '订单', status: 'now' },
      { id: 'pay', project: 'shop-core', name: '支付', status: 'bad' },
    ],
    request: TOKIO_APPROVAL, readOnly: false,
  };
  const navigate = vi.fn();
  const panel = { backend, getSnapshot: () => state, navigate, subscribe: () => vi.fn(), close: vi.fn() };
  render(<PanelWindow kind={kind} panel={panel}/>);
  expect(screen.getByText('示例数据')).toBeTruthy();
  return { act, navigate, user: userEvent.setup() };
}

test('dismissing a prompt leaves it pending and viewing it opens the owning session', async () => {
  const { user, act, navigate } = setup('approval');
  await user.click(screen.getByText('稍后处理'));
  expect(shell.dismiss).toHaveBeenCalledOnce();
  await user.click(screen.getByText('查看会话'));
  expect(navigate).toHaveBeenCalledExactlyOnceWith('/session/tokio');
  expect(shell.showMain).toHaveBeenCalledOnce();
  expect(act).not.toHaveBeenCalled();
});

test('the approval window only hides after a successful response', async () => {
  const { user, act } = setup('approval');
  act.mockResolvedValueOnce({ kind: 'stale' });
  await user.keyboard('{Enter}');
  expect(act).not.toHaveBeenCalled();
  await user.keyboard('{Control>}{Enter}{/Control}');
  expect(shell.dismiss).not.toHaveBeenCalled();
  expect(screen.getByRole('status').textContent).toContain('请求已更新');
  await user.keyboard('{Escape}');
  expect(act).toHaveBeenLastCalledWith(expect.objectContaining({ type: 'approve', allow: false }));
  expect(shell.dismiss).toHaveBeenCalledOnce();
});

test('tray routes tasks and provides distinct open, hide and quit controls', async () => {
  const { user, navigate } = setup('tray');
  await user.click(screen.getByText('审批'));
  expect(shell.showApproval).toHaveBeenCalledOnce();
  await user.click(screen.getByText('挑选'));
  expect(navigate).toHaveBeenLastCalledWith('/monitor/compare');
  await user.click(screen.getByText('订单'));
  expect(navigate).toHaveBeenLastCalledWith('/session/order');
  await user.click(screen.getByText('查看监控'));
  expect(navigate).toHaveBeenLastCalledWith('/monitor');
  await user.click(screen.getByText('打开主窗口'));
  expect(shell.showMain).toHaveBeenCalledTimes(4);
  expect(navigate).toHaveBeenCalledTimes(3);
  vi.mocked(shell.dismiss).mockClear();
  await user.keyboard('{Escape}');
  expect(shell.dismiss).toHaveBeenCalledOnce();
  expect(shell.quit).not.toHaveBeenCalled();
  await user.click(screen.getByText('退出'));
  expect(shell.quit).toHaveBeenCalledOnce();
});
