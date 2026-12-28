import { act, cleanup, render, screen, within } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { afterEach, expect, test, vi } from 'vitest';
import { BackendContext } from '../../backend/context';
import { SampleBackend } from '../../backend/mock/sample';
import { setLanguage } from '../../i18n';
import { Delivery } from './Delivery';

afterEach(() => { cleanup(); setLanguage('system'); });

function setup(backend = new SampleBackend()) {
  render(<BackendContext value={backend}><Delivery/></BackendContext>);
  return { backend, user: userEvent.setup() };
}

test('each criterion owns its evidence and inspectable files', async () => {
  const { backend, user } = setup();
  const { data } = await backend.load('delivery', {});
  await screen.findByRole('heading', { name: data.name });
  expect(data.items.length).toBeGreaterThan(0);
  for (const item of data.items) {
    const section = within(screen.getByRole('region', { name: item.name }));
    expect(item.proof.length).toBeGreaterThan(0);
    for (const proof of item.proof) {
      expect(section.getByText(proof.title)).toBeTruthy();
      expect(section.getByText(proof.text)).toBeTruthy();
    }
    const files = section.queryAllByRole('button');
    expect(files).toHaveLength(item.files.length);
    for (const [i, file] of item.files.entries()) {
      const button = files[i]!;
      expect(button.textContent).toContain(file.dir + file.name);
      await user.click(button);
      expect(button.getAttribute('aria-expanded')).toBe('true');
      expect(button.parentElement?.textContent).toContain(file.lines[0]?.text);
    }
    expect(section.queryByText(data.extra.name)).toBeNull();
  }
});

test('the separate change can be kept or removed by keyboard and the decision survives remount', async () => {
  const { backend, user } = setup();
  const extra = within(await screen.findByRole('complementary', { name: '未对应完成标准的改动' }));
  expect(extra.getByText('log.rs')).toBeTruthy();
  extra.getByRole('button', { name: '保留改动' }).focus();
  await user.keyboard('{Enter}');
  await extra.findByText('已保留这项改动。');
  await user.tab();
  await user.keyboard(' ');
  await extra.findByText('已移除这项改动。');
  cleanup();
  setup(backend);
  await screen.findByText('已移除这项改动。');
  expect(screen.getByRole('button', { name: '移除改动' }).getAttribute('aria-pressed')).toBe('true');
});

test('a refused change cannot be marked as kept', async () => {
  const { backend, user } = setup();
  vi.spyOn(backend, 'act').mockResolvedValue({
    kind: 'refused', reason: { code: 'undo_conflict', details: { action: 'undo', message: '42' } },
  });
  const keep = await screen.findByRole('button', { name: '保留改动' });
  await user.click(keep);
  await screen.findByText(/撤销第 42 条消息.*项目已更改/);
  expect(keep.getAttribute('aria-pressed')).toBe('false');
});

test('delivery keeps the decision and open diff intact when language changes', async () => {
  const { user } = setup();
  const file = await screen.findAllByRole('button', { name: /order_created\.rs/ });
  await user.click(file[0]!);
  const diff = file[0]!.nextElementSibling!;
  const code = diff.textContent;
  await user.click(screen.getByRole('button', { name: '保留改动' }));
  await screen.findByText('已保留这项改动。');
  act(() => setLanguage('en'));
  expect(screen.getByRole('button', { name: 'Keep change', pressed: true })).toBe(document.activeElement);
  expect(screen.getByText('Change kept.')).toBeTruthy();
  expect(screen.getAllByText('Acceptance evidence').length).toBeGreaterThan(0);
  await screen.findByRole('heading', { name: 'Add discount details to order messages' });
  expect(file[0]!.getAttribute('aria-expanded')).toBe('true');
  expect(diff.isConnected && diff.textContent).toBe(code);
  await user.tab();
  await user.keyboard('{Enter}');
  await screen.findByText('Change removed.');
});
