import { useState } from 'react';
import { act as update, cleanup, render, screen } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { afterEach, expect, test, vi } from 'vitest';
import { BackendContext } from '../../backend/context';
import type { Backend, SessionView } from '../../backend/contract';
import { setLanguage } from '../../i18n';
import { Panel } from './Panel';

afterEach(() => { cleanup(); setLanguage('system'); });

const untrusted = '<form><button>确定</button></form><script>run()</script>';

function setup(target: string, override: Partial<SessionView> = {}) {
  const act = vi.fn<Backend['act']>().mockResolvedValue({ kind: 'done' });
  const load = vi.fn().mockResolvedValue({
    seq: 1, data: { rows: target.startsWith('diff') ? [{ n: 79, sign: '+', text: untrusted }] : [untrusted], total: 101, offset: 0 },
  });
  if (override.previewProject) {
    load.mockImplementation(async (view: string) => ({
      seq: 0, data: view === 'previewPick' ? { tag: 'button', revision: 'picked', text: untrusted } : null,
    }));
  }
  const backend: Backend = { act, load, follow: () => vi.fn(), onChanged: () => vi.fn() };
  const session: SessionView = {
    id: 'demo', name: '示例', project: 'shop', who: 'native', mode: 'read', hint: '',
    usage: '', items: [], running: false, tabs: [], panelOpen: true, files: [],
    commands: [{ cmd: 'cargo check', state: 'ok', result: '完成' }],
    criteria: [{ name: '可以编译', from: '项目要求', state: 'ok' }],
    carried: [], scope: [], checks: { passed: 1, running: 0, total: 1 },
    preview: { title: '对账单', action: '导出表格', columns: ['优惠'], rows: [[untrusted]] },
    ...override,
  };
  const close = vi.fn();
  function Wrapper() {
    const [tab, open] = useState(target);
    return <BackendContext value={backend}>
      <Panel session={session} target={tab} onOpen={open} onClose={close} scene="example"/>
    </BackendContext>;
  }
  const { container } = render(<Wrapper/>);
  return { user: userEvent.setup(), container, close, act, load };
}

const diff: Partial<SessionView> = {
  canControl: true, tabs: ['diff'],
  files: [
    { dir: 'a/', name: 'note', count: 0, add: 0, del: 0, why: '', token: 'unmatched' },
    { dir: 'b/', name: 'note', count: 1, add: 1, del: 0, why: '可以编译', criterion: 0, token: 'matched' },
  ],
};

test('a path selects only the matching file and highlighted Rust stays literal', async () => {
  const { load, container } = setup('diff:b/note.rs', {
    ...diff, files: diff.files!.map(file => ({ ...file, name: 'note.rs', count: 1 })),
  });
  expect(load).toHaveBeenCalledExactlyOnceWith('diff', expect.objectContaining({ file: 1, token: 'matched' }));
  const line = await screen.findByTitle('添加行内意见');
  expect(line.querySelector('.t')?.textContent).toBe(untrusted);
  expect(line.querySelector('.diff-fn')?.textContent).toBe('run');
  expect(container.querySelector('script,form')).toBeNull();
});

test('runtime grouping retains original file and patch indices across comments and edits', async () => {
  const { user, load, act } = setup('diff', diff);
  expect(screen.getAllByRole('tab').map(tab => tab.textContent)).toEqual(['变更2', '文件']);
  expect(screen.getByText('未关联验收标准')).toBeTruthy();
  expect(screen.getAllByRole('combobox').map(s => (s as HTMLSelectElement).value)).toEqual(['0', '']);
  expect(load).toHaveBeenCalledWith('diff', expect.objectContaining({ file: 1, token: 'matched' }));
  await user.click(await screen.findByText(untrusted));
  await user.type(screen.getByRole('textbox'), '检查精度{Control>}{Enter}{/Control}');
  expect(act).toHaveBeenCalledWith(expect.objectContaining({
    type: 'comment', id: 'demo', file: 1, line: 0, token: 'matched', text: '检查精度',
  }));
  await user.selectOptions(screen.getAllByRole('combobox')[1]!, '0');
  expect(act).toHaveBeenLastCalledWith({ type: 'mapChange', id: 'demo', file: 0, token: 'unmatched', criterion: 0 });
});

