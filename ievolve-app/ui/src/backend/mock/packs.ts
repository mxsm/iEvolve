import type { Pack } from '../../domain/packs';
import { getLocale, type Locale } from '../../i18n/language';

export const packs: Pack[] = [
  {
    id: '对外消息兼容性检查', name: '对外消息兼容性检查', version: 3, description: '改字段前先列出仍在线的客户端版本，用旧版解析器试读新消息。',
    when: '修改 src/message 下的消息定义时', limits: '只检查下游能否解析，不改消息格式。',
    sources: ['订单消息加上优惠明细', '修复 2.3 版客户端读取失败'],
    used: 12, overhead: 8, enabled: true,
    trials: [
      ['旧客户端不认新增字段', false, true], ['空明细省略字段', true, true],
      ['金额精度保持不变', true, true], ['版本边界值', false, true], ['新客户端向前兼容', true, true],
    ],
  },
  {
    id: '退款金额复核', name: '退款金额复核', version: 1, description: '多笔退款分别取整，核对最终合计和原订单金额。',
    when: '修改退款分摊逻辑时', limits: '仅核对整数分，不处理外币换算。',
    sources: ['修复退款金额少一分钱'], used: 0, overhead: 6, enabled: false,
    trials: [['单笔全额退款', true, true], ['多笔含零头', false, false], ['最后一笔补差', true, true]],
  },
  {
    id: '并发性能回归检查', name: '并发性能回归检查', version: 2, description: '同一批订单运行两次，对比耗时和峰值内存。',
    when: '修改对账流程时', limits: '只看示例订单，耗时不能代表线上环境。',
    sources: ['对账提速到 1 分钟内'], used: 4, overhead: 12, enabled: true,
    trials: [['小批量对账', true, true], ['峰值内存', false, true], ['长尾耗时', false, true]],
  },
];

type Labels = Pick<Pack, 'name' | 'description' | 'when' | 'limits' | 'sources'> & { scenarios: string[] };
const english: Record<string, Labels> = {
  对外消息兼容性检查: {
    name: 'Public message compatibility',
    description: 'List active client versions before editing fields. Try reading new messages with the old parser.',
    when: 'When changing message definitions in src/message', limits: 'Check downstream parsing without changing the message format.',
    sources: ['Add discount details to order messages', 'Fix parsing for clients on 2.3'],
    scenarios: ['Unknown fields on old clients', 'Omit empty details', 'Amount precision', 'Version limits', 'Forward compatibility'],
  },
  退款金额复核: {
    name: 'Refund amount review', description: 'Round each refund separately and compare the total with the original order.',
    when: 'When changing refund allocation', limits: 'Check integer cents only. Currency conversion is out of scope.',
    sources: ['Fix a refund short by one cent'], scenarios: ['Single full refund', 'Split refunds with rounding', 'Final adjustment'],
  },
  并发性能回归检查: {
    name: 'Concurrency regression checks', description: 'Run the same batch of orders twice and compare runtime and peak memory.',
    when: 'When changing reconciliation', limits: 'Sample order timings may differ from production.',
    sources: ['Reconcile orders in under a minute'], scenarios: ['Small batch', 'Peak memory', 'Tail latency'],
  },
};

export function localizedPacks(input: Pack[], locale: Locale = getLocale()): Pack[] {
  return input.map(pack => {
    const entry = english[pack.id];
    if (locale !== 'en' || !entry) return pack;
    const { scenarios, ...labels } = entry;
    return { ...pack, ...labels, trials: pack.trials.map(([name, before, after], i) => [scenarios[i] ?? name, before, after]) };
  });
}
