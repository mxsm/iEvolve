import { getLocale } from '../../i18n/language';
import type { AccessAction, AccessData, Connection, Policy, Skill } from '../../domain/access';
import type { Result } from '../contract';

function fixtures(en: boolean) {
  const local = (zh: string, english: string) => en ? english : zh;
  const skills: Skill[] = [
    {
      name: 'review', origin: 'builtin', tokens: 2400, purpose: local('审一遍改动，只看不改', 'Review changes without editing'),
      instructions: local(
        '先核对改动与需求，再按严重程度列出问题。标明文件和行号，说明验证方式。',
        'Compare changes with requirements. List issues by severity, with file paths, line numbers and verification steps.',
      ),
      path: local('内置技能', 'Built-in skill'), added: local('所有项目可用', 'Available in all projects'),
      last: local('今天', 'Today'), usage: 'auto',
    },
    {
      name: 'release-notes', origin: 'user', tokens: 900, purpose: local('按你的格式写更新记录', 'Write release notes in your format'),
      instructions: local(
        '汇总上个版本以来的变更，分为新增、修复和升级注意事项，附上对应的问题编号。',
        'Summarize additions, fixes and upgrade notes since the last version. Include related issue numbers.',
      ),
      path: '~/.agents/skills/release-notes/', added: local('11 月 8 日创建', 'Created Nov 8'),
      last: local('昨天', 'Yesterday'), usage: 'auto',
    },
    {
      name: 'sql-migration', origin: 'user', tokens: 3100, purpose: local('改表结构、写迁移脚本', 'Change schemas and write migrations'),
      instructions: local(
        '列出受影响的表和索引，为每步迁移写出校验方式及对应的回退步骤。',
        'List affected tables and indexes. Document verification and rollback for each migration step.',
      ),
      path: '~/.agents/skills/sql-migration/', added: local('10 月 3 日创建', 'Created Oct 3'),
      last: local('12 月 20 日', 'Dec 20'), usage: 'auto',
    },
    {
      name: 'weekly-report', origin: 'user', tokens: 1200, purpose: local('汇总这周合进去的改动', 'Summarize changes merged this week'),
      instructions: local(
        '按项目归类本周进展，列出已交付的工作、待确认事项和遗留风险。',
        'Group weekly progress by project and list deliveries, pending decisions and risks.',
      ),
      path: '~/.agents/skills/weekly-report/', added: local('11 月 1 日创建', 'Created Nov 1'),
      last: local('12 月 18 日', 'Dec 18'), usage: 'manual',
    },
    {
      name: 'proto-change', origin: 'project', tokens: 1800, purpose: local('改 .proto 文件时按步骤来', 'Follow the .proto change checklist'),
      instructions: local(
        '确认字段编号没有复用，记录兼容性影响，检查旧客户端能否读取新消息。',
        'Check for reused field numbers. Record compatibility impacts and verify old clients can read new messages.',
      ),
      path: '.agents/skills/proto-change/', added: local('11 月 17 日加入仓库，只在 shop-core 里能用', 'Added Nov 17 · shop-core only'),
      last: local('12 月 11 日', 'Dec 11'), usage: 'auto',
    },
    {
      name: 'deploy-check', origin: 'project', tokens: 5200, purpose: local('发布前检查集群状态和配置', 'Check cluster status before releases'),
      instructions: local(
        '发布前检查集群状态和配置，有问题就停下。核对目标环境和版本，记录检查结果。',
        'Check cluster status and configuration before release. Stop on issues. Verify the target environment and version, then record the results.',
      ),
      path: '.agents/skills/deploy-check/', added: local('12 月 9 日加入仓库，只在 shop-core 里能用', 'Added Dec 9 · shop-core only'),
      last: local('还没用过', 'Never'), usage: 'auto',
      script: 'scripts/check.sh', wants: 'allowed-tools: Bash(kubectl:*)',
    },
  ];

  const connections: Connection[] = [
    {
      agent: 'Codex',
      destination: 'OpenAI', host: 'api.openai.com', count: 1284,
      status: 'granted', vendor: true,
      payload: local('会话内容、读到的代码和允许外发的记忆', 'session content, code read and memories approved for sharing'),
    },
    {
      agent: 'DSH',
      destination: 'DeepSeek', host: 'api.deepseek.com', count: 402,
      status: 'granted', vendor: true,
      payload: local('会话内容和读到的代码', 'session content and code read'),
    },
    {
      agentId: 'native',
      agent: local('原生内核', 'Native kernel'),
      destination: local('工单系统', 'Ticket system'), host: 'tickets.example.com', count: 36,
      status: 'granted',
      payload: local('工单编号与状态，不含代码', 'ticket IDs and status, excluding code'),
    },
    {
      agent: 'Codex',
      destination: 'crates.io', host: 'index.crates.io', count: 0,
      status: 'pending', session: 'tokio',
      payload: local('下载依赖，还需要访问 static.crates.io', 'Downloading dependencies also requires access to static.crates.io'),
    },
    {
      agentId: 'build',
      agent: local('构建脚本', 'Build script'),
      destination: local('没列出来的网址', 'Unlisted sites'), host: local('2 个地址', '2 addresses'), count: 7,
      status: 'blocked',
      payload: local('目标不在允许名单内，已在连接前拦下。没有发出数据。', 'Blocked before connecting to unlisted sites. No data sent.'),
      blocked: [{ host: 'metrics.example.org', count: 5 }, { host: 'build.example.org', count: 2 }],
    },
  ];

  const rules: AccessData['rules'] = [
    {
      kind: 'ok', title: local('可以直接做', 'Allowed'),
      items: [
        local('读项目里的文件', 'Read project files'),
        local('改项目里的文件，随时能退回', 'Make reversible project edits'),
        local('在沙箱里跑命令', 'Run commands in the sandbox'),
      ],
    },
    {
      kind: 'ask', title: local('先问你', 'Ask first'),
      items: [
        local('连没列出来的网址', 'Connect to unlisted sites'),
        local('提交和推送代码', 'Commit and push code'),
        local('用没登记过影响的 MCP 工具', 'Use MCP tools with unregistered effects'),
      ],
    },
    {
      kind: 'bad', title: local('不让碰', 'Blocked'),
      items: [
        local('deploy/，12 月 18 日你拒绝的', 'deploy/ · denied on Dec 18'),
        local('项目外的文件，包括 .ssh', 'Files outside the project, including .ssh'),
      ],
    },
  ];
  return { skills, connections, rules };
}

