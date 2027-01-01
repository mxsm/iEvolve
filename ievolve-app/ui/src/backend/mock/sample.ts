import type { Preflight, Project, Session, SessionItem, Status } from '../../domain/types';
import type { Action, Args, Backend, Data, Result, SessionEvent, Snapshot, View } from '../contract';
import { refused } from '../refusal';
import { getLocale, type Locale } from '../../i18n/language';
import {
  clearSampleQueue, localizedPreflight, localizedQueue, localizeProjects, localizeSession, PROJECTS, SESSIONS,
} from './sessions';
import { Changes, checkRange, isLarge, largeCount, resolveRun, unsafeText } from './panel';
import { canonicalCandidate, comparison, delivery, localizedComparison, overview } from './monitor';

import { localizedPacks, packs } from './packs';
import { MemoryStore } from './memory';
import { ToolsStore } from './tools';
import { AccessStore } from './access';

import { SettingsStore } from './settings';
import { SetupStore } from './setup';
import { ErrorStore } from './errors';

const answers = {
  'zh-CN': ['收到。', '先核对任务描述，', '再看项目结构', '和相关测试。', '我会按完成标准', '逐项检查，', '整理需要留意的地方。', '\n\n这是示例回复，', '没有实际修改文件。'],
  en: ['Got it.', ' I’ll review the task,', ' the project structure', ' and the relevant tests.', ' Then I’ll check', ' each acceptance criterion', ' and flag concerns.', '\n\nThis is a sample reply.', ' No files were changed.'],
};

function say(zh: string, en: string) {
  return getLocale() === 'en' ? en : zh;
}

function page<T>(rows: T[], { offset, limit }: { offset: number; limit: number }) {
  checkRange({ offset, limit });
  return { rows: rows.slice(offset, offset + limit), total: rows.length, offset };
}

function summary({ files, output: _output, log: _log, ...session }: Session, scene?: string) {
  if ((scene === 'desktop' || scene === 'thinking') && session.id === 'order') {
    // A scrollable multi-turn conversation for desktop and DPI reviews.
    session.queued = undefined;
    session.criteria = [];
    session.modelChoice = { model: 'local-coder-30b', effort: 'high' };
    session.items = [
      { kind: 'user', text: say('检查一下订单消息里优惠明细的格式。老版本的客户端还在使用，先确认兼容性。', 'Review the discount breakdown in order events. Check compatibility with older clients first.') },
      { kind: 'step', icon: 'eye', text: say('已读取 3 个文件', 'Read 3 files'), detail: ['order_created.rs','version.rs','messages.md'] },
      { kind: 'text', text: say('目前订单消息只带优惠总额，消费者还不能区分优惠券和活动折扣。版本判断已经集中在 `version.rs`，可以在这里处理新老客户端的差异。', 'Order events only include the total discount. The version check in `version.rs` can distinguish older clients.') },
      { kind: 'user', text: say('如果同时有优惠券和活动折扣，怎么区分？', 'How do we distinguish coupons from promotions?') },
      { kind: 'text', text: say('每笔优惠单独记录类型、来源和金额。同一笔订单可以有多条明细，金额继续用整数分表示，这样就能直接核对它们的合计。', 'Keep the type, source, and amount for each discount. Use integer cents to compare the sum with the total.') },
      { kind: 'step', icon: 'eye', text: say('已查看兼容性测试', 'Inspected compatibility tests'), open: 'check' },
      { kind: 'user', text: say('先保留原来的总额，确保对账逻辑也能正常用。', 'Keep the existing total for reconciliation.') },
      { kind: 'text', text: say('会保留原有总额。我会补一条同时使用两种优惠的测试，再让两个版本的客户端各读一次消息。', 'I’ll keep the total, add a test combining the two discount types, and read the event with both client versions.') },
      ...session.items.filter(item => item.kind !== 'memory'),
    ];
    if (scene === 'thinking') {
      session.items = session.items.slice(0,4);
      session.commands = [];
      session.checks = { ...session.checks, running:0, total:0, passed:0 };
    }
  }
  if (scene === 'unsafe') {
    session.items = [...session.items, { kind: 'text', text: unsafeText }];
    if (!session.tabs.includes('log')) session.tabs = [...session.tabs, 'log'];
  }
  if (scene === 'long') {
    const english = getLocale() === 'en';
    session.items = Array.from({ length: 1000 }, (_, i) => ({
      kind: i % 2 ? 'text' : 'user', text: english ? `Message ${i + 1}. Check order fields and compatibility tests.` : `第 ${i + 1} 条消息，核对订单字段和兼容性测试。`,
    }));
  }
  const changes = files.map(({ lines, ...file }, i) => {
    if (scene === 'unsafe' && i === 0) file.name = unsafeText + '.rs';
    if (isLarge(session.id, i, scene)) return { ...file, add: largeCount, del: 0, count: largeCount };
    return { ...file, count: lines.length };
  });
  return { ...session, files: changes };
}