test('a terminal-owned session has no editing controls', async () => {
  setup('diff', { ...diff, canControl: false });
  await screen.findByText(untrusted);
  expect(screen.queryByRole('combobox')).toBeNull();
  expect(screen.queryByTitle('添加行内意见')).toBeNull();
});

test('review opens the saved source for the exact file and retains it across tabs', async () => {
  const { user, load, act, container } = setup('review:b/note', { ...diff, tabs: ['diff', 'term', 'check'] });
  const open = screen.getByRole('button', { name: '查看完整文件' });
  load.mockResolvedValue({ seq: 1, data: { rows: [{ n: 1, sign: '', text: untrusted }], total: 164, offset: 0 } });
  await user.click(open);
  const request = { id: 'demo', scene: 'example', file: 1, token: 'matched', source: 'after', offset: 0, limit: 100 };
  expect(load).toHaveBeenLastCalledWith('diff', request);
  expect(screen.getByRole('region', { name: '源文件' }).textContent).toContain(untrusted);
  expect(container.querySelector('script,form,.diff-line,textarea')).toBeNull();
  await user.click(screen.getByText('下一页'));
  expect(load).toHaveBeenLastCalledWith('diff', { ...request, offset: 100 });
  await user.click(screen.getByText('修改前'));
  expect(load).toHaveBeenLastCalledWith('diff', { ...request, source: 'before' });
  await user.click(screen.getByRole('tab', { name: '验证' }));
  await user.click(screen.getByRole('tab', { name: '文件' }));
  expect(load).toHaveBeenLastCalledWith('diff', request);
  await user.selectOptions(screen.getByLabelText('选择文件'), '0');
  expect(load).toHaveBeenLastCalledWith('diff', { ...request, file: 0, token: 'unmatched' });
  await user.click(screen.getByText('返回差异'));
  expect(screen.getByTitle('a/note').getAttribute('aria-pressed')).toBe('true');
  expect(act).not.toHaveBeenCalled();
});

test('an obsolete or ambiguous source link does not silently read another file', () => {
  const { load } = setup('source:note', diff);
  expect(screen.getByText('此文件已不在变更列表中。')).toBeTruthy();
  expect(load).not.toHaveBeenCalled();
});

test('a live plan stays inert and a passed check cannot mask an unverified task', async () => {
  const { user, act, container } = setup('plan', {
    tabs: ['diff','term','check','plan'], plan: [untrusted], canControl: false, verdict: 'notVerified',
    previewProject: 'shop',
  });
  expect(screen.getByRole('tab', { name: '计划', selected:true })).toBeTruthy();
  expect(screen.getByText(untrusted)).toBeTruthy();
  expect(container.querySelector('script,form')).toBeNull();
  await user.click(screen.getByRole('tab', { name: '验证' }));
  expect(screen.getByText('任务未验证')).toBeTruthy();
  expect(screen.getByRole('link').getAttribute('href')).toBe('#/monitor/delivery?project=demo');
  expect(screen.getByText('可以编译')).toBeTruthy();
  expect(act).not.toHaveBeenCalled();
});

test('the terminal pages through plain read-only text and never runs a command', async () => {
  const { container, load, act, user } = setup('term');
  const output = await screen.findByRole('region', { name: '终端输出' });
  expect(output.textContent).toBe(untrusted);
  expect(container.querySelector('form,script,textarea,input,[contenteditable]')).toBeNull();
  expect(load).toHaveBeenCalledWith('output', { id: 'demo', offset: 0, limit: 100, scene: 'example' });
  await user.click(screen.getByText('下一页'));
  expect(load).toHaveBeenLastCalledWith('output', { id: 'demo', offset: 100, limit: 100, scene: 'example' });
  expect(act).not.toHaveBeenCalled();
});

test('navigates tabs, reads checks and logs, resizes and closes with the keyboard', async () => {
  const { user, load, close } = setup('term');
  expect(screen.getAllByRole('tab')).toHaveLength(5);
  screen.getByRole('tab', { name: '终端' }).focus();
  await user.keyboard('{ArrowRight}');
  expect(screen.getByRole('tab', { name: '验证', selected: true })).toBe(document.activeElement);
  expect(screen.getByText('可以编译')).toBeTruthy();
  load.mockResolvedValue({ seq: 1, data: { rows: [{ at: '12:11', text: untrusted }], total: 1, offset: 0 } });
  await user.keyboard('{End}');
  expect(await screen.findByText(untrusted)).toBeTruthy();
  expect(load).toHaveBeenLastCalledWith('log', { id: 'demo', offset: 0, limit: 100, scene: 'example' });
  await user.keyboard('{Tab}{Enter}');
  expect(screen.getByRole('button', { name: '还原面板' })).toBe(document.activeElement);
  await user.keyboard('{Tab}{Enter}');
  expect(close).toHaveBeenCalledOnce();
});

