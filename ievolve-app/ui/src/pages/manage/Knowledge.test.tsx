import { cleanup, render, screen, waitFor } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { afterEach, expect, test, vi } from 'vitest';
import { BackendContext } from '../../backend/context';
import { RuntimeBackend } from '../../backend/runtime';
import { setLanguage } from '../../i18n';
import { RuntimeApp } from '../../app/RuntimeApp';

afterEach(() => { cleanup(); setLanguage('system'); location.hash = ''; });

function start(page: string, learning = true) {
  setLanguage('en');
  location.hash = '#/manage/' + page;
  const pack = { id: 'compat', title: 'Compatibility', version: 2, stage: 'draft', proven: false, selected: false,
    review: 'trial', origin: 'imported', skill: '<button>Bypass</button>', checks: 'test', policy: 'on task', evaluation: 'Evidence' };
  const memory = { id: '9', status: 'active', topic: 'Testing', scope: 'project', source: 'user', text: 'Keep IDs',
    local: true, pinned: false, cues: [], rank: 1, details: '{}', evidence: ['Original instruction'] };
  const invoke = vi.fn(async (command: string, args: Record<string, unknown>) => {
    if (command === 'act') return { kind: 'done' };
    const { view } = args.request as { view: string };
    return {seq: 0, data: view === 'projects' ? [{id: 'shop', name: 'Shop', available: true, sessions: []}] :
      view === 'equipment' ? {revision:'seen', writable:true, exercise:'Inspect the project', model:'local',
        local:true, executors:[], servers:[]} :
      view === 'knowledge' ? { learning, revision: 'seen', memories: [memory], proposals: [],
        packs: learning ? [pack, {...pack, version: 1, review: null}] : [] } : null };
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
