import { act as update, cleanup, fireEvent, render, screen } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { afterEach, expect, test, vi } from 'vitest';
import { BackendContext } from '../backend/context';
import { SampleBackend } from '../backend/mock/sample';
import { TOKIO_APPROVAL } from '../backend/mock/sessions';
import { setLanguage } from '../i18n';
import { ApprovalCard } from './ApprovalCard';

afterEach(() => {
  cleanup();
  setLanguage('system');
});

function setup() {
  const backend = new SampleBackend();
  const act = vi.spyOn(backend, 'act');
  render(<BackendContext value={backend}><ApprovalCard request={TOKIO_APPROVAL}/></BackendContext>);
  return act;
}

test('ordinary Enter even on Allow, composition and repeated keystrokes cannot approve', async () => {
  const act = setup();
  const user = userEvent.setup();
  const allow = screen.getByRole('button', { name: /允许一次/ });
  allow.focus();
  await user.keyboard('{Enter}');
  fireEvent.keyDown(allow, { key: 'Enter', ctrlKey: true, isComposing: true });
  fireEvent.keyDown(allow, { key: 'Enter', ctrlKey: true, repeat: true });
  expect(act).not.toHaveBeenCalled();
  await user.keyboard('{Control>}{Enter}{/Control}');
  expect(act).toHaveBeenCalledExactlyOnceWith({
    type: 'approve', id: TOKIO_APPROVAL.session, request: TOKIO_APPROVAL.id, digest: TOKIO_APPROVAL.digest, allow: true,
  });
});

test('Escape denies and stale results are visible', async () => {
  const act = setup();
  act.mockResolvedValueOnce({ kind: 'stale' });
  await userEvent.keyboard('{Escape}');
  expect(act).toHaveBeenCalledWith(expect.objectContaining({ allow: false }));
  expect(screen.getByRole('status').textContent).toContain('已更新');
  await userEvent.keyboard('{Escape}');
  expect(screen.getByRole('status').textContent).toContain('已拒绝');
});

test('a live switch keeps the exact pending request and keyboard focus through a retry', async () => {
  const act = setup();
  const user = userEvent.setup();
  await user.tab();
  const allow = screen.getByRole('button', { name: /允许一次/ });
  expect(document.activeElement).toBe(allow);
  update(() => setLanguage('en'));
  expect(screen.getByRole('button', { name: /Allow once/ })).toBe(allow);
  expect(document.activeElement).toBe(allow);
  expect(screen.getByText('Verified facts')).toBeTruthy();
  expect(screen.getByText('Model’s explanation')).toBeTruthy();
  expect(screen.getByText('cargo fetch').tagName).toBe('CODE');
  expect(screen.getByText(/index\.crates\.io/).textContent).toBe('index.crates.io\nstatic.crates.io');
  await user.keyboard('{Enter}');
  expect(act).not.toHaveBeenCalled();
  act.mockResolvedValueOnce({ kind: 'stale' });
  await user.keyboard('{Control>}{Enter}{/Control}');
  expect(act).toHaveBeenCalledExactlyOnceWith({
    type: 'approve', id: TOKIO_APPROVAL.session, request: TOKIO_APPROVAL.id, digest: TOKIO_APPROVAL.digest, allow: true,
  });
  expect(screen.getByRole('status').textContent).toBe('The request changed. Review it again.');
  update(() => setLanguage('zh-CN'));
  expect(screen.getByRole('status').textContent).toContain('已更新');
  await user.keyboard('{Escape}');
  expect(act).toHaveBeenLastCalledWith(expect.objectContaining({ digest: TOKIO_APPROVAL.digest, allow: false }));
});
