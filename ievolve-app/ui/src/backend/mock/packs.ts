import type { Pack } from '../../domain/packs';

export const packs: Pack[] = [
  {
    name: '对外消息兼容性检查', version: 3, description: '改字段前先列出仍在线的客户端版本，用旧版解析器试读新消息。',
    when: '修改 src/message 下的消息定义时', limits: '只检查下游能否解析，不改消息格式。',
    sources: ['订单消息加上优惠明细', '修复 2.3 版客户端读取失败'],
    used: 12, overhead: 8, enabled: true,
    trials: [
      ['旧客户端不认新增字段', false, true], ['空明细省略字段', true, true],
      ['金额精度保持不变', true, true], ['版本边界值', false, true], ['新客户端向前兼容', true, true],
    ],
  },
  {
    name: '退款金额复核', version: 1, description: '多笔退款分别取整，核对最终合计和原订单金额。',
    when: '修改退款分摊逻辑时', limits: '仅核对整数分，不处理外币换算。',
    sources: ['修复退款金额少一分钱'], used: 0, overhead: 6, enabled: false,
    trials: [['单笔全额退款', true, true], ['多笔含零头', false, false], ['最后一笔补差', true, true]],
  },
  {
    name: '并发性能回归检查', version: 2, description: '同一批订单运行两次，对比耗时和峰值内存。',
    when: '修改对账流程时', limits: '只看示例订单，耗时不能代表线上环境。',
    sources: ['对账提速到 1 分钟内'], used: 4, overhead: 12, enabled: true,
    trials: [['小批量对账', true, true], ['峰值内存', false, true], ['长尾耗时', false, true]],
  },
];
