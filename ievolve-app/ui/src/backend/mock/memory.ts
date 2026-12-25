import type { MemoryAction, MemoryData, MemoryDraft, MemoryRecord } from '../../domain/memory';
import type { Result } from '../contract';
import { MEMORY_DOTS } from './memory-dots';

const drafts: MemoryDraft[] = [
  { id: 'draft-1', text: '退款拆成多笔时，差的一分钱算在最后一笔', why: '昨天修退款，两次都错在这里，改成这样才通过。' },
  { id: 'draft-2', text: '改表之前，先看迁移脚本是不是正在跑', why: '你昨天说：“上次就是没看，把迁移跑断了”' },
  { id: 'draft-3', text: '每天凌晨 2 点对账，那时别发布', why: '从仓库的定时任务里读到的，没人确认过。' },
];

function record(id: string, topic: string, text: string, x: number, y: number, depth: number, label?: string): MemoryRecord {
  return {
    id, topic, text, x, y, depth, label, pinned: false, source: '“' + text + '”',
    history: [{ mark: 'you', text: '你在项目会话里说过', when: '上周' }, { mark: 'now', text: '在相关任务中用过', when: '昨天' }],
    except: '任务与' + topic + '无关时', cues: [topic], verify: '先核对当前项目约定', external: false,
  };
}

function shop(): MemoryRecord[] {
  const primary = record('m-142', '对外消息', '对外消息加了新字段，2.3 版客户端也必须能读', 2.7, 9, 0, '2.3 也要能读');
  primary.source = '“线上还有客户在用 2.3，不能让他们读不了”';
  primary.history = [
    { mark: 'you', text: '你说的', when: '11 月 3 日' },
    { mark: 'ok', text: '旧版读取测试证实了', when: '11 月 5 日' },
    { mark: 'now', text: '优惠明细任务里用了 2 次', when: '今天' },
  ];
  primary.except = '只改内部日志的字段时';
  primary.cues = ['src/message/', 'OrderCreated', '旧版兼容'];
  primary.verify = 'tests/compat_v23.rs 还在';
  primary.external = true;
  const featured = [
    primary,
    record('m-143', '支付', '金额一律用整数分', 14.5, 17, 0, '金额用整数分'),
    { ...record('m-144', '构建和环境', '交付前先跑 just check', 52, 8, 0, '先跑 just check'), pinned: true },
    record('m-145', '你的习惯', '汇报时先说结论，再说依据', 76.9, 13, 0, '先说结论'),
    record('m-146', '外部服务', '支付服务的新地址还要核对', 89, 50, 1, '地址待核对'),
    record('m-147', '发布流程', '旧发布脚本只允许回退时用', 27, 90, 3, '旧发布脚本'),
  ];
  const topics = [
    ['对外消息', 11, '消息版本'], ['支付', 27, '结算方式'], ['发布流程', 18, '发布窗口'],
    ['数据库', 26, '迁移脚本'], ['构建和环境', 23, '构建参数'], ['测试', 22, '回归用例'],
    ['你的习惯', 16, '交付说明'], ['外部服务', 19, '调用范围'],
  ] as const;
  const areas = ['订单', '库存', '结算', '退款', '对账', '登录', '配送', '优惠', '发票'];
  const rules = ['改动前先核对', '提交前复查', '交接时注明'];
  let offset = 0;
  const more = topics.flatMap(([topic, count, subject]) => Array.from({ length: count }, (_, i) => {
    const [x, y, depth] = MEMORY_DOTS[offset++]!;
    return record('m-' + (200 + offset), topic, areas[i % areas.length] + '模块' + rules[Math.floor(i / areas.length)] + subject, x, y, depth);
  }));
  return [...featured, ...more];
}

type Shelf = Pick<MemoryData, 'records' | 'drafts'>;

export class MemoryStore {
  private project = 'shop-core';
  private shelves = new Map<string, Shelf>([
    ['shop-core', { records: shop(), drafts: structuredClone(drafts) }],
    ['shop-admin', { records: [record('m-18', '报表', '对账单导出的列和页面一致', 20, 16, 0, '导出列一致')], drafts: [] }],
    ['infra-tools', { records: [], drafts: [] }],
  ]);

  read(empty: boolean, project = this.project): MemoryData {
    const shelf = !empty && this.shelves.get(project);
    return { project, projects: [...this.shelves.keys()], ...(shelf || { records: [], drafts: [] }) };
  }

  act(action: MemoryAction): Result {
    const shelf = this.shelves.get(action.project);
    if (!shelf) return { kind: 'refused', reason: '找不到这个项目' };
    if (action.op === 'project') {
      this.project = action.project;
      return { kind: 'done' };
    }
    if (this.project !== action.project) return { kind: 'stale' };
    if ('text' in action && !action.text.trim()) return { kind: 'refused', reason: '请输入记忆内容' };
    if (action.op === 'remember' || action.op === 'dismiss') {
      const draft = shelf.drafts.find(d => d.id === action.id);
      if (action.id && !draft) return { kind: 'stale' };
      if (action.op === 'remember' && draft) {
        const value = record(draft.id, '你的习惯', action.text.trim(), 25 + Number(draft.id.at(-1)) * 10, 4, 0);
        value.source = draft.why;
        value.history = [{ mark: 'ok', text: '你确认了整理建议', when: '刚刚' }];
        shelf.records.unshift(value);
      }
      shelf.drafts = action.id ? shelf.drafts.filter(d => d.id !== action.id) : [];
      return { kind: 'done' };
    }
    const item = shelf.records.find(r => r.id === action.id);
    if (!item) return { kind: 'stale' };
    if (action.op === 'delete') {
      if (!action.confirmed) return { kind: 'refused', reason: '请先确认永久删除' };
      shelf.records = shelf.records.filter(r => r !== item);
    } else if (action.op === 'pin') {
      item.pinned = action.pinned;
      item.history.push({ mark: 'write', text: item.pinned ? '你置顶了这条记忆' : '你取消了置顶', when: '刚刚' });
    } else {
      item.history.push({ mark: 'write', text: '修改前：' + item.text, when: '刚刚' });
      item.text = action.text.trim();
      item.label = undefined;
    }
    return { kind: 'done' };
  }
}
