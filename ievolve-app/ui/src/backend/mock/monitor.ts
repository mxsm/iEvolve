import type { Comparison, Delivery, MonitorTask, Overview, Proof, TrailPoint } from '../../domain/monitor';
import type { Project, Session, SessionSummary, Status } from '../../domain/types';
import { getLocale } from '../../i18n/language';
import { LOG_RS, localizeSession } from './sessions';
import { sampleText, taskNames } from './sessionEnglish';

const labels = new Map([
  ['开始处理订单消息', 'Started the order message update'],
  ['想起 m-142，兼容 2.3', 'Recalled m-142 for 2.3 compatibility'],
  ['写入优惠明细', 'Added discount details'],
  ['核对字段名', 'Verified the field name'],
  ['明细测试通过', 'Discount details test passed'],
  ['原有测试通过', 'Existing tests passed'],
  ['开始试读新消息', 'Started reading the new message'],
  ['2.3 读不了新消息', 'The 2.3 client rejected the message'],
  ['原有测试有 1 项回退', 'One existing test regressed'],
  ['修好回退，212 项通过', 'Regression fixed · 212 tests passed'],
  ['开始升级', 'Started upgrade'], ['核对版本', 'Checked versions'],
  ['申请联网下载依赖', 'Requested network access to fetch dependencies'],
  ['开始对比', 'Started comparison'], ['核对金额', 'Verified amounts'],
  ['测试通过', 'Tests passed'], ['用时达标', 'Time target met'], ['内存达标', 'Memory target met'],
  ['开始统一错误码', 'Started standardizing error codes'],
  ['对外码值未变', 'Public codes unchanged'], ['DSH 断开', 'DSH disconnected'],
  ['开始清理', 'Started cleanup'], ['找到过期开关', 'Found expired flags'],
  ['确认引用已清理', 'Verified all references were removed'], ['终端意外关闭', 'Terminal closed unexpectedly'],
  ['开始任务', 'Task started'], ['终端中断，等待接手', 'Terminal closed · Resume needed'],
  ['DSH 断开，改动已保留', 'DSH disconnected · Edits kept'], ['已停止', 'Stopped'],
  ['三家都做完了，等你挑选', '3 results ready to compare'], ['等你同意联网', 'Needs network access'],
  ['跑旧版读取测试，12 秒', 'Testing 2.3 compatibility · 12 s'], ['正在处理任务', 'Working'],
  ['9 万', '90k'], ['93 万以上', '930k+'], ['28 万', '280k'], ['没说', 'Unknown'], ['12 万', '120k'],
  ['未统计', 'N/A'], ['原生内核', 'Native kernel'], ['原生内核、Codex 和 DSH', 'Native kernel, Codex and DSH'],
  ['现在', 'Now'], ['Codex 请求联网下载依赖', 'Codex requested network access to fetch dependencies'],
  ['用户拒绝了 Codex 安装依赖的请求', 'The user declined the Codex dependency installation request'],
  ['对账提速，三家都做完了', 'All three executors finished the reconciliation task'],
  ['空闲时整理出 3 条记忆', 'Prepared 3 memory suggestions while idle'],
  ['126 万', '1.26M'], ['61 万', '610k'], ['它没说用量', 'Not reported'],
  ['14:10，逐条检查优惠明细，金额以分计。', '14:10 · Checked each discount in cents.'],
  ['14:08，代码与文档一致，字段名是 discount_lines。', '14:08 · Both code and docs use discount_lines.'],
  ['第一次试读失败', 'First read failed'], ['14:13，2.3 无法解析新增字段。', '14:13 · Version 2.3 could not parse the new field.'],
  ['已按客户端版本发送，正在重新试读。', 'Retrying with a message tailored to the client version.'],
  ['14:18，原有 212 项测试全部通过。', '14:18 · All 212 existing tests passed.'],
  ['检查本次全部改动', 'Check all changes'], ['对应改动', 'Related changes'],
  ['按日期分批汇总', 'Group orders by date'], ['改动最小，速度余量较少', 'Smallest change, with less time to spare.'],
  ['按商户并行对账', 'Reconcile merchants in parallel'], ['同样的内存限制下更快，需要并行调度', 'Faster within the memory limit. Requires parallel scheduling.'],
  ['构建整表索引', 'Index the entire table'], ['最快，但超过内存限制', 'Fastest, but exceeds the memory limit.'],
  ['2 个文件，+38 −12', '2 files, +38 −12'], ['4 个文件，+112 −47', '4 files, +112 −47'],
  ['3 个文件，+84 −25', '3 files, +84 −25'], ['峰值超出 0.7 GB', 'Peak usage was 0.7 GB over the limit'],
  ['32 万 token', '320k tokens'], ['61 万 token', '610k tokens'], ['未报告', 'Not reported'],
  ['100 万笔订单的金额均与原版一致', 'All 1 million orders match the original amounts'],
  ['原有 212 项测试全部通过', 'All 212 existing tests passed'], ['三家用时都在 60 秒以内', 'All three finished within 60 seconds'],
]);