/** Every instance owns its data. Only UI preferences survive an application restart. */
export class SampleBackend implements Backend {
  private setup = new SetupStore();
  private settings = new SettingsStore();
  private errors = new ErrorStore();
  private packs = structuredClone(packs);
  private memory = new MemoryStore();
  private tools = new ToolsStore();
  private access = new AccessStore();

  private preflight(args: Args<'home'>, locale = getLocale()): Preflight {
    const english = locale === 'en';
    const base = localizedPreflight(locale);
    const project = args.project ?? 'shop-core';
    const records = this.memory.read(false, project, locale).records;
    const task = args.text?.trim() || base.sample;
    // A sample prompt can already be in the composer when the language changes.
    const sample = task === base.sample || task === localizedPreflight(english ? 'zh-CN' : 'en').sample;
    const carried: Preflight['carried'] = [];
    for (const record of records) {
      const index = ['m-142', 'm-143', 'm-144'].indexOf(record.id);
      if (!record.pinned && !(sample && (index === 0 || index === 1))) continue;
      const original = base.carried[index];
      const pinned = record.external
        ? (english ? 'Pinned by you. Sharing with external models is allowed.' : '你置顶的。你允许它发给外部模型')
        : (english ? 'Pinned by you. Kept on this device.' : '你置顶的。只留在本机');
      carried.push({
        kind: 'mem', text: record.label && original ? original.text : record.text, local: !record.external,
        note: record.pinned ? pinned : original?.note ?? (english ? 'From this project' : '来自这个项目'),
      });
    }
    if (project === 'shop-core') localizedPacks(this.packs, locale).forEach((pack, i) => {
      if (pack.enabled && [/订单消息|对外消息|(?:order|public) message/i, /退款|refund/i, /对账|reconcil/i][i]?.test(task)) {
        carried.push({ kind: 'pack', text: pack.name, note: pack.description });
      }
    });
    const criteria: Preflight['criteria'] = sample && project === 'shop-core'
      ? base.criteria.filter(item => item.mark !== 'mem' || records.some(record => record.id === 'm-142'))
      : [
        { name: task, from: english ? 'Your request' : '你说的', how: english ? 'Check against your description' : '按任务描述核对结果', mark: 'you' },
        { name: english ? 'No new test failures' : '原有测试没有新增失败', from: english ? 'Project requirement' : '项目必测',
          how: english ? 'Run project tests' : '运行项目测试', mark: 'folder' },
      ];
    return { ...base, criteria, carried };
  }

  private projects: Project[] = structuredClone(PROJECTS);
  private sessions = new Map(Object.entries(structuredClone(SESSIONS)));
  private events = new Map<string, SessionEvent[]>();
  private followers = new Set<(event: SessionEvent) => void>();
  private listeners = new Set<(view: View) => void>();
  private timers = new Map<string, ReturnType<typeof setInterval>>();
  private nextTask = 1;
  private changes = new Changes();
  private selected?: string;
  private decision?: Data<'delivery'>['decision'];

  private session(id: string) {
    const session = this.sessions.get(id);
    if (!session) throw new Error(say('找不到这个会话', 'Session not found'));
    return session;
  }

  // Keep both snapshots at task creation. Later memory or pack edits must not
  // alter the decisions shown for an already running task.
  private plans = new Map<string, Record<Locale, Preflight>>();
  private replies = new WeakMap<SessionItem, number>();

