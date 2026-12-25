import type { AccessAction, AccessData, Connection, Policy, Skill } from '../../domain/access';
import type { Result } from '../contract';

const skills: Skill[] = [
  {
    name: 'review', origin: 'builtin', tokens: 2400, purpose: '审一遍改动，只看不改',
    instructions: '先核对改动与需求，再按严重程度列出问题。标明文件和行号，说明验证方式。',
    path: '内置技能', added: '所有项目可用', last: '今天', usage: 'auto',
  },
  {
    name: 'release-notes', origin: 'user', tokens: 900, purpose: '按你的格式写更新记录',
    instructions: '汇总上个版本以来的变更，分为新增、修复和升级注意事项，附上对应的问题编号。',
    path: '~/.agents/skills/release-notes/', added: '11 月 8 日创建', last: '昨天', usage: 'auto',
  },
  {
    name: 'sql-migration', origin: 'user', tokens: 3100, purpose: '改表结构、写迁移脚本',
    instructions: '列出受影响的表和索引，为每步迁移写出校验方式及对应的回退步骤。',
    path: '~/.agents/skills/sql-migration/', added: '10 月 3 日创建', last: '12 月 20 日', usage: 'auto',
  },
  {
    name: 'weekly-report', origin: 'user', tokens: 1200, purpose: '汇总这周合进去的改动',
    instructions: '按项目归类本周进展，列出已交付的工作、待确认事项和遗留风险。',
    path: '~/.agents/skills/weekly-report/', added: '11 月 1 日创建', last: '12 月 18 日', usage: 'manual',
  },
  {
    name: 'proto-change', origin: 'project', tokens: 1800, purpose: '改 .proto 文件时按步骤来',
    instructions: '确认字段编号没有复用，记录兼容性影响，检查旧客户端能否读取新消息。',
    path: '.agents/skills/proto-change/', added: '11 月 17 日加入仓库，只在 shop-core 里能用', last: '12 月 11 日', usage: 'auto',
  },
  {
    name: 'deploy-check', origin: 'project', tokens: 5200, purpose: '发布前检查集群状态和配置',
    instructions: '发布前检查集群状态和配置，有问题就停下。核对目标环境和版本，记录检查结果。',
    path: '.agents/skills/deploy-check/', added: '12 月 9 日加入仓库，只在 shop-core 里能用', last: '还没用过', usage: 'auto',
    script: 'scripts/check.sh', wants: 'allowed-tools: Bash(kubectl:*)',
  },
];

const connections: Connection[] = [
  { agent: 'Codex', destination: 'OpenAI', host: 'api.openai.com', count: 1284, status: 'granted', vendor: true, payload: '会话内容、读到的代码和允许外发的记忆' },
  { agent: 'DSH', destination: 'DeepSeek', host: 'api.deepseek.com', count: 402, status: 'granted', vendor: true, payload: '会话内容和读到的代码' },
  { agent: '原生内核', destination: '工单系统', host: 'tickets.example.com', count: 36, status: 'granted', payload: '工单编号与状态，不含代码' },
  { agent: 'Codex', destination: 'crates.io', host: 'index.crates.io', count: 0, status: 'pending', session: 'tokio', payload: '下载依赖，还需要访问 static.crates.io' },
  {
    agent: '构建脚本', destination: '没列出来的网址', host: '2 个地址', count: 7, status: 'blocked',
    payload: '目标不在允许名单内，已在连接前拦下。没有发出数据。',
    blocked: [{ host: 'metrics.example.org', count: 5 }, { host: 'build.example.org', count: 2 }],
  },
];

const rules: AccessData['rules'] = [
  { kind: 'ok', title: '可以直接做', items: ['读项目里的文件', '改项目里的文件，随时能退回', '在沙箱里跑命令'] },
  { kind: 'ask', title: '先问你', items: ['连没列出来的网址', '提交和推送代码', '用没登记过影响的 MCP 工具'] },
  { kind: 'bad', title: '不让碰', items: ['deploy/，12 月 18 日你拒绝的', '项目外的文件，包括 .ssh'] },
];

/** Simulated grants only. No command, URL or path here is ever opened. */
export class AccessStore {
  private skills = structuredClone(skills);
  private policy: Policy = 'listed';
  private connections = structuredClone(connections);

  read(empty: boolean, pending = true): AccessData {
    const visible = pending ? this.connections : this.connections.filter(c => c.status !== 'pending');
    return {
      skills: empty ? [] : this.skills,
      directoryTokens: empty ? 0 : this.skills.filter(s => s.usage !== 'off').length * 62,
      policy: this.policy, connections: empty ? [] : visible, rules: empty ? [] : rules,
    };
  }

  act(action: AccessAction): Result {
    switch (action.op) {
      case 'usage': {
        const skill = this.skills.find(s => s.name === action.name);
        if (!skill) return { kind: 'stale' };
        skill.usage = action.usage;
        break;
      }
      case 'create': {
        const name = action.name.trim();
        const instructions = action.instructions.trim();
        if (!/^[a-z][a-z0-9-]{0,29}$/.test(name) || !action.purpose.trim() || !instructions) {
          return { kind: 'refused', reason: '请输入有效的名称、用途和步骤。' };
        }
        if (this.skills.some(s => s.name === name)) return { kind: 'refused', reason: '这个名称已被使用。' };
        this.skills.push({
          name, origin: 'user', purpose: action.purpose.trim(), instructions, usage: 'manual',
          path: '仅在这次示例中可用', added: '刚刚创建', last: '还没用过', tokens: instructions.length,
        });
        break;
      }
      case 'policy':
        this.policy = action.policy;
        break;
      case 'permit': {
        const item = this.connections.find(c => c.agent === action.agent && c.host === action.host);
        if (!item || item.status !== (action.allow ? 'revoked' : 'granted')) return { kind: 'stale' };
        if (action.allow && this.policy === 'local') return { kind: 'refused', reason: '当前只允许本机使用。' };
        item.status = action.allow ? 'granted' : 'revoked';
        break;
      }
    }
    return { kind: 'done' };
  }
}
