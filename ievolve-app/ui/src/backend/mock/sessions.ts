// Sample data. Every name, file and number below is made up for the design.
import type { ApprovalRequest, DiffLine, FileDiff, Preflight, Project, Session, SessionItem } from '../../domain/types';
import { getLocale, type Locale } from '../../i18n/language';
import { localizeComment, localizeLine } from './panel';
import { sampleText, taskNames } from './sessionEnglish';

/** Compact diff notation: "18+text", "45-text", "44 text", or "..." for a gap. */
const lines = (...rows: string[]): DiffLine[] => rows.map((row) => {
  const m = /^(\d+)([+\- ])(.*)$/.exec(row);
  return m ? { n: Number(m[1]), sign: m[2] === ' ' ? '' : (m[2] as '+' | '-'), text: m[3]! } : { sign: '', text: '⋯' };
});

const minutesAgo = (minutes: number) => new Date(Date.now() - 60_000 * minutes).toISOString();

export const PROJECTS: Project[] = [
  { name: 'shop-core', sessions: [
    { id: 'order', name: '订单消息加上优惠明细', status: 'now', when: minutesAgo(0) },
    { id: 'tokio', name: '升级 tokio 到新版本', status: 'ask', when: minutesAgo(4) },
    { id: 'recon', name: '对账提速到 1 分钟内', status: 'ask', route: '/monitor/compare', when: minutesAgo(11) },
    { id: 'pay', name: '统一支付模块的错误码', status: 'bad', when: minutesAgo(26) },
    { id: 'flag', name: '清理过期的功能开关', status: 'term', when: minutesAgo(41) },
    { id: 'cent', name: '修复退款金额少一分钱', status: 'done', when: minutesAgo(1440) },
  ] },
  { name: 'shop-admin', sessions: [
    { id: 'export', name: '对账单支持导出表格', status: 'done', when: minutesAgo(0) },
    { id: 'login', name: '登录页换成新样式', status: 'done', when: minutesAgo(10080) },
  ] },
  { name: 'infra-tools', sessions: [] },
];

export const VERSION_RS: FileDiff = { dir: 'src/message/', name: 'version.rs', add: 14, del: 0, why: '为了 2.3 版客户端还能读', lines: lines(
  '18+/// 2.3 碰到不认识的字段会报错，所以不带明细',
  '19+pub fn for_client(mut msg: OrderCreated, client: &Version) -> OrderCreated {',
  '20+    if *client < Version::new(2, 4, 0) {',
  '21+        msg.discount_lines.clear();',
  '22+    }',
  '23+    msg',
  '24+}') };
export const ORDER_FIELD = lines(
  '12+/// 每个优惠一条，金额单位是分',
  '13+#[serde(skip_serializing_if = "Vec::is_empty")]',
  '14+pub discount_lines: Vec<DiscountLine>,');
export const ORDER_FROM = lines(
  '44 pub fn from_order(order: &Order) -> Self {',
  '45-    Self { id: order.id, total: order.total }',
  '45+    let discount_lines = order.discounts.iter()',
  '46+        .map(DiscountLine::from).collect();',
  '47+    Self { id: order.id, total: order.total, discount_lines }');
export const COMPAT_RS: FileDiff = { dir: 'tests/', name: 'compat_v23.rs', add: 22, del: 0, why: '为了 2.3 版客户端还能读', lines: lines(
  '9+#[test]',
  '10+fn v23_reads_new_message() {',
  '11+    let msg = for_client(sample_with_discounts(), &V2_3);',
  '12+    assert!(v23::parse(&to_json(&msg)).is_ok());',
  '13+}') };