function english(text: string) {
  return labels.get(text) ?? sampleText(text);
}

function position(time: string) {
  const minutes = Number(time.slice(0, 2)) * 60 + Number(time.slice(3));
  return (minutes - (13 * 60 + 30)) * 50 / 65;
}

function point(time: string, passed: number, kind: TrailPoint['kind'], title: string): TrailPoint {
  return { time, x: position(time), passed, kind, title };
}

const history: Record<string, TrailPoint[]> = {
  order: [
    point('14:02', 0, 'you', '开始处理订单消息'),
    point('14:04', 0, 'mem', '想起 m-142，兼容 2.3'),
    point('14:07', 0, 'write', '写入优惠明细'),
    point('14:08', 1, 'ok', '核对字段名'),
    point('14:10', 2, 'ok', '明细测试通过'),
    point('14:11', 3, 'ok', '原有测试通过'),
    point('14:12', 3, 'write', '开始试读新消息'),
    point('14:13', 3, 'bad', '2.3 读不了新消息'),
    point('14:15', 2, 'bad', '原有测试有 1 项回退'),
    point('14:18', 3, 'ok', '修好回退，212 项通过'),
  ],
  tokio: [point('14:06', 0, 'you', '开始升级'), point('14:11', 1, 'ok', '核对版本'), point('14:16', 1, 'ask', '申请联网下载依赖')],
  recon: [
    point('13:36', 0, 'you', '开始对比'), point('13:39', 1, 'ok', '核对金额'),
    point('13:42', 2, 'ok', '测试通过'), point('13:47', 3, 'ok', '用时达标'), point('13:53', 4, 'ok', '内存达标'),
  ],
  pay: [point('14:22', 0, 'you', '开始统一错误码'), point('14:29', 1, 'ok', '对外码值未变'), point('14:34', 1, 'bad', 'DSH 断开')],
  flag: [point('14:05', 0, 'you', '开始清理'), point('14:09', 1, 'ok', '找到过期开关'), point('14:15', 2, 'ok', '确认引用已清理'), point('14:31', 2, 'ask', '终端意外关闭')],
};

function activity({ status, id }: SessionSummary, session?: Session) {
  if (status === 'term') return '终端中断，等待接手';
  if (status === 'bad') return session?.items.some(item => item.kind === 'broken') ? 'DSH 断开，改动已保留' : '已停止';
  if (status === 'ask') return id === 'recon' ? '三家都做完了，等你挑选' : '等你同意联网';
  if (id === 'tokio') return '正在获取依赖';
  if (id === 'order' && session?.items.at(-1)?.kind === 'step') return '跑旧版读取测试，12 秒';
  return '正在处理任务';
}

const usage: Record<string, string> = { tokio: '90000', recon: '93 万以上', order: '280000', pay: '没说', flag: '120000' };
const executors = { native: '原生内核', codex: 'Codex', pi: 'Pi', dsh: 'DSH', all: '原生内核、Codex 和 DSH' };
const rank: Record<Status, number> = { ask: 0, now: 1, bad: 2, term: 3, done: 4, idle: 5 };

function task(entry: SessionSummary, session?: Session): MonitorTask {
  const { id, name, status } = entry;
  const doing = activity(entry, session);
  const { total, passed } = session?.checks ?? { total: 4, passed: 4 };
  const points = history[id] ?? [point('14:34', 0, 'you', '开始任务')];
  const kind = status === 'term' ? 'ask' : status === 'done' ? 'ok' : status;
  return {
    id, name, status, doing, project: session?.project, when: entry.when,
    longestRunMs: id === 'order' ? '224000' : undefined,
    readers: id === 'order' ? [
      { state: 'completed', requests: 2, input: '4082', output: '498', usdMicros: '1200' },
      { state: status === 'now' ? 'running' : 'interrupted', requests: 1, input: '2260', output: '192', usdMicros: '780' },
    ] : undefined,
    who: executors[session?.who ?? 'all'], used: usage[id] ?? '未统计',
    route: entry.route ?? `/session/${id}`, total,
    points: [...points, point('14:35', passed, kind, doing)],
  };
}

