import { cleanup, render, screen, waitFor } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { afterEach, beforeEach, expect, test, vi } from 'vitest';
import * as shell from '../platform/shell';
import { TitleBar } from './TitleBar';

vi.mock('../platform/shell');
beforeEach(() => { vi.mocked(shell.isMaximized).mockResolvedValue(false); });
afterEach(() => { cleanup(); vi.resetAllMocks(); });

test('works with only a keyboard', async () => {
  render(<TitleBar />);
  for (const action of [shell.minimize, shell.toggleMaximize, shell.close]) {
    await userEvent.tab();
    await userEvent.keyboard('{Enter}');
    expect(action).toHaveBeenCalledOnce();
  }
});

test('offers to restore a maximized window', async () => {
  render(<TitleBar />);
  expect(screen.getByRole('button', { name: '最大化' })).toBeTruthy();
  vi.mocked(shell.isMaximized).mockResolvedValue(true);
  window.dispatchEvent(new Event('resize'));
  await waitFor(() => screen.getByRole('button', { name: '还原' }));
});