export const MESSAGES_MD: FileDiff = { dir: 'docs/', name: 'messages.md', add: 6, del: 1, why: '为了字段名是 discount_lines', lines: lines('88+| discount_lines | 优惠明细，2.4 起才有 |') };
export const LOG_RS: FileDiff = { dir: 'src/', name: 'log.rs', add: 6, del: 6, why: '没对上任何标准', lines: lines(
  '30-write!(f, "{}", at.format("%H:%M:%S"))',
  '30+write!(f, "{}", at.to_rfc3339())') };

export const TOKIO_APPROVAL: ApprovalRequest = {
  id: 'fetch-1', digest: 'cargo-fetch:crates.io:copy:v1', session: 'tokio', who: 'Codex', task: '升级 tokio 到新版本', title: '想联网下载依赖', short: '只连 crates.io，写在副本里',
  facts: [
    { label: '运行', value: 'cargo fetch', code: true },
    { label: '访问', value: 'index.crates.io\nstatic.crates.io', code: true },
    { label: '写到', value: '副本里的依赖目录，不动你的项目' },
  ],
  claim: '要拉新版的 tokio 和 mio 才能编译。',
};

const base = {
  mode: 'auto', running: false, hint: '接着说', tabs: ['diff', 'term', 'check'], panelOpen: false,
  files: [], commands: [], output: [], log: [], criteria: [], carried: [],
  scope: [{ icon: 'folder', text: '只改这个项目' }, { icon: 'globe', text: '不联网' }, { icon: 'lock', text: '你不让碰 deploy 目录' }],
} satisfies Partial<Session>;
const copyScope: Session['scope'] = [{ icon: 'folder', text: '只改一份副本，你的项目不动' }, { icon: 'globe', text: '联网要先问你' }, { icon: 'lock', text: '你不让碰 deploy 目录' }];