  private display(session: Session) {
    const locale = getLocale();
    const plan = this.plans.get(session.id)?.[locale];
    const view = plan ? {
      ...session, carried: plan.carried, usage: say('上下文用了 1%', '1% of context used'),
      hint: session.running ? say('插一句话，它做完手上这步就会看到', 'Send a message for the next step') : say('接着说', 'Continue the conversation'),
      criteria: plan.criteria.map(({ name, from, how }) => ({ name, from, how, state: 'idle' as const })),
    } : localizeSession(session);
    if (locale === 'en') {
      const items = view.items.map((item, i) => {
        const original = session.items[i]!;
        const progress = this.replies.get(original);
        if (progress !== undefined) return { kind: 'text' as const, text: answers.en.slice(0, progress).join('') };
        if (plan && item.kind === 'text' && item.text === '已中断，保留已有对话。') {
          return { ...item, text: 'Interrupted. Your conversation was kept.' };
        }
        return item;
      });
      return { ...view, items };
    }
    return view;
  }

  private readers: { [V in View]: (args: Args<V>) => Data<V> } = {
    overview: () => overview(this.projects, this.sessions),
    delivery: () => delivery(this.session('order'), this.decision),
    evidence: () => { throw new Error('No journal in the sample client'); },
    compare: () => localizedComparison(this.selected),
    comparison: () => { throw new Error('No isolated runs in the sample client'); },
    knowledge: () => { throw new Error('Use the sample memory and pack views'); },
    equipment: () => { throw new Error('Use the sample tools view'); },
    preferences: () => { throw new Error('Use the sample settings view'); },
    projectSettings: () => { throw new Error('Use the sample settings view'); },
    userData: () => { throw new Error('Use the sample settings view'); },
    previewPick: () => null,
    tray: () => [],
    nativeConnections: () => { throw new Error('Use the runtime for native connections'); },
    projectAccess: () => { throw new Error('Use the sample access view'); },
    knowledgeReview: () => null,
    composer: ({ files }) => ({ branch: 'main', limited: false, files: files ? [
      'README.md', 'src/orders/Message.ts', 'src/orders/Message.test.ts', 'src/orders/Cart.tsx',
      'src/orders/Cart.test.tsx', 'src/config.ts', 'docs/New checkout.md', 'assets/checkout.png',
    ] : [] }),
    home: args => this.preflight(args),
    updates: () => { throw new Error('Use the sample settings view'); },
    setup: ({ scene }) => this.setup.read(scene),
    settings: () => this.settings.read(),
    errors: () => this.errors.read(),
    packs: ({ scene }) => scene === 'empty' ? [] : localizedPacks(this.packs),
    memory: ({ scene }) => this.memory.read(scene === 'empty'),
    tools: ({ scene }) => this.tools.read(scene === 'empty'),
    access: ({ scene }) => this.access.read(scene === 'empty', this.session('tokio').items.some(i => i.kind === 'approval')),
    projects: ({ scene }) => scene === 'empty' ? [] : localizeProjects(this.projects),
    session: ({ id, scene }) => summary(this.display(this.session(id)), scene),
    diff: args => this.changes.page(this.session(args.id), args),
    output: args => {
      const { output } = this.session(args.id);
      return page(args.scene === 'unsafe' ? [unsafeText, ...output] : output, args);
    },
    log: args => {
      const { log } = this.session(args.id);
      return page(args.scene === 'unsafe' ? [{ at: '14:35:00', text: unsafeText }, ...log] : log, args);
    },
  };

  async load<V extends View>(view: V, args: Args<V>): Promise<Snapshot<Data<V>>> {
    if (args.scene === 'slow') await new Promise(resolve => setTimeout(resolve, 1800));
    if (args.scene === 'failed') throw new Error(say('加载失败，请重试', 'Loading failed. Try again.'));
    const seq = 'id' in args && typeof args.id === 'string' ? this.events.get(args.id)?.length ?? 0 : 0;
    return { seq, data: structuredClone(this.readers[view](args)) };
  }

  onChanged(listener: (view: View) => void) {
    this.listeners.add(listener);
    return () => { this.listeners.delete(listener); };
  }

  follow(id: string, after: number, listener: (event: SessionEvent) => void) {
    const receive = (event: SessionEvent) => {
      if (event.id === id && event.seq > after) listener(event);
    };
    this.followers.add(receive);
    // Replay changes that arrived between taking the snapshot and subscribing.
    this.events.get(id)?.slice(after).forEach(receive);
    return () => { this.followers.delete(receive); };
  }

  private changed(id: string) {
    const history = this.events.get(id) ?? [];
    const event: SessionEvent = { id, seq: history.length + 1, kind: 'changed' };
    history.push(event);
    this.events.set(id, history);
    this.followers.forEach(receive => receive(event));
    this.listeners.forEach(refresh => {
      refresh('projects');
      refresh('overview');
      if (id === 'tokio') refresh('access');
      if (id === 'order') refresh('delivery');
      if (id === 'recon') refresh('compare');
    });
  }

