import { act, cleanup, render, screen } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { afterEach, expect, test, vi } from 'vitest';
import { BackendContext, useView } from '../../backend/context';
import { SampleBackend } from '../../backend/mock/sample';
import { setLanguage } from '../../i18n';
import { Conversation } from './Conversation';
import { Resolution } from './Resolution';

afterEach(() => {
  cleanup();
  setLanguage('system');
});

function setup(id: string) {
  const backend = new SampleBackend();
  const onLog = vi.fn();
  function Session() {
    const { snapshot } = useView('session', { id });
    return snapshot && <Conversation session={snapshot.data}
      extra={item => <Resolution id={id} item={item} onLog={onLog}/>}/>;
  }
  render(<BackendContext value={backend}><Session/></BackendContext>);
  return { backend, onLog, user: userEvent.setup() };
}

test.each([
  ['接着做', /你换成了原生内核/],
  ['重来一次', /你让 DSH 重来/],
  ['不做了', /停在这里了/],
] as const)('interrupted session shows the effect of %s', async (action, expected) => {
  const { user, onLog } = setup('pay');
  await screen.findByText('改动留在副本里，你的项目没动过');
  await user.click(screen.getByRole('button', { name: '看原始记录' }));
  expect(onLog).toHaveBeenCalledOnce();
  await user.tab({ shift: true });
  await user.tab({ shift: true });
  if (action === '重来一次') await user.keyboard('{ArrowDown}');
  if (action === '不做了') await user.keyboard('{ArrowUp}');
  await user.tab();
  expect(document.activeElement).toBe(screen.getByRole('button', { name: action }));
  await user.keyboard('{Enter}');
  await screen.findByText(expected);
  expect(screen.queryByRole('radiogroup')).toBeNull();
});

test.each([
  ['算它跑完了，接着做', /命令标为跑完/],
  ['退回去重跑', /已退回这 2 个文件/],
  ['先停着', /已暂停，保留现有改动/],
] as const)('recovered session shows the effect of %s', async (action, expected) => {
  const { user } = setup('flag');
  await screen.findByText('断了一半，查不出来');
  expect(screen.getByText('退回只影响这条命令改的 2 个文件')).toBeTruthy();
  const docs = screen.getByRole('button', { name: /docs\/flags\.md/ });
  expect(docs.getAttribute('aria-expanded')).toBe('false');
  await user.click(docs);
  expect(screen.getByText(/gift_card_v1/)).toBeTruthy();
  await user.click(screen.getByRole('button', { name: action }));
  await screen.findByText(expected);
  expect(screen.queryByRole('button', { name: action })).toBeNull();
});

test('a stale resolution never reports success', async () => {
  const { user, backend } = setup('flag');
  vi.spyOn(backend, 'act').mockResolvedValue({ kind: 'stale' });
  await user.click(await screen.findByRole('button', { name: '先停着' }));
  expect((await screen.findByRole('alert')).textContent).toContain('状态已变化');
  expect(screen.getByText('断了一半，查不出来')).toBeTruthy();
});

test('switching languages preserves the selected recovery action and its target session', async () => {
  const { user, backend } = setup('pay');
  const submit = vi.spyOn(backend, 'act');
  const choice = await screen.findByRole('radio', { name: /让 DSH 重来/ });
  await user.click(choice);
  act(() => setLanguage('en'));
  expect(screen.getByRole('radiogroup', { name: 'How to handle the interruption' })).toBeTruthy();
  expect(screen.getByRole('radio', { checked: true })).toBe(choice);
  expect(document.activeElement).toBe(choice);
  expect(screen.getByRole('button', { name: 'View raw log' })).toBeTruthy();
  await user.tab();
  await user.keyboard('{Enter}');
  expect(submit).toHaveBeenCalledExactlyOnceWith({ type: 'resolve', id: 'pay', choice: 1 });
});