export const SESSIONS: Record<string, Session> = {
  order: {
    ...base, id: 'order', project: 'shop-core', name: '订单消息加上优惠明细', note: '做了 17 分钟', who: 'native',
    checks: { passed: 3, running: 1, total: 4 }, usage: '上下文用了 38%', running: true,
    hint: '插一句话，它做完手上这步就会看到', queued: '更新记录里也写一条', panelOpen: true,
    items: [
      { kind: 'user', text: '订单消息里加上每个优惠的明细，字段名用 discount_lines。' },
      { kind: 'step', icon: 'eye', text: '看了 4 个文件，搜了 2 次', detail: ['src/message/order_created.rs', 'src/message/version.rs', 'src/order.rs', 'docs/messages.md', '搜 OrderCreated，搜 discount'] },
      { kind: 'memory', text: '想起你 11 月 3 日说的：“线上还有客户在用 2.3，不能让他们读不了”', used: '这次也会改对外消息，所以加进了完成标准。', skipped: '这次不用它，由它加的那条完成标准也去掉了。' },
      { kind: 'text', text: '每个优惠一条明细，金额用整数分，和你们别处一致。' },
      { kind: 'step', icon: 'edit', text: '改了 `order_created.rs`', add: 31, del: 4, open: 'diff:order_created.rs' },
      { kind: 'step', icon: 'edit', text: '改了 `messages.md`', add: 6, del: 1, open: 'diff:messages.md' },
      { kind: 'text', text: '**2.3 读不了新消息**。它碰到不认识的字段会直接报错，光加字段不行。' },
      { kind: 'step', icon: 'bad', text: '`compat_v23` 没通过', detail: ['v2.3 decode: unknown field `discount_lines` at line 1'] },
      { kind: 'text', text: '改成按版本发：发给 2.3 的消息不带新字段，其他版本照常带。' },
      { kind: 'step', icon: 'edit', text: '改了 `version.rs`', add: 14, del: 0, open: 'diff:version.rs' },
      { kind: 'step', icon: 'now', text: '正在跑 `cargo test --test compat_v23`', tail: '12 秒', open: 'term' },
    ],
    files: [
      { ...VERSION_RS, lines: VERSION_RS.lines.map((l) => (l.n === 20 ? { ...l, note: '2.4.0 抽成常量，别处也要用' } : l)) },
      { dir: 'src/message/', name: 'order_created.rs', add: 31, del: 4, why: '为了新消息里有优惠明细', lines: [...ORDER_FIELD, { sign: '', text: '⋯' }, ...ORDER_FROM] },
      COMPAT_RS, MESSAGES_MD,
    ],
    commands: [
      { cmd: 'cargo check', result: '6 秒', state: 'ok' }, { cmd: 'cargo test order_created', result: '4 秒', state: 'ok' },
      { cmd: 'cargo test', result: '212 项通过', state: 'ok' }, { cmd: 'cargo test --test compat_v23', result: '没通过', state: 'bad' },
      { cmd: 'cargo test', result: '1 项没通过', state: 'bad' }, { cmd: 'cargo test', result: '212 项通过', state: 'ok' },
      { cmd: 'cargo test --test compat_v23', result: '12 秒', state: 'now' },
    ],
    output: ['$ cargo test --test compat_v23', '   Compiling shop-core v2.4.0', '    Finished `test` profile in 9.21s', '     Running tests\\compat_v23.rs', '', 'running 1 test'],
    criteria: [
      { name: '新消息里有优惠明细', from: '你说的，14:10 新测试通过', state: 'ok' },
      { name: '字段名是 discount_lines', from: '你说的，14:08 核对过', state: 'ok' },
      { name: '2.3 版客户端还能读', from: '来自记忆，正在查第 2 次', state: 'now' },
      { name: '原有测试没有新增失败', from: '项目必测，14:18 共 212 项', state: 'ok' },
    ],
    carried: [
      { kind: 'mem', text: '对外消息加字段，2.3 也要能读', note: '记忆，用了 2 次' },
      { kind: 'mem', text: '金额一律用整数分', note: '记忆，用了 1 次' },
      { kind: 'pack', text: '对外消息兼容性检查', note: '能力包，多查了 1 项' },
    ],
  },
  tokio: {
    ...base, id: 'tokio', project: 'shop-core', name: '升级 tokio 到新版本', note: '在副本里改，你的项目不动', who: 'codex',
    checks: { passed: 1, running: 0, total: 3 }, usage: '上下文用了 21%', hint: '等你决定是否允许下载',
    items: [
      { kind: 'user', text: '把 tokio 升到最新的 1.x，看看有没有要跟着改的地方。' },
      { kind: 'by', who: 'Codex' },
      { kind: 'text', text: '先在副本里升级，全部测试都过了再交给你。直接用到 tokio 的有 3 个 crate，版本可以一起升。' },
      { kind: 'step', icon: 'eye', text: '看了 5 个文件，跑了 `cargo tree`', detail: ['Cargo.toml', 'crates/api/Cargo.toml', 'crates/pay/Cargo.toml', 'crates/jobs/Cargo.toml', 'Cargo.lock'] },
      { kind: 'step', icon: 'edit', text: '改了 `Cargo.toml`', add: 1, del: 1, open: 'diff:Cargo.toml' },
      { kind: 'approval', request: TOKIO_APPROVAL },
    ],
    files: [{ dir: '', name: 'Cargo.toml', add: 1, del: 1, why: '为了只有一个 tokio 版本', lines: lines('24-tokio = { version = "1.48", features = ["full"] }', '24+tokio = { version = "1.55", features = ["full"] }') }],
    commands: [{ cmd: 'cargo tree -i tokio', result: '2 秒', state: 'ok' }, { cmd: 'cargo fetch', result: '等你同意', state: 'now' }],
    output: ['$ cargo tree -i tokio', 'tokio v1.48.0', '├── shop-api v2.4.0', '├── shop-jobs v2.4.0', '└── shop-pay v2.4.0'],
    criteria: [
      { name: '只有一个 tokio 版本', from: '你说的，14:11 核对过', state: 'ok' },
      { name: '全部 crate 都能编译', from: '你说的，等依赖下载完', state: 'idle' },
      { name: '原有测试没有新增失败', from: '项目必测', state: 'idle' },
    ],
    scope: copyScope,
  },
  export: {
    ...base, id: 'export', project: 'shop-admin', name: '对账单支持导出表格', who: 'native', mode: 'each',
    checks: { passed: 4, running: 0, total: 4 }, usage: '上下文用了 12%', hint: '接着说，或者在右边选一个元素',
    tabs: ['diff', 'preview', 'check'], panelOpen: true,
    preview: {
      title: '每日对账单', action: '导出表格',
      columns: ['日期', '订单', '应收', '优惠', '实收'],
      rows: [
        ['12/18', '23', '2,372.00', '168.40', '2,203.60'],
        ['12/19', '28', '2,415.00', '201.00', '2,214.00'],
        ['12/20', '25', '1,813.00', '153.00', '1,660.00'],
        ['12/21', '33', '2,330.00', '199.00', '2,131.00'],
        ['12/22', '24', '2,745.00', '194.00', '2,551.00'],
        ['12/23', '27', '2,820.00', '220.00', '2,600.00'],
        ['12/24', '30', '2,772.00', '151.00', '2,621.00'],
      ],
    },
    items: [
      { kind: 'earlier', text: '周二做完，3 条标准都通过' },
      { kind: 'user', text: '导出的表里少了优惠那一列，要和页面上的数一样。' },
      { kind: 'text', text: '导出时漏了这一列，按页面的算法补上。' },
      { kind: 'step', icon: 'edit', text: '改了 `export.ts`', add: 9, del: 2, open: 'diff:export.ts' },
      { kind: 'step', icon: 'ok', text: '导出测试通过，7 行都对得上', detail: ['12 月 18 日到 12 月 24 日，页面和表格逐格相同'] },
      { kind: 'text', text: '补好了，7 天合计 1,286.40，和页面一致。' },
    ],
    files: [{ dir: 'src/statements/', name: 'export.ts', add: 9, del: 2, why: '为了列和页面一样', lines: lines(
      "31-const COLUMNS = ['date', 'orders', 'due', 'paid'];",
      "31+const COLUMNS = ['date', 'orders', 'due', 'discount', 'paid'];",
      '32 export function toRows(days: Day[]) {',
      '33+  return days.map((d) => COLUMNS.map((c) => format(d[c])));') }],
    criteria: [
      { name: '能导出 7 天的对账单', from: '你说的，周二通过', state: 'ok' }, { name: '文件能用表格软件打开', from: '你说的，周二通过', state: 'ok' },
      { name: '列和页面一样', from: '你说的，刚刚通过', state: 'ok' }, { name: '原有测试没有新增失败', from: '项目必测', state: 'ok' },
    ],
  },
  pay: {
    ...base, id: 'pay', project: 'shop-core', name: '统一支付模块的错误码', note: '在副本里改，你的项目不动', who: 'dsh',
    checks: { passed: 1, running: 0, total: 3 }, usage: '60 分钟用了 17 分钟', hint: '也可以在这里说怎么办',
    tabs: ['diff', 'log'], panelOpen: true, diffNote: 'DSH 断开之前改的，都在副本里',
    items: [
      { kind: 'user', text: '支付模块的错误码有三套写法，统一成 PayError，对外的码值别变。' },
      { kind: 'by', who: 'DSH' },
      { kind: 'text', text: '先写一项测试锁住对外的码值，再把三处定义换成同一个枚举。' },
      { kind: 'step', icon: 'ok', text: '`pay_codes_unchanged` 通过' },
      { kind: 'step', icon: 'edit', text: '改了 2 个文件', add: 58, del: 31, open: 'diff:error.rs' },
      { kind: 'broken', run: {
        title: 'DSH 断了，手上的改动还在',
        facts: [['怎么了', '14:34 和 DeepSeek 的连接断了，重连 3 次没成，它自己退出了'], ['现在怎样', '改动留在副本里，你的项目没动过'], ['还剩多少', '60 分钟用了 17 分钟，还有 43 分钟']],
        ways: [
          { title: '换原生内核接着做', note: '目标、标准、改动和对话摘要都带过去，用剩下的 43 分钟', action: '接着做', result: '你换成了原生内核', next: '原生内核正在看这 2 个文件的改动' },
          { title: '让 DSH 重来一次', note: '退回开工前的样子，也只用这 43 分钟', action: '重来一次', result: '你让 DSH 重来', next: '正在退回开工前的样子' },
          { title: '不做了', note: '副本和记录都留着，以后还能接着做', action: '不做了', result: '停在这里了，副本和记录都留着' },
        ],
      } },
    ],
    files: [
      { dir: 'src/pay/', name: 'error.rs', add: 46, del: 12, why: '为了只剩一套写法', lines: lines('8+/// 对外的码值不能变，tests/pay_codes.rs 会查', '9+pub enum PayError {', '10+    CardDeclined,       // P1001', '11+    InsufficientFunds,  // P1002', '12+    GatewayTimeout,     // P2001', '13+}') },
      { dir: 'src/pay/', name: 'gateway.rs', add: 12, del: 19, why: '为了只剩一套写法', lines: lines('71-return Err("P2001".to_string());', '71+return Err(PayError::GatewayTimeout);', '...', '96-Err(code) if code == "P1001" => decline(),', '96+Err(PayError::CardDeclined) => decline(),') },
    ],
    log: [
      { at: '14:33:41', text: '改 src/pay/gateway.rs，成功' }, { at: '14:33:58', text: '请求模型' }, { at: '14:34:09', text: '连接被重置', bad: true },
      { at: '14:34:12', text: '重连，第 1 次，失败', bad: true }, { at: '14:34:20', text: '重连，第 2 次，失败', bad: true }, { at: '14:34:36', text: '重连，第 3 次，失败', bad: true },
      { at: '14:34:36', text: 'dsh 退出，退出码 1', bad: true }, { at: '14:34:36', text: 'iEvolve 已结束进程树' },
    ],
    criteria: [
      { name: '对外的码值没变', from: '你说的，14:29 新测试通过', state: 'ok' }, { name: '只剩一套写法', from: '你说的', state: 'idle' }, { name: '原有测试没有新增失败', from: '项目必测', state: 'idle' },
    ],
    scope: copyScope,
  },
  flag: {
    ...base, id: 'flag', project: 'shop-core', name: '清理过期的功能开关', note: '原来在终端里，现在由这个窗口接手', who: 'native',
    checks: { passed: 2, running: 0, total: 3 }, usage: '上下文用了 44%', hint: '也可以在这里说怎么办',
    items: [
      { kind: 'user', text: '把已经过期的功能开关清掉，代码、配置和文档都要。' },
      { kind: 'recovery', recovery: {
        title: '断在一条命令上，要你看一眼', note: '终端 14:31 意外关了。别的步骤都对上了，只有这条命令查不出跑没跑完。',
        steps: [
          { state: 'ok', verb: '改', what: 'src/flags.rs', result: '有记录，做完了' }, { state: 'ok', verb: '跑', what: 'cargo check', result: '有记录，通过了' },
          { state: 'again', verb: '读', what: 'docs/flags.md', result: '断了一半，已经重读一遍' }, { state: 'ask', verb: '跑', what: './scripts/prune-flags.sh', result: '断了一半，查不出来' },
        ],
        files: [
          { dir: 'config/', name: 'flags.toml', add: 0, del: 12, why: '为了过期的开关都找到了', lines: lines('14-[old_checkout]', '15-enabled = false', '16-expires = "2026-09-30"', '17-owner = "pay"') },
          { dir: 'docs/', name: 'flags.md', add: 0, del: 9, why: '为了没有地方再用它们', lines: lines('31-| old_checkout | 旧结算页，9 月底下线 |', '32-| gift_card_v1 | 旧礼品卡，已经没人用 |') },
        ],
        footnote: '退回只影响这条命令改的 2 个文件',
      } },
    ],
    files: [{ dir: 'src/', name: 'flags.rs', add: 0, del: 27, why: '为了没有地方再用它们', lines: lines('40-    OldCheckout,', '41-    GiftCardV1,', '42-    BetaSearch,') }],
    commands: [{ cmd: 'cargo check', result: '7 秒', state: 'ok' }],
    output: ['$ cargo check', '    Finished `dev` profile in 7.02s'],
    criteria: [
      { name: '过期的开关都找到了', from: '你说的，14:09 核对过', state: 'ok' }, { name: '没有地方再用它们', from: '你说的，14:15 核对过', state: 'ok' }, { name: '原有测试没有新增失败', from: '项目必测', state: 'idle' },
    ],
  },
};