export function overview(projects: Project[], sessions: Map<string, Session>): Overview {
  const entries = projects.flatMap(p => p.sessions);
  const tasks = entries.filter(entry => entry.status !== 'done')
    .sort((a, b) => rank[a.status] - rank[b.status])
    .map(entry => task(entry, sessions.get(entry.id)));
  const view: Overview = {
    tasks,
    ticks: ['13:30', '13:45', '14:00', '14:15', '14:35'].map(label => ({
      x: position(label), label: label === '14:35' ? '现在' : label,
    })),
    running: tasks.filter(t => t.status === 'now').length,
    waiting: tasks.filter(t => t.status === 'ask').length,
    doneToday: entries.filter(t => t.status === 'done' && t.when && new Date(t.when).toDateString() === new Date().toDateString()).length,
    blockedToday: 1,
    events: [
      { time: '14:16', mark: 'ask', text: 'Codex 请求联网下载依赖' },
      { time: '14:09', mark: 'shield', text: '用户拒绝了 Codex 安装依赖的请求' },
      { time: '13:53', mark: 'ok', text: '对账提速，三家都做完了' },
      { time: '02:40', mark: 'mem', text: '空闲时整理出 3 条记忆' },
    ],
    tokens: [{ who: '原生内核', share: 84, text: '126 万' }, { who: 'Codex', share: 41, text: '61 万' }, { who: 'DSH', text: '它没说用量' }],
  };
  if (getLocale() !== 'en') return view;
  return {
    ...view,
    tasks: tasks.map(task => ({
      ...task, name: taskNames.get(task.id) ?? task.name, doing: english(task.doing),
      who: english(task.who), used: english(task.used),
      points: task.points.map(p => ({ ...p, title: english(p.title) })),
    })),
    ticks: view.ticks.map(tick => ({ ...tick, label: english(tick.label) })),
    events: view.events.map(event => ({ ...event, text: english(event.text) })),
    tokens: view.tokens.map(token => ({ ...token, who: english(token.who), text: english(token.text) })),
  };
}

const evidence: Record<string, Proof[]> = {
  '新消息里有优惠明细': [{ state: 'ok', title: 'cargo test order_created', text: '14:10，逐条检查优惠明细，金额以分计。' }],
  '字段名是 discount_lines': [{ state: 'ok', title: '核对消息定义', text: '14:08，代码与文档一致，字段名是 discount_lines。' }],
  '2.3 版客户端还能读': [
    { state: 'bad', title: '第一次试读失败', text: '14:13，2.3 无法解析新增字段。' },
    { state: 'now', title: 'cargo test --test compat_v23', text: '已按客户端版本发送，正在重新试读。' },
  ],
  '原有测试没有新增失败': [{ state: 'ok', title: 'cargo test', text: '14:18，原有 212 项测试全部通过。' }],
};

export function delivery(session: Session, decision?: Delivery['decision']): Delivery {
  const en = getLocale() === 'en';
  const { checks, files } = session;
  // Match evidence and file associations against the canonical criteria before rendering.
  const view = localizeSession(session);
  return {
    name: view.name, minutes: 17, summary: en ? `${checks.passed} of ${checks.total} checks passed` : `${checks.total} 条标准，${checks.passed} 条通过`,
    items: session.criteria.map(({ name }, i) => {
      const all = name === '原有测试没有新增失败';
      const note = all ? '检查本次全部改动' : '对应改动';
      const proof = evidence[name] ?? [];
      return {
        name: view.criteria[i]!.name, from: view.criteria[i]!.from, note: en ? english(note) : note,
        proof: en ? proof.map(p => ({ ...p, title: english(p.title), text: english(p.text) })) : proof,
        files: view.files.filter((_, index) => all || files[index]!.why.includes(name)),
      };
    }),
    extra: en ? { ...LOG_RS, why: english(LOG_RS.why) } : LOG_RS, decision,
  };
}

export const comparison: Comparison = {
  name: '对账提速到 1 分钟内', question: '每天 100 万笔订单，金额和原来一致，用时不超过 60 秒，内存不超过 2 GB。',
  limitSeconds: 60, limitGb: 2,
  candidates: [
    { who: '原生内核', passed: 4, total: 4, approach: '按日期分批汇总', tradeoff: '改动最小，速度余量较少',
      code: 'for batch in orders.chunks(4096)', seconds: 52, memoryGb: 0.8, changed: '2 个文件，+38 −12', cost: '32 万 token' },
    { who: 'Codex', passed: 4, total: 4, approach: '按商户并行对账', tradeoff: '同样的内存限制下更快，需要并行调度',
      code: 'shops.par_iter().map(reconcile)', seconds: 37, memoryGb: 1.6, changed: '4 个文件，+112 −47', cost: '61 万 token' },
    { who: 'DSH', passed: 3, total: 4, approach: '构建整表索引', tradeoff: '最快，但超过内存限制',
      code: 'orders.collect::<HashMap<_, _>>()', seconds: 29, memoryGb: 2.7, changed: '3 个文件，+84 −25', cost: '未报告', extra: '峰值超出 0.7 GB' },
  ],
  same: ['100 万笔订单的金额均与原版一致', '原有 212 项测试全部通过', '三家用时都在 60 秒以内'],
};

export function canonicalCandidate(who: string) {
  return who === 'Native kernel' ? '原生内核' : who;
}

export function localizedComparison(selected?: string): Comparison {
  if (getLocale() !== 'en') return { ...comparison, selected };
  return {
    ...comparison, name: taskNames.get('recon')!, selected: selected && english(selected),
    question: 'Reconcile 1 million orders per day in 60 seconds or less, using at most 2 GB. Keep all amounts unchanged.',
    candidates: comparison.candidates.map(c => ({
      ...c, who: english(c.who), approach: english(c.approach), tradeoff: english(c.tradeoff),
      changed: english(c.changed), cost: english(c.cost), extra: c.extra && english(c.extra),
    })),
    same: comparison.same.map(english),
  };
}
