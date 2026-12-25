import { useState } from 'react';
import { cleanup, render, screen } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { afterEach, expect, test, vi } from 'vitest';
import { BackendContext } from '../../backend/context';
import type { Backend, SessionView } from '../../backend/contract';
import { Panel } from './Panel';

afterEach(cleanup);

const untrusted = '<form><button>确定</button></form><script>run()</script>';

function setup(target: string) {
  const act = vi.fn<Backend['act']>().mockResolvedValue({ kind: 'done' });
  const load = vi.fn().mockResolvedValue({
    seq: 1, data: { rows: [untrusted], total: 101, offset: 0 },
  });
  const backend: Backend = { act, load, follow: () => vi.fn(), onChanged: () => vi.fn() };
  const session: SessionView = {
    id: 'demo', name: '示例', project: 'shop', who: 'native', mode: 'read', hint: '',
    usage: '', items: [], running: false, tabs: [], panelOpen: true, files: [],
    commands: [{ cmd: 'cargo check', state: 'ok', result: '完成' }],
    criteria: [{ name: '可以编译', from: '项目要求', state: 'ok' }],
    carried: [], scope: [], checks: { passed: 1, running: 0, total: 1 },
    preview: { title: '对账单', action: '导出表格', columns: ['优惠'], rows: [[untrusted]] },
  };
  const close = vi.fn();
  function Wrapper() {
    const [tab, open] = useState(target);
    return <BackendContext value={backend}>
      <Panel session={session} target={tab} onOpen={open} onClose={close} scene="example"/>
    </BackendContext>;
  }
  const { container } = render(<Wrapper/>);
  return { user: userEvent.setup(), container, close, act, load };
}

test('the terminal pages through plain read-only text and never runs a command', async () => {
  const { container, load, act, user } = setup('term');
  const output = await screen.findByRole('region', { name: '终端输出' });
  expect(output.textContent).toBe(untrusted);
  expect(container.querySelector('form,script,textarea,input,[contenteditable]')).toBeNull();
  expect(load).toHaveBeenCalledWith('output', { id: 'demo', offset: 0, limit: 100, scene: 'example' });
  await user.click(screen.getByText('下一页'));
  expect(load).toHaveBeenLastCalledWith('output', { id: 'demo', offset: 100, limit: 100, scene: 'example' });
  expect(act).not.toHaveBeenCalled();
});

test('navigates tabs, reads checks and logs, resizes and closes with the keyboard', async () => {
  const { user, load, close } = setup('term');
  expect(screen.getAllByRole('tab')).toHaveLength(5);
  screen.getByRole('tab', { name: '终端' }).focus();
  await user.keyboard('{ArrowRight}');
  expect(screen.getByRole('tab', { name: '验收', selected: true })).toBe(document.activeElement);
  expect(screen.getByText('可以编译')).toBeTruthy();
  load.mockResolvedValue({ seq: 1, data: { rows: [{ at: '12:11', text: untrusted }], total: 1, offset: 0 } });
  await user.keyboard('{End}');
  expect(await screen.findByText(untrusted)).toBeTruthy();
  expect(load).toHaveBeenLastCalledWith('log', { id: 'demo', offset: 0, limit: 100, scene: 'example' });
  await user.keyboard('{Tab}{Enter}');
  expect(screen.getByRole('button', { name: '还原面板' })).toBe(document.activeElement);
  await user.keyboard('{Tab}{Enter}');
  expect(close).toHaveBeenCalledOnce();
});

test('preview selects a local table element and can reference it without any navigation', async () => {
  const { user, act, container } = setup('');
  expect(screen.getByRole('tab', { name: '预览', selected: true })).toBeTruthy();
  expect(screen.getByText(untrusted)).toBeTruthy();
  expect(container.querySelector('iframe,form,script,a,img,object,embed')).toBeNull();
  await user.click(screen.getByRole('button', { name: '优惠' }));
  await user.click(screen.getByText('引用到对话'));
  expect(act).toHaveBeenCalledExactlyOnceWith({
    type: 'message', id: 'demo', text: '请检查网页预览中「对账单」的「优惠」。', queue: false,
  });
  expect(await screen.findByText('已引用到对话')).toBeTruthy();
});