const { skills, connections } = fixtures(false);

/** Simulated grants only. No command, URL or path here is ever opened. */
export class AccessStore {
  private skills = structuredClone(skills);
  private policy: Policy = 'listed';
  private connections = structuredClone(connections);

  read(empty: boolean, pending = true): AccessData {
    const en = getLocale() === 'en';
    const catalog = fixtures(en);
    const visible = catalog.connections.filter(c => pending || c.status !== 'pending');
    const entries = this.skills.map(skill => {
      const fixture = catalog.skills.find(entry => entry.name === skill.name);
      if (fixture) return { ...fixture, usage: skill.usage };
      // Only the metadata of a user-created skill is localized.
      return en ? { ...skill, path: 'This demo only', added: 'Created just now', last: 'Never' } : skill;
    });
    return {
      skills: empty ? [] : entries,
      directoryTokens: empty ? 0 : this.skills.filter(s => s.usage !== 'off').length * 62,
      policy: this.policy, rules: empty ? [] : catalog.rules,
      connections: empty ? [] : visible.map(entry => {
        const current = this.connections.find(c => c.host === entry.host && (c.agentId ?? c.agent) === (entry.agentId ?? entry.agent));
        return current ? { ...entry, status: current.status } : entry;
      }),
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
          return { kind: 'refused', reason: getLocale() === 'en' ? 'Enter a valid name, purpose and steps.' : '请输入有效的名称、用途和步骤。' };
        }
        if (this.skills.some(s => s.name === name)) return { kind: 'refused', reason: getLocale() === 'en' ? 'This name is already taken.' : '这个名称已被使用。' };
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
        const item = this.connections.find(c => (c.agentId ?? c.agent) === action.agent && c.host === action.host);
        if (!item || item.status !== (action.allow ? 'revoked' : 'granted')) return { kind: 'stale' };
        if (action.allow && this.policy === 'local') return { kind: 'refused', reason: getLocale() === 'en' ? 'This project is local only.' : '当前只允许本机使用。' };
        item.status = action.allow ? 'granted' : 'revoked';
        break;
      }
    }
    return { kind: 'done' };
  }
}
