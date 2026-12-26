import type { MemoryAction, MemoryData, MemoryDraft, MemoryRecord } from '../../domain/memory';
import type { Result } from '../contract';
import { MEMORY_DOTS } from './memory-dots';
import { getLocale, type Locale } from '../../i18n/language';

function fixtures(en: boolean) {
  const local = (zh: string, english: string) => en ? english : zh;
  const drafts: MemoryDraft[] = [
    {
      id: 'draft-1', text: local('退款拆成多笔时，差的一分钱算在最后一笔', 'Apply the rounding cent to the last partial refund'),
      why: local('昨天修退款，两次都错在这里，改成这样才通过。', 'Both refund fixes failed here yesterday. This change passed.'),
    },
    {
      id: 'draft-2', text: local('改表之前，先看迁移脚本是不是正在跑', 'Check for active migrations before changing tables'),
      why: local('你昨天说：“上次就是没看，把迁移跑断了”', 'Yesterday you said, “I missed this last time and broke the migration.”'),
    },
    {
      id: 'draft-3', text: local('每天凌晨 2 点对账，那时别发布', 'Avoid releases during daily reconciliation at 2 AM'),
      why: local('从仓库的定时任务里读到的，没人确认过。', 'From a scheduled repository task. Nobody has confirmed this.'),
    },
  ];

  function record(id: string, topic: string, text: string, x: number, y: number, depth: number, label?: string): MemoryRecord {
    return {
      id, topic, text, x, y, depth, label, pinned: false, source: '“' + text + '”',
      history: [
        { mark: 'you', text: local('你在项目会话里说过', 'You mentioned this in a project session'), when: local('上周', 'Last week') },
        { mark: 'now', text: local('在相关任务中用过', 'Applied in a related task'), when: local('昨天', 'Yesterday') },
      ],
      except: en ? `When unrelated to ${topic.toLowerCase()}` : `任务与${topic}无关时`,
      cues: [topic],
      verify: local('先核对当前项目约定', 'Check project conventions first'), external: false,
    };
  }

  function shop(): MemoryRecord[] {
    const primary = record('m-142',
      local('对外消息', 'Public messages'),
      local('对外消息加了新字段，2.3 版客户端也必须能读', 'Clients on 2.3 must still read public messages after fields are added'), 2.7, 9, 0,
      local('2.3 也要能读', 'Support 2.3'));
    primary.source = local('“线上还有客户在用 2.3，不能让他们读不了”', '“Some customers still run 2.3 in production. Keep messages readable for them.”');
    primary.history = [
      { mark: 'you', text: local('你说的', 'You said this'), when: local('11 月 3 日', 'Nov 3') },
      { mark: 'ok', text: local('旧版读取测试证实了', 'Confirmed by a legacy client test'), when: local('11 月 5 日', 'Nov 5') },
      { mark: 'now', text: local('优惠明细任务里用了 2 次', 'Used twice in the discount task'), when: local('今天', 'Today') },
    ];
    primary.except = local('只改内部日志的字段时', 'When only internal log fields change');
    primary.cues = ['src/message/', 'OrderCreated', local('旧版兼容', 'Legacy compatibility')];
    primary.verify = local('tests/compat_v23.rs 还在', 'tests/compat_v23.rs still exists');
    primary.external = true;
    const featured = [
      primary,
      record('m-143',
        local('支付', 'Payments'),
        local('金额一律用整数分', 'Always store amounts in integer cents'), 14.5, 17, 0,
        local('金额用整数分', 'Integer cents')),
      {
        ...record('m-144', local('构建和环境', 'Build environment'), local('交付前先跑 just check', 'Run just check before delivery'), 52, 8, 0, local('先跑 just check', 'Run just check')), pinned: true,
      },
      record('m-145',
        local('你的习惯', 'Your preferences'),
        local('汇报时先说结论，再说依据', 'Give the conclusion first, then supporting evidence'), 76.9, 13, 0,
        local('先说结论', 'Result first')),
      record('m-146',
        local('外部服务', 'Services'),
        local('支付服务的新地址还要核对', 'Verify the new payment service address'), 89, 50, 1,
        local('地址待核对', 'Verify URL')),
      record('m-147',
        local('发布流程', 'Releases'),
        local('旧发布脚本只允许回退时用', 'Use the old release script only for rollbacks'), 27, 90, 3,
        local('旧发布脚本', 'Old release script')),
    ];
    const topics = [
      [local('对外消息', 'Public messages'), 11, local('消息版本', 'message versions')],
      [local('支付', 'Payments'), 27, local('结算方式', 'settlement methods')],
      [local('发布流程', 'Releases'), 18, local('发布窗口', 'release windows')],
      [local('数据库', 'Database'), 26, local('迁移脚本', 'migration scripts')],
      [local('构建和环境', 'Build environment'), 23, local('构建参数', 'build parameters')],
      [local('测试', 'Tests'), 22, local('回归用例', 'regression cases')],
      [local('你的习惯', 'Your preferences'), 16, local('交付说明', 'delivery notes')],
      [local('外部服务', 'Services'), 19, local('调用范围', 'call scope')],
    ] as const;
    const areas = [
      local('订单', 'orders'),
      local('库存', 'inventory'),
      local('结算', 'settlement'),
      local('退款', 'refunds'),
      local('对账', 'reconciliation'),
      local('登录', 'sign-in'),
      local('配送', 'shipping'),
      local('优惠', 'discounts'),
      local('发票', 'invoicing'),
    ];
    const rules = en ? ['Before edits, check', 'Before committing, review', 'During handoff, document'] : ['改动前先核对', '提交前复查', '交接时注明'];
    let offset = 0;
    const more = topics.flatMap(([topic, count, subject]) => Array.from({ length: count }, (_, i) => {
      const [x, y, depth] = MEMORY_DOTS[offset++]!;
      const area = areas[i % areas.length]!;
      const rule = rules[Math.floor(i / areas.length)]!;
      const text = en ? `${rule} ${subject} for ${area}` : `${area}模块${rule}${subject}`;
      return record('m-' + (200 + offset), topic, text, x, y, depth);
    }));
    return [...featured, ...more];
  }

  const core = shop();
  const admin = record('m-18', local('报表', 'Reports'), local('对账单导出的列和页面一致', 'Match exported columns to the statement page'),
    20, 16, 0, local('导出列一致', 'Match columns'));
  const approved = drafts.map(draft => {
    const value = record(draft.id, local('你的习惯', 'Your preferences'), draft.text, 25 + Number(draft.id.at(-1)) * 10, 4, 0);
    value.source = draft.why;
    value.history = [{ mark: 'ok', text: local('你确认了整理建议', 'You approved this suggestion'), when: local('刚刚', 'Just now') }];
    return value;
  });
  const records = new Map([...core, admin, ...approved].map(item => [item.id, item]));
  return { records, core, admin, drafts };
}

