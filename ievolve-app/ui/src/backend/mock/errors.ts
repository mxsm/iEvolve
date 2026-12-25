import type { ErrorAction, ErrorData } from '../../domain/errors';
import type { Result } from '../contract';

const notices: ErrorData = [
  {
    id: 'model', place: '对话里', tone: 'bad', title: '连不上本机模型',
    what: 'LM Studio 没有回应，地址是 127.0.0.1:1234', now: '停在第 6 步，改动都在。不会自己换成云端模型。',
    actions: [
      { label: '再连一次', result: '已重新连上 LM Studio，从第 6 步继续。' },
      { label: '换一个模型', result: '已换成本机的 local-coder-14b，代码仍留在本机。' },
    ],
  },
  {
    id: 'timeout', place: '对话里', tone: 'ask', title: '时间用完了，还差 1 条',
    what: '给的 60 分钟用完了，2.3 版还是读不了新消息。', now: '3 / 4 通过，记成“未通过”，没有交付。改动留着，随时能退回。',
    actions: [
      { label: '再给 20 分钟', result: '时限已延长到 80 分钟，正在重试旧版读取测试。' },
      { label: '看差什么', result: '还差旧版兼容。compat_v23 在读取 discount_lines 时失败。' },
    ],
  },
  {
    id: 'isolation', place: '对话里', tone: 'bad', title: '沙箱没起来，没有开工',
    what: 'Windows 没能建好隔离环境，报的是“拒绝访问”。', now: '一条命令都没跑，项目没动过。',
    actions: [
      { label: '再试一次', result: '仍然无法建立隔离环境，任务保持暂停。' },
      { label: '看原因', result: '系统拒绝创建隔离进程，请先确认本机策略允许启动沙箱。' },
    ],
  },
  {
    id: 'terminal', place: '标题栏下面', tone: 'term', title: '正在终端中运行，这里只能看',
    what: '这个会话是在终端里开的，同一时间只归一边操作。', now: '进度和改动会跟着更新。那边退出以后，可以在这里接手。',
    actions: [{ label: '退出时告诉我', result: '已记下提醒。终端退出时，这里会显示接手提示。' }],
  },
  {
    id: 'conflict', place: '交付页', tone: 'ask', title: '有 2 处和你刚改的撞上了',
    what: '它做的时候，你也改了 src/order.rs 里同样的几行。', now: '一处都还没合，你的项目还是你改的样子。',
    actions: [
      { label: '一处一处挑', result: '第 1 / 2 处在 src/order.rs 第 45 行。你保留了原价，副本扣除了优惠。' },
      { label: '先不合', result: '已暂缓合并，两处改动都留在副本里。' },
    ],
  },
  {
    id: 'preview', place: '网页预览里', tone: 'bad', title: 'localhost:5173 没有回应',
    what: '开发服务器 2 分钟前自己停了。', now: '对话和改动不受影响。',
    actions: [
      { label: '重新启动', result: '示例预览已恢复，仍显示内置静态内容。' },
      { label: '换个地址', result: '预览地址已改为 localhost:5174，未连接实际站点。' },
    ],
  },
  {
    id: 'signature', place: '设置，数据和更新', tone: 'bad', title: '更新包的签名对不上，没有装',
    what: '下载的文件可能坏了，也可能被人换过。', now: '还在用 0.5.2，下载的文件已经删了。',
    actions: [
      { label: '重新下载', result: '再次校验仍未通过，继续使用 0.5.2。' },
      { label: '看详情', result: '0.5.3 更新包的签名与发布密钥不匹配，安装已被阻止。' },
    ],
  },
  {
    id: 'disk', place: '每一页的最上面', tone: 'warn', title: 'D 盘只剩 1.8 GB，先停下了',
    what: '再拍快照可能存不下。', now: '3 个任务停在原地，没有丢东西。',
    actions: [{ label: '清掉旧副本，腾出 4.8 GB', result: '模拟可用空间增至 6.6 GB，3 个任务可以继续。没有删除本机文件。' }],
  },
];

/** Outcomes are local text, even for notices about downloads or storage. */
export class ErrorStore {
  private items = structuredClone(notices);

  read(): ErrorData { return this.items; }

  act({ id, index }: ErrorAction): Result {
    const notice = this.items.find(item => item.id === id);
    const action = notice?.actions[index];
    if (!notice || !action || !Number.isInteger(index)) return { kind: 'stale' };
    notice.result = action.result;
    return { kind: 'done' };
  }
}
