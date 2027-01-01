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
  fireEvent.keyDown(allow, { key: 'Enter', ctrlKey: true, altKey: true });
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

test('live facts and plan text are inert and an offscreen prompt cannot take a keyboard approval', async () => {
  const backend = new SampleBackend();
  const act = vi.spyOn(backend, 'act').mockResolvedValue({ kind: 'done' });
  const request = { ...TOKIO_APPROVAL, live: true, digest: 'a'.repeat(64),
    facts: [{ label: 'after', value: '<button>fake</button>', code: true }],
    claim: '<form>fake explanation</form>' };
  const { container } = render(<BackendContext value={backend}><ApprovalCard request={request}/></BackendContext>);
  expect(screen.getByText('<button>fake</button>').tagName).toBe('CODE');
  expect(screen.getByText('<form>fake explanation</form>')).toBeTruthy();
  expect(container.querySelector('form')).toBeNull();
  const user = userEvent.setup();
  const allow = screen.getByRole('button', { name: /批准/ });
  allow.focus();
  await user.keyboard('{Enter}');
  fireEvent.keyDown(window, { key: 'Enter', ctrlKey: true });
  expect(act).not.toHaveBeenCalled();
  const card = container.querySelector('section')!;
  const position = vi.spyOn(card, 'getBoundingClientRect').mockReturnValue(new DOMRect(0, 0, 600, 100));
  try { await user.keyboard('{Control>}{Enter}{/Control}'); }
  finally { position.mockRestore(); }
  expect(act).toHaveBeenCalledExactlyOnceWith({
    type: 'approve', id: request.session, request: request.id, digest: request.digest, allow: true,
  });
});

test.each([
  ['\\\\?\\C:\\Work\\项目 甲', 'C:\\Work\\项目 甲'],
  ['\\\\?\\d:\\', 'd:\\'],
  ['\\\\?\\UNC\\files\\shared\\项目', '\\\\files\\shared\\项目'],
  ['\\\\?\\Volume{example}\\work', '\\\\?\\Volume{example}\\work'],
  ['\\\\?\\C:relative', '\\\\?\\C:relative'],
  ['\\\\server\\share', '\\\\server\\share'],
  ['/home/user/project', '/home/user/project'],
])('provider review displays %s without changing the host request', (project, expected) => {
  const request = { ...TOKIO_APPROVAL, live: true,
    native: { op: 'grant', provider: 'openai', host: 'api.openai.com', project } as const,
    facts: [{ label: 'request', value: 'Project ' + project }] };
  const { container } = render(<BackendContext value={new SampleBackend()}><ApprovalCard request={request}/></BackendContext>);
  expect(container.querySelector('dd bdi')?.textContent).toBe(expected);
  expect(container.querySelector('details p')?.textContent).toBe('Project ' + project);
  expect(request.native.project).toBe(project);
});

test('access review keeps the original approval identifiers when showing a drive path', async () => {
  const backend = new SampleBackend();
  const act = vi.spyOn(backend, 'act').mockResolvedValue({ kind: 'done' });
  const request = { ...TOKIO_APPROVAL, live: true,
    access: { project: '\\\\?\\C:\\Work\\项目', filesOnly: true, setDefault: false } };
  const { container } = render(<BackendContext value={backend}><ApprovalCard request={request}/></BackendContext>);
  expect(container.querySelector('dd bdi')?.textContent).toBe('C:\\Work\\项目');
  await userEvent.keyboard('{Escape}');
  expect(act).toHaveBeenCalledExactlyOnceWith({
    type: 'approve', id: request.session, request: request.id, digest: request.digest, allow: false,
  });
});

test('a live plan identifies the project, session and request without granting a tool permission', async () => {
  const backend = new SampleBackend();
  const act = vi.spyOn(backend, 'act').mockResolvedValue({ kind: 'stale' });
  const request = { ...TOKIO_APPROVAL, live: true, id: 'req-1', session: 's-1', digest: 'digest-1',
    turn: { project: 'cart', model: 'deepseek-v4-pro', plan: true }, who: 'iEvolve',
    claim: '<button>Approve</button>', facts: [{ label: 'request', value: 'Review the plan' }] };
  const { container } = render(<BackendContext value={backend}><ApprovalCard request={request}/></BackendContext>);
  for (const value of ['cart', 'deepseek-v4-pro', 's-1', 'req-1']) expect(screen.getByText(value).tagName).toBe('CODE');
  expect(screen.getByText(/写文件和执行命令仍需逐项审批/)).toBeTruthy();
  expect(screen.getByText('<button>Approve</button>').tagName).toBe('P');
  const button = screen.getByRole('button', { name: /确认计划/ });
  const card = container.querySelector('section')!;
  vi.spyOn(card, 'getBoundingClientRect').mockReturnValue(new DOMRect(0, 0, 480, 100));
  button.focus();
  await userEvent.keyboard('{Enter}');
  expect(act).not.toHaveBeenCalled();
  await userEvent.keyboard('{Control>}{Enter}{/Control}');
  expect(screen.getByRole('status').textContent).toContain('已失效');
  await userEvent.keyboard('{Escape}');
  expect(act).toHaveBeenCalledExactlyOnceWith({
    type: 'approve', id: 's-1', request: 'req-1', digest: 'digest-1', allow: true,
  });
});

test('only the focused live request receives a shortcut when two workers ask', async () => {
  const backend = new SampleBackend();
  const act = vi.spyOn(backend, 'act').mockResolvedValue({ kind: 'done' });
  const { container } = render(<BackendContext value={backend}>
    {['first', 'second'].map(id => <ApprovalCard key={id} request={{ ...TOKIO_APPROVAL, live: true, id }}/>)}
  </BackendContext>);
  container.querySelectorAll('section').forEach(card => {
    vi.spyOn(card, 'getBoundingClientRect').mockReturnValue(new DOMRect(0, 0, 480, 100));
  });
  fireEvent.keyDown(window, { key: 'Enter', ctrlKey: true });
  expect(act).not.toHaveBeenCalled();
  screen.getAllByRole('button', { name: /批准/ })[1]!.focus();
  await userEvent.keyboard('{Escape}');
  expect(act).toHaveBeenCalledExactlyOnceWith(expect.objectContaining({ request: 'second', allow: false }));
});

test('a covered conversation cannot answer from the narrow project drawer', async () => {
  const backend = new SampleBackend();
  const act = vi.spyOn(backend, 'act');
  render(<BackendContext value={backend}><main inert><ApprovalCard inline request={TOKIO_APPROVAL}/></main></BackendContext>);
  await userEvent.keyboard('{Control>}{Enter}{/Control}{Escape}');
  expect(act).not.toHaveBeenCalled();
});
