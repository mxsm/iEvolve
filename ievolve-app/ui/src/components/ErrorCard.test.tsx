import { act, cleanup, render, screen, within } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { afterEach, expect, test, vi } from 'vitest';
import { BackendContext } from '../backend/context';
import { SampleBackend } from '../backend/mock/sample';
import { setLanguage } from '../i18n';
import { ErrorCard, ErrorGallery } from './ErrorCard';

afterEach(() => { cleanup(); setLanguage('zh-CN'); });

test('switching languages preserves the selected action on each card', async () => {
  const backend = new SampleBackend();
  const user = userEvent.setup();
  setLanguage('en');
  render(<BackendContext value={backend}><ErrorGallery/></BackendContext>);
  await screen.findByText('Local model unavailable');
  const { data } = await backend.load('errors', {});
  expect(data.flatMap(n => n.actions)).toHaveLength(14);
  for (const notice of data) {
    const card = within(screen.getByRole('article', { name: notice.title }));
    for (const action of notice.actions) {
      await user.click(card.getByRole('button', { name: action.label }));
      await card.findByText('Sample result: ' + action.result);
    }
  }
  const control = screen.getByRole('button', { name: 'Reconnect' });
  control.focus();
  act(() => setLanguage('zh-CN'));
  for (const notice of (await backend.load('errors', {})).data) {
    await screen.findByText('示例结果：' + notice.actions.at(-1)?.result);
  }
  expect(document.activeElement).toBe(control);
});

test('every error explains what happened and what remains, and each action reports its own result', async () => {
  const backend = new SampleBackend();
  const user = userEvent.setup();
  const { data } = await backend.load('errors', {});
  expect(data.map(n => n.id)).toEqual(['model', 'timeout', 'isolation', 'terminal', 'conflict', 'preview', 'signature', 'disk']);
  render(<BackendContext value={backend}><ErrorGallery/></BackendContext>);
  expect(await screen.findAllByRole('article')).toHaveLength(8);
  for (const notice of data) {
    const card = within(screen.getByRole('article', { name: notice.title }));
    expect(card.getByText(notice.what)).toBeTruthy();
    expect(card.getByText(notice.now)).toBeTruthy();
    expect(card.getAllByRole('button')).toHaveLength(notice.actions.length);
    for (const action of notice.actions) {
      card.getByRole('button', { name: action.label }).focus();
      await user.keyboard('{Enter}');
      await card.findByText('示例结果：' + action.result);
    }
  }
  expect((await new SampleBackend().load('errors', {})).data.every(n => !n.result)).toBe(true);
  expect((await backend.act({ type: 'error', id: 'disk', index: 99 })).kind).toBe('stale');
});

test('a compact card retains all information and never reports success for a refused action', async () => {
  const backend = new SampleBackend();
  vi.spyOn(backend, 'act').mockResolvedValue({
    kind: 'refused', reason: { code: '<b>future_code</b>', details: { reason: 'do not display' } },
  });
  render(<BackendContext value={backend}><ErrorCard id="disk" compact/></BackendContext>);
  const banner = within(await screen.findByRole('article', { name: /D 盘/ }));
  expect(banner.getByText(/再拍快照/)).toBeTruthy();
  expect(banner.getByText(/3 个任务停在原地/)).toBeTruthy();
  await userEvent.click(banner.getByRole('button'));
  const error = await banner.findByText(/<b>future_code<\/b>/);
  expect(error.textContent).toContain('无法完成');
  expect(error.querySelector('b')).toBeNull();
  expect(error.textContent).not.toContain('do not display');
  expect(banner.queryByText(/示例结果/)).toBeNull();
  act(() => setLanguage('en'));
  expect(error.textContent).toContain('Could not complete');
  expect(error.textContent).toContain('<b>future_code</b>');
});