for (const [id, name, project] of [['cent', '修复退款金额少一分钱', 'shop-core'], ['login', '登录页换成新样式', 'shop-admin']] as const) {
  SESSIONS[id] = {
    ...base, id, project, name, who: 'native', checks: { passed: 3, running: 0, total: 3 }, usage: '上下文用了 9%',
    items: [{ kind: 'user', text: name }, { kind: 'earlier', text: '已经做完，3 条标准都通过' }, { kind: 'text', text: '改动已经合进项目。接着说，会算作对这次的纠正。' }],
    criteria: [{ name: '原有测试没有新增失败', from: '项目必测', state: 'ok' }],
  };
}

export const PREFLIGHT = {
  sample: '订单消息里加上每个优惠的明细，字段名用 discount_lines。',
  criteria: [
    { name: '新消息里有优惠明细', from: '你说的', how: '新写 1 项测试', mark: 'you' as const },
    { name: '字段名是 discount_lines', from: '你说的', how: '核对消息定义', mark: 'you' as const },
    { name: '2.3 版客户端还能读', from: '记忆，你 11 月 3 日说过', how: '拿 2.3 的代码试读', mark: 'mem' as const },
    { name: '原有测试没有新增失败', from: '项目必测', how: '跑全部 212 项', mark: 'folder' as const },
  ],
  carried: [
    { kind: 'mem' as const, text: '对外消息加字段，2.3 也要能读', note: '因为这次会改 src/message。你允许它发给外部模型' },
    { kind: 'mem' as const, text: '金额一律用整数分', note: '因为明细里有金额。只留在本机', local: true },
    { kind: 'mem' as const, text: '交付前先跑 just check', note: '你置顶的。只留在本机', local: true },
    { kind: 'pack' as const, text: '对外消息兼容性检查', note: '能力包，会在动手前查还有哪些旧版在用' },
  ],
};

