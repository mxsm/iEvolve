import { act, cleanup, render, screen } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { afterEach, expect, test, vi } from 'vitest';
import { Workspace } from '../../app/Workspace';
import { BackendContext } from '../../backend/context';
import { SampleBackend } from '../../backend/mock/sample';

afterEach(() => {
  cleanup();
  vi.unstubAllGlobals();
});

test('showing compact details suspends approval shortcuts until the conversation is visible again', async () => {
  let resize!: (width: number) => void;
  vi.stubGlobal('ResizeObserver', class {
    constructor(private notify: (entries: { contentRect: { width: number } }[]) => void) {}
    observe(element: Element) {
      if (element.matches('main')) resize = width => this.notify([{ contentRect: { width } }]);
    }
    disconnect() {}
  });
  const backend = new SampleBackend();
  const action = vi.spyOn(backend, 'act');
  const { data: session } = await backend.load('session', { id: 'tokio' });
  const user = userEvent.setup();
  const toolbar = document.createElement('header');
  document.body.append(toolbar);
  render(<BackendContext value={backend}><Workspace session={session} toolbar={toolbar}/></BackendContext>);
  const toggle = screen.getByRole('button', { name: '会话面板' });
  act(() => resize(670));
  expect(toggle.getAttribute('aria-pressed')).toBe('false');
  await user.click(toggle);
  expect(screen.queryByRole('log')).toBeNull();
  await user.keyboard('{Control>}{Enter}{/Control}{Escape}');
  expect(action).not.toHaveBeenCalled();
  expect(document.activeElement).toBe(toggle);
  expect(screen.getByRole('log')).toBeTruthy();
  act(() => resize(784));
  expect(toggle.getAttribute('aria-pressed')).toBe('true');
  await user.keyboard('{Escape}');
  expect(action).toHaveBeenCalledWith(expect.objectContaining({ type: 'approve', allow: false }));
  toolbar.remove();
});