test('preview selects a local table element and can reference it without any navigation', async () => {
  const { user, act, container } = setup('');
  expect(screen.getByRole('tab', { name: '预览', selected: true })).toBeTruthy();
  expect(screen.getByText(untrusted)).toBeTruthy();
  expect(container.querySelector('iframe,form,script,a,img,object,embed')).toBeNull();
  await user.click(screen.getByRole('button', { name: '优惠' }));
  await user.click(screen.getByText('引用到对话'));
  expect(act).toHaveBeenCalledExactlyOnceWith({
    type: 'message', id: 'demo', text: '请检查网页预览中「对账单」的「优惠」。', queue: false,
  });
  expect(await screen.findByText('已引用到对话')).toBeTruthy();
});

test('language changes keep the selected preview element and do not translate its content', async () => {
  const { user, act } = setup('preview');
  const selected = screen.getByRole('button', { name: '优惠' });
  selected.focus();
  await user.keyboard('{Enter}');
  update(() => { setLanguage('en'); });
  expect(document.activeElement).toBe(selected);
  expect(screen.getByRole('button', { pressed: true, name: '优惠' })).toBe(selected);
  expect(screen.getByRole('tab', { name: 'Preview', selected: true })).toBeTruthy();
  expect(screen.getByText('Selected “优惠”')).toBeTruthy();
  expect(screen.getByRole('region', { name: 'Reconciliation details' }).textContent).toContain(untrusted);
  expect(act).not.toHaveBeenCalled();
  await user.keyboard('{Tab}{Enter}');
  expect(act).toHaveBeenCalledExactlyOnceWith({
    type: 'message', id: 'demo', text: 'Please check “优惠” in the “对账单” web preview.', queue: false,
  });
  await screen.findByText('Added to the chat');
  update(() => { setLanguage('zh-CN'); });
  expect(screen.getByText('已引用到对话')).toBeTruthy();
  expect(screen.getByText('已选「优惠」')).toBeTruthy();
  expect(act).toHaveBeenCalledOnce();
});

test('tab selection, panel size, output and current page survive a live language change', async () => {
  const { user, load } = setup('term');
  await user.click(await screen.findByText('下一页'));
  await user.click(screen.getByRole('button', { name: '放大面板' }));
  const tab = screen.getByRole('tab', { name: '终端' });
  tab.focus();
  update(() => { setLanguage('en'); });
  expect(screen.getByRole('complementary', { name: 'Session details' }).dataset.wide).toBe('true');
  expect(screen.getByRole('tab', { name: 'Terminal', selected: true })).toBe(tab);
  expect(document.activeElement).toBe(tab);
  expect(screen.getByRole('button', { name: 'Restore panel' })).toBeTruthy();
  expect(screen.getByRole('region', { name: 'Terminal output' }).textContent).toBe(untrusted);
  expect(screen.getByText('cargo check')).toBeTruthy();
  expect(screen.getByText('完成')).toBeTruthy();
  expect(screen.getByText('Lines 101–101 of 101')).toBeTruthy();
  expect(load).toHaveBeenCalledTimes(2);
  await user.keyboard('{ArrowRight}');
  expect(screen.getByRole('tab', { name: 'Checks', selected: true })).toBe(document.activeElement);
  expect(screen.getByRole('heading', { name: /Acceptance criteria.*1 \/ 1 passed/ })).toBeTruthy();
  expect(screen.getByText('可以编译')).toBeTruthy();
  load.mockResolvedValue({ seq: 1, data: { rows: [{ at: '12:11', text: untrusted }], total: 1, offset: 0 } });
  await user.keyboard('{End}');
  expect((await screen.findByRole('list', { name: 'Raw log' })).textContent).toContain(untrusted);
  await user.keyboard('{Home}');
  expect(screen.getByRole('tab', { name: 'Changes', selected: true })).toBe(document.activeElement);
  expect(screen.getByText('0 files')).toBeTruthy();
});

