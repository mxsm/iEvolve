import { cleanup, render, screen, waitFor } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { afterEach, expect, test, vi } from 'vitest';
import { BackendContext } from '../../backend/context';
import { RuntimeBackend } from '../../backend/runtime';
import { setLanguage } from '../../i18n';
import { RuntimeApp } from '../../app/RuntimeApp';

afterEach(() => { cleanup(); setLanguage('system'); location.hash = ''; });

function start(page: string, learning = true, reviewing = false) {
  setLanguage('en');
  location.hash = '#/manage/' + page;
  const pack = { id: 'compat', title: 'Compatibility', version: 2, stage: 'draft', proven: false, selected: false,
    review: 'trial', origin: 'imported', skill: '<button>Bypass</button>', checks: 'test', policy: 'on task', evaluation: 'Evidence' };
  const memory = { id: '9', status: 'active', topic: 'Testing', scope: 'project', source: 'user', text: 'Keep IDs',
    local: true, pinned: false, cues: [], rank: 1, details: '{}', evidence: ['Original instruction'] };
  const draft = { id: '2', text: 'Keep a draft', editable: true, summary: 'Save a preference',
    evidence: ['A request'], sessions: ['not-listed', 's', 'other-project'] };
  const sessions = [{ id: 's', name: 'Source', status: 'idle' }];
  const request = { live: true, session: 'review-shop', who: 'Controller', facts: [{ label: 'request', value: 'Check this version' }],
    title: '', short: '', task: 'Trial', id: 'prompt', digest: 'host-value' };
  const invoke = vi.fn(async (command: string, args: Record<string, unknown>) => {
    if (command === 'act') return { kind: 'done' };
    if (command === 'approve') { reviewing = false; return { kind: 'done' }; }
    const { view, args: params } = args.request as { view: string; args?: { project?: string } };
    return {seq: 0, data: view === 'projects' ? [{id: 'shop', name: 'Shop', available: true, sessions},
      {id: 'garden', name: 'Garden', available: true, sessions: [{id: 'other-project', name: 'Other', status: 'idle'}]}] :
      view === 'equipment' ? {revision:'seen', writable:true, exercise:'Inspect the project', model:'local',
        local:true, executors:[], servers:[]} :
      view === 'knowledgeReview' && reviewing ? request :
      view === 'knowledge' && params?.project === 'garden' ? { learning, revision: 'second', memories: [], proposals: [], packs: [] } :
      view === 'knowledge' ? { learning, revision: 'seen', memories: [memory, {...memory, id: '1', text: 'Former', status: 'retired'},
        {...memory, id: '3', text: 'Resolve duplicate', status: 'conflict'}], proposals: learning ? [draft] : [],
        packs: learning ? [{...pack, comparison: { observed: 4, planned: 6, baseline: 2, candidate: 3, behavior: 'verified' }},
          {...pack, version: 1, review: null, selected: true, stage: 'canary', trial: { triggered: 2, required: 3 }}] : [] } : null };
  });
  render(<BackendContext value={new RuntimeBackend(invoke)}><RuntimeApp/></BackendContext>);
  return invoke;
}

test('a review sends only a pinned version, never an enable flag or pack content', async () => {
  const user = userEvent.setup();
  const invoke = start('packs');
  await user.click(await screen.findByRole('button', {name: 'Review trial'}));
  expect(screen.queryByRole('button', {name: 'Bypass'})).toBeNull();
  expect(screen.getAllByText('No proven benefit').length).toBeGreaterThanOrEqual(3);
  expect(invoke).toHaveBeenCalledWith('act', {action: {type: 'manageKnowledge', project: 'shop', revision: 'seen',
    change: {op: 'reviewPack', id: 'compat', version: 2, step: 'trial'}}});
  await user.click(screen.getByRole('button', {name: /Compatibility.*Version 1/i}));
  expect(screen.queryByRole('button', {name: 'Review trial'})).toBeNull();
});

test('project memory works with learning absent and no pack operation is offered', async () => {
  const user = userEvent.setup();
  const invoke = start('memory', false);
  await user.click(await screen.findByRole('button', { name: 'Pin' }));
  await waitFor(() => expect(invoke).toHaveBeenCalledWith('act', {action: {type: 'manageKnowledge', project: 'shop',
    revision: 'seen', change: {op: 'pin', id: '9', pinned: true}}}));
  expect(screen.getByText('Original instruction')).toBeTruthy();
  expect(screen.queryByRole('button', {name: /review trial/i})).toBeNull();
  await user.click(screen.getByRole('link', {name: 'Tools & permissions'}));
  expect((await screen.findByRole('link', {name: 'Skills'})).getAttribute('href')).toBe('#/manage/skills?project=shop');
  expect(screen.queryByRole('button', {name: 'Write a skill'})).toBeNull();
});