  private status(session: Session, status: Status) {
    session.running = status === 'now';
    session.hint = session.running ? '插一句话，它做完手上这步就会看到' : '接着说';
    const entry = this.projects.flatMap(p => p.sessions).find(s => s.id === session.id);
    if (entry) {
      entry.status = status;
      entry.when = new Date().toISOString();
    }
  }

  private stop(id: string) {
    clearInterval(this.timers.get(id));
    this.timers.delete(id);
  }

  private reply(session: Session, text: string) {
    const { id } = session;
    this.stop(id);
    this.status(session, 'now');
    let progress = 1;
    const reply: SessionItem = { kind: 'text', text: answers['zh-CN'][0]! };
    this.replies.set(reply, progress);
    session.items.push({ kind: 'user', text }, reply);
    this.timers.set(id, setInterval(() => {
      reply.text += answers['zh-CN'][progress++];
      this.replies.set(reply, progress);
      if (progress === answers['zh-CN'].length) {
        this.stop(id);
        if (session.queued) {
          const queued = localizedQueue(session)!;
          clearSampleQueue(session);
          delete session.queued;
          this.reply(session, queued);
        } else {
          this.status(session, 'done');
        }
      }
      this.changed(id);
    }, 500));
  }

  private start(action: Extract<Action, { type: 'start' }>): Result {
    const project = this.projects.find(p => p.name === action.project);
    const text = action.text.trim();
    if (!project || !text) return refused('task_required');
    const id = 'task-' + this.nextTask++;
    const name = [...text].slice(0, 40).join('');
    const plan = { 'zh-CN': this.preflight(action, 'zh-CN'), en: this.preflight(action, 'en') };
    this.plans.set(id, plan);
    const { criteria, carried } = plan['zh-CN'];
    const session: Session = {
      id, project: project.name, name, who: action.who, mode: action.mode,
      checks: { passed: 0, running: 0, total: criteria.length },
      criteria: criteria.map(({ name, from, how }) => ({ name, from, how, state: 'idle' })),
      carried: structuredClone(carried), usage: '上下文用了 1%', running: true,
      items: [], hint: '', tabs: ['diff', 'term', 'check'], panelOpen: false,
      files: [], commands: [], output: [], log: [], scope: [],
    };
    this.sessions.set(id, session);
    project.sessions.unshift({ id, name, status: 'now', when: new Date().toISOString() });
    this.reply(session, text);
    this.changed(id);
    return { kind: 'done', session: id };
  }