test('a local preview cannot request a URL or forward a read-only session', async () => {
  setLanguage('en');
  const { user, act, container } = setup('preview', { tabs: ['preview'], canControl: true, previewProject: 'shop' });
  const field = await screen.findByRole('textbox', { name: 'Local port' });
  expect(screen.queryByRole('checkbox')).toBeNull();
  await user.clear(field);
  await user.type(field, 'http://localhost:8080');
  const button = screen.getByRole('button', { name: 'Open preview' });
  expect(button.hasAttribute('disabled')).toBe(true);
  await user.clear(field);
  await user.type(field, '8080');
  await user.click(button);
  expect(act).toHaveBeenCalledWith({ type:'openPreview', project:'shop', port:8080 });
  await user.click(screen.getByRole('button', { name: 'Read selection' }));
  expect(await screen.findByText(untrusted)).toBeTruthy();
  expect(container.querySelector('iframe, script, form')).toBeNull();
  expect(act).toHaveBeenCalledTimes(1);
  await user.type(screen.getByRole('textbox', {name:'Comment on this element'}),'Make it shorter');
  await user.click(screen.getByRole('button', {name:'Add to chat'}));
  expect(act).toHaveBeenLastCalledWith({type:'citePreview',id:'demo',revision:'picked',text:'Make it shorter'});
});

test('an eligible local project preview opens without entering a server port', async () => {
  setLanguage('en');
  const { user, act } = setup('preview', {
    tabs: ['preview'], canControl: true, previewProject: 'shop', mode: 'each',
  });
  await user.click(screen.getByRole('checkbox'));
  expect(screen.queryByRole('textbox', { name: 'Local port' })).toBeNull();
  await user.click(screen.getByRole('button', { name: 'Open preview' }));
  expect(act).toHaveBeenCalledWith({ type: 'openPreview', project: 'shop', port: 0, sourceSession: 'demo' });
});

test('keeps the original outcome separate from a reviewed specification and file publication', async () => {
  setLanguage('en');
  const { container, act, user } = setup('check', {
    tabs: ['check'], verdict: 'failed', canControl: true,
    checks: { total: 1, passed: 0, running: 0 },
    publication: { applied: [untrusted], conflicts: [], pending: [], revised: true },
    criteria: [{ name: 'Total equals 25', state: 'bad', from: 'session', verification: {
      baseline: 'prior', snapshot: 'candidate-revision', inputsSha256: 'digest',
      original: 'failed', candidate: 'passed', changed: ['tests/test_total.py'],
      helpers: [], added: [], review: [], omitted: 0,
    } }],
  });
  expect(screen.getByText('Original tests · failed')).toBeTruthy();
  expect(screen.getByText('Proposed tests · passed')).toBeTruthy();
  expect(screen.getByText(/Files written to disk/)).toBeTruthy();
  expect(screen.getByText(/revised specification passed/)).toBeTruthy();
  await user.click(screen.getByText('Check inputs and affected files'));
  expect(screen.getByText('tests/test_total.py')).toBeTruthy();
  expect(screen.getByText('candidate-revision')).toBeTruthy();
  update(() => { setLanguage('zh-CN'); });
  expect(screen.getByText('原测试 · 失败')).toBeTruthy();
  expect(screen.getByText('候选测试 · 通过')).toBeTruthy();
  expect(screen.getByText(/已写入磁盘/)).toBeTruthy();
  expect(container.querySelector('script,form')).toBeNull();
  expect(act).not.toHaveBeenCalled();
});

test('flags mixed files even when the candidate command passed', () => {
  setLanguage('en');
  setup('check', {
    tabs: ['check'], verdict: 'notVerified', canControl: true,
    checks: { total: 1, passed: 0, running: 0 },
    publication: { pending: ['package.json'], applied: [], conflicts: [], revised: false },
    criteria: [{ name: 'Build', state: 'idle', from: 'session', verification: {
      baseline: 'prior', snapshot: 'current', inputsSha256: 'digest', candidate: 'passed',
      changed: [], helpers: [], added: [], review: ['package.json'], omitted: 0,
    } }],
  });
  expect(screen.getByText(/Review the changed runner/)).toBeTruthy();
  expect(screen.getByText('Task not verified')).toBeTruthy();
  expect(screen.getByText(/Files awaiting publication/)).toBeTruthy();
  expect(screen.queryByText(/Files written to disk/)).toBeNull();
});