const catalog = { 'zh-CN': fixtures(false), en: fixtures(true) };
type Change = { kind: 'edit'; previous?: string } | { kind: 'pin'; pinned: boolean };
type Entry = { id: string; pinned: boolean; text?: string; changes: Change[] };
type Shelf = { records: Entry[]; drafts: string[] };

function entry({ id, pinned }: MemoryRecord): Entry {
  return { id, pinned, changes: [] };
}

// Only edits and pin events are mutable. A user edit remains literal even if
// its text happens to match a bundled record.
function display(item: Entry, locale: Locale): MemoryRecord {
  const base = catalog[locale].records.get(item.id)!;
  const en = locale === 'en';
  const history = [...base.history];
  for (const change of item.changes) {
    const text = change.kind === 'edit' ? (en ? 'Previously: ' : '修改前：') + (change.previous ?? base.text) :
      change.pinned ? (en ? 'You pinned this memory' : '你置顶了这条记忆') : (en ? 'You unpinned this memory' : '你取消了置顶');
    history.push({ mark: 'write', text, when: en ? 'Just now' : '刚刚' });
  }
  return { ...base, pinned: item.pinned, text: item.text ?? base.text, label: item.text === undefined ? base.label : undefined, history };
}

export class MemoryStore {
  private project = 'shop-core';
  private shelves = new Map<string, Shelf>([
    ['shop-core', { records: catalog.en.core.map(entry), drafts: catalog.en.drafts.map(d => d.id) }],
    ['shop-admin', { records: [entry(catalog.en.admin)], drafts: [] }],
    ['infra-tools', { records: [], drafts: [] }],
  ]);

  read(empty: boolean, project = this.project, locale: Locale = getLocale()): MemoryData {
    const shelf = empty ? undefined : this.shelves.get(project);
    return {
      project, projects: [...this.shelves.keys()],
      records: shelf?.records.map(item => display(item, locale)) ?? [],
      drafts: catalog[locale].drafts.filter(d => shelf?.drafts.includes(d.id)),
    };
  }

  act(action: MemoryAction): Result {
    const en = getLocale() === 'en';
    const shelf = this.shelves.get(action.project);
    if (!shelf) return { kind: 'refused', reason: en ? 'Project not found.' : '找不到这个项目' };
    if (action.op === 'project') {
      this.project = action.project;
      return { kind: 'done' };
    }
    if (this.project !== action.project) return { kind: 'stale' };
    if ('text' in action && !action.text.trim()) return { kind: 'refused', reason: en ? 'Enter memory text.' : '请输入记忆内容' };
    if (action.op === 'remember' || action.op === 'dismiss') {
      if (action.id && !shelf.drafts.includes(action.id)) return { kind: 'stale' };
      if (action.op === 'remember') {
        if (!action.id) return { kind: 'stale' };
        shelf.records.unshift({
          id: action.id, text: action.asSuggested ? undefined : action.text.trim(), pinned: false, changes: [],
        });
      }
      shelf.drafts = action.id ? shelf.drafts.filter(id => id !== action.id) : [];
      return { kind: 'done' };
    }
    const item = shelf.records.find(r => r.id === action.id);
    if (!item) return { kind: 'stale' };
    if (action.op === 'delete') {
      if (!action.confirmed) return { kind: 'refused', reason: en ? 'Confirm permanent deletion first.' : '请先确认永久删除' };
      shelf.records = shelf.records.filter(r => r !== item);
    } else if (action.op === 'pin') {
      item.pinned = action.pinned;
      item.changes.push({ kind: 'pin', pinned: item.pinned });
    } else {
      item.changes.push({ kind: 'edit', previous: item.text });
      item.text = action.text.trim();
    }
    return { kind: 'done' };
  }
}