  async act(action: Action): Promise<Result> {
    if (action.type === 'nativeConnection' || action.type === 'completeNativeSetup') return refused('operation_unavailable');
    if (action.type === 'updates' || action.type === 'chooseProject' || action.type === 'finishSetup' || action.type === 'reviewFiles') {
      return refused('operation_unavailable');
    }
    if (action.type === 'forgetProject') {
      const index = this.projects.findIndex(project => (project.id ?? project.name) === action.id);
      if (index < 0) return { kind: 'stale' };
      this.projects.splice(index, 1);
      this.listeners.forEach(refresh => refresh('projects'));
      return { kind: 'done' };
    }
    if (action.type === 'error' || action.type === 'setup' || action.type === 'settings') {
      const result = action.type === 'error' ? this.errors.act(action) :
        action.type === 'setup' ? this.setup.act(action) : this.settings.act(action);
      if (result.kind === 'done') this.listeners.forEach(refresh => refresh(action.type === 'error' ? 'errors' : action.type));
      return result;
    }
    if (this.setup.read().readOnly) {
      if (action.type === 'start') return this.start({ ...action, mode: 'read', who: 'native' });
      if (action.type === 'resolve' || action.type === 'choose' || action.type === 'extra' ||
          action.type === 'tools' || (action.type === 'approve' && action.allow)) {
        return refused('read_only');
      }
    }
    if (action.type === 'pack') {
      const pack = this.packs.find(p => p.name === action.name);
      if (!pack || pack.enabled === action.enabled) return { kind: 'stale' };
      pack.enabled = action.enabled;
      this.listeners.forEach(refresh => { refresh('packs'); refresh('home'); });
      return { kind: 'done' };
    }
    if (action.type === 'memory' || action.type === 'tools' || action.type === 'access') {
      const result = action.type === 'memory' ? this.memory.act(action) :
        action.type === 'tools' ? this.tools.act(action) : this.access.act(action);
      if (result.kind === 'done') this.listeners.forEach(refresh => {
        refresh(action.type);
        if (action.type === 'memory') refresh('home');
      });
      return result;
    }
    if (action.type === 'extra') {
      this.decision = action.decision;
      this.listeners.forEach(refresh => refresh('delivery'));
      return { kind: 'done' };
    }
    if (action.type === 'choose') {
      const entry = this.projects.flatMap(p => p.sessions).find(s => s.id === 'recon');
      if (this.selected || !entry) return { kind: 'stale' };
      const who = canonicalCandidate(action.who);
      if (!comparison.candidates.some(c => c.who === who)) return refused('result_missing');
      this.selected = who;
      entry.status = 'done';
      entry.when = new Date().toISOString();
      this.changed(entry.id);
      return { kind: 'done' };
    }
    if (action.type === 'start') return this.start(action);
    if (action.type === 'undo' || action.type === 'answer' || action.type === 'proceed' ||
      action.type === 'pauseRun' || action.type === 'resumeRun' ||
      action.type === 'openPreview' || action.type === 'citePreview' ||
      action.type === 'configure' || action.type === 'projectSetting' ||
      action.type === 'manageAccess' || action.type === 'manageTools' || action.type === 'manageKnowledge' ||
      action.type === 'compare' || action.type === 'selectResult' || action.type === 'endComparison' ||
      action.type === 'recoverTask' || action.type === 'takeOver' || action.type === 'mapChange') return refused('operation_unavailable');
    const session = this.sessions.get(action.id);
    if (!session) return refused('session_missing');
    if (action.type !== 'approve' && action.type !== 'comment' && session.items.some(item => item.kind === 'approval')) {
      return refused('approval_required');
    }
    if (action.type === 'comment') {
      const result = this.changes.comment(session, action);
      if (result.kind !== 'done') return result;
      this.listeners.forEach(refresh => refresh('diff'));
    } else if (action.type === 'resolve') {
      const status = resolveRun(session, action.choice);
      if (!status) return { kind: 'stale' };
      this.status(session, status);
      this.listeners.forEach(refresh => refresh('diff'));
    } else if (action.type === 'message') {
      const text = action.text.trim();
      if (!text) return refused('message_required');
      if (action.queue && session.running) {
        session.queued = [session.queued, text].filter(Boolean).join('\n');
      } else {
        this.reply(session, text);
      }
    } else if (action.type === 'queue') {
      if (!session.queued) return { kind: 'stale' };
      if (action.send) this.reply(session, localizedQueue(session)!);
      clearSampleQueue(session);
      delete session.queued;
    } else if (action.type === 'interrupt') {
      if (!session.running) return { kind: 'stale' };
      this.stop(session.id);
      this.status(session, 'bad');
      session.items.push({ kind: 'text', text: '已中断，保留已有对话。' });
      clearSampleQueue(session);
      delete session.queued;
    } else if (action.type === 'skipMemory') {
      const item = session.items[action.index];
      if (item?.kind !== 'memory') return { kind: 'stale' };
      session.items[action.index] = { kind: 'text', text: item.skipped };
      session.criteria = session.criteria.filter(c => !c.from.startsWith('来自记忆'));
      session.carried = session.carried.filter(c => !c.text.includes('2.3'));
      session.checks = {
        passed: session.criteria.filter(c => c.state === 'ok').length,
        running: session.criteria.filter(c => c.state === 'now').length,
        total: session.criteria.length,
      };
    } else {
      const index = session.items.findIndex(item => item.kind === 'approval'
        && item.request.id === action.request && item.request.digest === action.digest);
      if (index < 0) return { kind: 'stale' };
      session.items[index] = { kind: 'text', text: action.allow ? '你允许了这一次下载，正在获取依赖。' : '你拒绝了下载，已停止，没有联网。' };
      this.status(session, action.allow ? 'now' : 'bad');
      const command = session.commands.find(c => c.result === '等你同意');
      if (command) {
        command.state = action.allow ? 'now' : 'bad';
        command.result = action.allow ? '正在获取依赖' : '已拒绝';
      }
    }
    this.changed(session.id);
    return { kind: 'done' };
  }
}