export function localizedPreflight(locale: Locale = getLocale()): Preflight {
  if (locale !== 'en') return PREFLIGHT;
  return {
    sample: sampleText(PREFLIGHT.sample),
    criteria: PREFLIGHT.criteria.map(c => ({ ...c, name: sampleText(c.name), from: sampleText(c.from), how: sampleText(c.how) })),
    carried: PREFLIGHT.carried.map(c => ({ ...c, text: sampleText(c.text), note: sampleText(c.note) })),
  };
}

export function localizeProjects(projects: Project[]): Project[] {
  if (getLocale() !== 'en') return projects;
  return projects.map(project => ({
    ...project,
    sessions: project.sessions.map(entry => ({
      ...entry, name: taskNames.get(entry.id) ?? entry.name,
    })),
  }));
}

// Once the initial queue has been consumed, identical new text belongs to the user.
const consumed = new WeakSet<Session>();
export function clearSampleQueue(session: Session) {
  consumed.add(session);
}

export function localizedQueue(session: Session) {
  const initial = SESSIONS.order!.queued!;
  const value = session.queued;
  if (getLocale() === 'en' && session.id === 'order' && !consumed.has(session)
    && (value === initial || value?.startsWith(initial + '\n'))) {
    return sampleText(initial) + value.slice(initial.length);
  }
  return value;
}

