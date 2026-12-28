import { afterEach, expect, test } from 'vitest';
import { setLanguage } from '../../i18n/language';
import { AccessStore } from './access';
import { MemoryStore } from './memory';
import { ToolsStore } from './tools';

afterEach(() => setLanguage('system'));

test('localize all memory records by ID and preserve edits even if they match a sample', () => {
  const store = new MemoryStore();
  const original = store.read(false);
  const first = original.records[0]!;
  const item = { type: 'memory', id: first.id, project: original.project } as const;
  setLanguage('en');
  const translated = store.read(false);
  expect(translated.records.map(r => r.id)).toEqual(original.records.map(r => r.id));
  expect(JSON.stringify(translated)).not.toMatch(/\p{Script=Han}/u);
  expect(translated.records[0]!.cues).toContain('src/message/');
  store.act({ ...item, op: 'edit', text: first.text });
  store.act({ ...item, op: 'pin', pinned: true });
  const edited = store.read(false).records[0]!;
  expect(edited.text).toBe(first.text);
  expect(edited.history.at(-2)?.text).toContain(translated.records[0]!.text);
  expect(edited.pinned).toBe(true);
  expect(store.read(false, 'shop-admin').records.some(r => r.id === item.id)).toBe(false);
  const draft = translated.drafts[0]!;
  store.act({ ...item, id: draft.id, op: 'remember', text: draft.text, asSuggested: true });
  setLanguage('zh-CN');
  expect(store.read(false).records[0]!.text).toBe(original.drafts[0]!.text);
  expect(store.read(false).records[1]!.history.at(-1)?.text).toBe('你置顶了这条记忆');
});

test('localized tools keep the exact command, granted variables and installed version', () => {
  const store = new ToolsStore();
  const request = store.read(false).repository!;
  const command = request.command;
  store.act({ type: 'tools', op: 'approve', command, granted: ['DATABASE_URL'] });
  store.act({ type: 'tools', op: 'trial', name: 'Codex' });
  store.act({ type: 'tools', op: 'addExecutor' });
  store.act({ type: 'tools', op: 'addService' });
  setLanguage('en');
  const view = store.read(false);
  expect(JSON.stringify(view)).not.toMatch(/\p{Script=Han}/u);
  expect(view.repository).toMatchObject({ command, granted: ['DATABASE_URL'], state: 'running' });
  expect(view.executors.at(-1)?.name).toBe('Gemini CLI');
  expect(view.services.at(-1)?.name).toBe('project-index');
  expect(view.services[0]?.tools[0]?.readOnly).toBe(true);
  expect(store.act({ type: 'tools', op: 'upgrade', name: 'Codex' }).kind).toBe('done');
  setLanguage('zh-CN');
  expect(store.read(false).executors.find(e => e.id === 'Codex')?.version).toBe('0.177.0');
});

test('user-authored instructions stay literal while sample skills and access rules change language', () => {
  const store = new AccessStore();
  const purpose = store.read(false).skills[0]!.purpose;
  const skill = { type: 'access', op: 'create', name: 'custom', purpose, instructions: '查 <code> ~/.config' } as const;
  store.act(skill);
  setLanguage('en');
  const english = store.read(false);
  expect(english.skills[0]?.purpose).toBe('Review changes without editing');
  expect(english.skills.at(-1)).toMatchObject({ purpose, instructions: skill.instructions, last: 'Never' });
  expect(store.act(skill)).toEqual({ kind: 'refused', reason: { code: 'skill_name_taken', details: {} } });
  const connection = english.connections.find(c => c.agentId === 'native')!;
  expect(connection.agent).toBe('Native kernel');
  expect(store.act({ type: 'access', op: 'permit', agent: connection.agentId!, host: connection.host, allow: false }).kind).toBe('done');
  setLanguage('zh-CN');
  const chinese = store.read(false);
  expect(chinese.connections.find(c => c.host === connection.host)).toMatchObject({ agent: '原生内核', status: 'revoked' });
  expect(chinese.skills.at(-1)?.instructions).toBe(skill.instructions);
});
