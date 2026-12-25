import { cleanup, fireEvent, render, screen } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { afterEach, expect, test, vi } from 'vitest';
import { BackendContext } from '../backend/context';
import { SampleBackend } from '../backend/mock/sample';
import { TOKIO_APPROVAL } from '../backend/mock/sessions';
import { ApprovalCard } from './ApprovalCard';

afterEach(cleanup);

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