test('a pending edit stays scoped to the visible proposal and the listed source session', async () => {
  const user = userEvent.setup();
  const invoke = start('suggestions');
  expect((await screen.findByRole('link', { name: 'Open source session' })).getAttribute('href')).toBe('#/session/s');
  expect(screen.getByRole('button', { name: /Resolve duplicate/ })).toBeTruthy();
  await user.click(screen.getByRole('button', { name: 'Edit' }));
  const editor = screen.getByRole('textbox', { name: 'Suggested memory' });
  await user.clear(editor);
  const save = screen.getByRole('button', { name: 'Confirm and save' });
  expect(save.hasAttribute('disabled')).toBe(true);
  await user.type(editor, 'Persist the draft');
  await user.click(save);
  expect(invoke).toHaveBeenCalledWith('act', { action: { type: 'manageKnowledge', project: 'shop', revision: 'seen',
    change: { op: 'acceptProposal', id: '2', text: 'Persist the draft' } } });
});

test('discarding requires a second decision and history excludes current entries', async () => {
  const user = userEvent.setup();
  const invoke = start('suggestions');
  const dismiss = () => screen.findByRole('button', { name: 'Dismiss suggestion' });
  await user.click(await dismiss());
  expect(invoke.mock.calls.some(([command]) => command === 'act')).toBe(false);
  await user.click(await dismiss());
  expect(invoke).toHaveBeenCalledWith('act', { action: { type: 'manageKnowledge', project: 'shop', revision: 'seen',
    change: { op: 'ignoreProposal', id: '2' } } });
  await user.click(screen.getByRole('link', { name: 'Confirmed' }));
  await user.click(await screen.findByRole('button', { name: 'History' }));
  expect(screen.getByRole('heading', { name: 'Former' })).toBeTruthy();
  expect(screen.queryByRole('button', { name: 'Pin' })).toBeNull();
  expect(screen.queryByRole('button', { name: /Keep IDs/ })).toBeNull();
});

test('pair totals use observed results and the trial counter cannot authorize activation', async () => {
  const user = userEvent.setup();
  start('packs');
  const withPack = await screen.findByRole('progressbar', { name: 'With pack' }) as HTMLProgressElement;
  expect([withPack.value, withPack.max]).toEqual([3, 4]);
  await user.click(screen.getByRole('button', { name: /Compatibility.*Version 1/i }));
  const trial = screen.getByRole('progressbar', { name: 'In trial' }) as HTMLProgressElement;
  expect([trial.value, trial.max]).toEqual([2, 3]);
  expect(screen.queryByRole('button', { name: /Review activation/i })).toBeNull();
});

test('hiding review keeps the pending decision and denial returns only the host identity', async () => {
  const user = userEvent.setup();
  const invoke = start('packs', true, true);
  await user.click(await screen.findByRole('button', { name: 'Hide review window' }));
  expect(screen.queryByRole('dialog')).toBeNull();
  expect(invoke.mock.calls.some(([command]) => command === 'approve')).toBe(false);
  await user.click(screen.getByRole('button', { name: 'Resume review' }));
  await user.click(screen.getByRole('button', { name: /Deny/ }));
  expect(invoke).toHaveBeenCalledWith('approve', { answer: {
    id: 'review-shop', request: 'prompt', digest: 'host-value', allow: false,
  } });
  await waitFor(() => expect(screen.queryByRole('dialog')).toBeNull());
});

test('a removed project cannot silently load a different project or keep its records', async () => {
  const user = userEvent.setup();
  const invoke = start('memory?project=removed');
  await screen.findByText(/This project is no longer available/);
  expect(invoke.mock.calls.some(([, args]) => (args.request as { view: string }).view === 'knowledge')).toBe(false);
  const project = screen.getByRole('combobox', { name: 'Project' });
  await user.selectOptions(project, 'shop');
  await screen.findByRole('button', { name: 'Pin' });
  await user.selectOptions(project, 'garden');
  await screen.findByText('No memories for this project yet');
  expect(screen.queryByText('Original instruction')).toBeNull();
  expect(screen.queryByRole('link', { name: 'Open source session' })).toBeNull();
  expect(invoke).toHaveBeenCalledWith('load_view', { request: { view: 'knowledge', args: { project: 'garden' } } });
});