function fileCopy(file: FileDiff): FileDiff {
  return { ...file, why: sampleText(file.why), lines: file.lines.map(localizeLine) };
}

function localizeItem(item: SessionItem, original: SessionItem | undefined, title: string): SessionItem {
  // Only the original example prompts occupy these slots. Appended messages, quotes
  // and streamed output must never be passed through the sample dictionary.
  if (item.kind === 'user') {
    if (original?.kind !== 'user' || original.text !== item.text) return localizeComment(item);
    return { ...item, text: original.text === '修复退款金额少一分钱' || original.text === '登录页换成新样式' ? title : sampleText(item.text) };
  }
  if (!original) {
    return item.kind === 'text' && item.text === '已中断，保留已有对话。' ? { ...item, text: sampleText(item.text) } : item;
  }
  switch (item.kind) {
    case 'text':
    case 'earlier': return { ...item, text: sampleText(item.text) };
    case 'step': return { ...item, text: sampleText(item.text), tail: item.tail && sampleText(item.tail), detail: item.detail?.map(sampleText) };
    case 'memory': return { ...item, text: sampleText(item.text), used: sampleText(item.used), skipped: sampleText(item.skipped) };
    case 'approval': {
      const request = item.request;
      return { ...item, request: {
        ...request, task: title, title: sampleText(request.title), short: sampleText(request.short), claim: sampleText(request.claim),
        facts: request.facts.map(f => ({ ...f, label: sampleText(f.label), value: f.code ? f.value : sampleText(f.value) })),
      } };
    }
    case 'broken': return { ...item, run: {
      title: sampleText(item.run.title),
      facts: item.run.facts.map(([label, value]) => [sampleText(label), sampleText(value)]),
      ways: item.run.ways.map(w => ({
        title: sampleText(w.title), note: sampleText(w.note), action: sampleText(w.action),
        result: sampleText(w.result), next: w.next && sampleText(w.next),
      })),
    } };
    case 'recovery': return { ...item, recovery: {
      title: sampleText(item.recovery.title), note: sampleText(item.recovery.note), footnote: sampleText(item.recovery.footnote),
      steps: item.recovery.steps.map(s => ({ ...s, verb: sampleText(s.verb), result: sampleText(s.result) })),
      files: item.recovery.files.map(fileCopy),
    } };
    default: return item;
  }
}

export function localizeSession(session: Session): Session {
  const name = taskNames.get(session.id);
  const fixture = SESSIONS[session.id];
  if (getLocale() !== 'en' || !name || !fixture) return session;
  return {
    ...session, name, queued: localizedQueue(session), note: session.note && sampleText(session.note),
    usage: sampleText(session.usage), hint: sampleText(session.hint), diffNote: session.diffNote && sampleText(session.diffNote),
    items: session.items.map((item, i) => localizeItem(item, fixture.items[i], name)),
    files: session.files.map(fileCopy),
    commands: session.commands.map(c => ({ ...c, result: sampleText(c.result) })),
    criteria: session.criteria.map(c => ({ ...c, name: sampleText(c.name), from: sampleText(c.from) })),
    carried: session.carried.map(c => ({ ...c, text: sampleText(c.text), note: sampleText(c.note) })),
    scope: session.scope.map(s => ({ ...s, text: sampleText(s.text) })),
    preview: session.preview && {
      ...session.preview, title: 'Daily statement', action: 'Export spreadsheet',
      columns: ['Date', 'Orders', 'Due', 'Discount', 'Paid'],
    },
  };
}
