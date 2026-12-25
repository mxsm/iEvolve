import type { Result } from '../contract';
import type { Executor, McpService, ToolsAction, ToolsData } from '../../domain/tools';

const excluded = ['.env 和密钥', '你平时用的设置', '仅本机的记忆', '项目外的文件'];
const copy = '复制一份进去，只拿改动回来';
const sandbox = ['项目的副本', '单独给它的设置和登录', '这次的会话'];
const observed = '只能看着，超了就停';
const enforced = '能强制';
const external: Omit<Executor, 'name' | 'status' | 'version' | 'permitted'> = {
  work: copy, sandbox, excluded, level: 3, budgets: [enforced, observed, observed, '它没说'],
};

const executors: Executor[] = [
  {
    name: '原生内核', status: '能用，随应用带着', version: '随应用更新',
    work: '只在你授权的项目内工作', sandbox: ['项目目录', '这次的会话', '已授权的工具'],
    permitted: '本机模型，不对外连接', excluded, level: 4, budgets: [enforced, enforced, enforced, enforced],
  },
  {
    ...external, name: 'Codex', status: '能用，今天做了 3 次', version: '0.176.0', permitted: 'OpenAI 的模型接口',
    note: '它还想连 crates.io，正在等你同意。', update: '0.177.0',
  },
  {
    ...external, name: 'DSH', status: '能用，今天做了 1 次', version: '1.4.0', permitted: 'DeepSeek 的模型接口',
    level: 2, budgets: [enforced, observed, '它没说', '它没说'],
  },
  {
    ...external, name: 'Claude Code', status: '还差一个 API key', version: '2.1.0', permitted: 'Anthropic 的模型接口',
    setup: '还没有连接模型。在单独的沙箱设置中配置凭据后才能使用。示例不会收集密钥。',
  },
  {
    ...external, name: 'Pi', status: '还没安装', version: '', permitted: '未指定', level: 1,
    setup: '未检测到可执行程序。安装后还需选择模型并核对权限。示例不会安装软件。',
  },
];

const services: McpService[] = [
  {
    name: '工单系统', location: '远程，https://tickets.example.com/mcp',
    tools: [
      { name: 'search_tickets', description: '按关键词找工单', claimed: '只读', registered: '只读' },
      { name: 'get_ticket', description: '看一条工单和它的评论', claimed: '只读', registered: '只读' },
      { name: 'add_comment', description: '在工单下面留言', claimed: '会写入', registered: '发到外面，收不回来' },
      { name: 'close_ticket', description: '关掉一条工单', claimed: '没说' },
    ],
  },
  {
    name: 'docs-search', location: '在本机的沙箱里运行，3 个工具都登记成了只读',
    tools: [
      { name: 'find_docs', description: '按关键词查文档', claimed: '只读', registered: '只读' },
      { name: 'read_doc', description: '读取文档', claimed: '只读', registered: '只读' },
      { name: 'list_docs', description: '列出文档目录', claimed: '只读', registered: '只读' },
    ],
  },
];

const initial: ToolsData = {
  executors, services,
  repository: {
    name: 'db-inspector', source: '写在 shop-core 的 .mcp.json 里，12 月 22 日加进来的',
    command: 'node tools/db-inspector/server.js --schema public', requested: ['DATABASE_URL'], granted: [], state: 'pending',
  },
  availableService: {
    name: 'project-index', location: '仅搜索项目副本，不联网',
    tools: [{ name: 'find_symbol', description: '查找符号定义', claimed: '只读' }],
  },
  availableExecutor: {
    ...external, name: 'Gemini CLI', status: '能用，还没做过任务', version: '0.40.0', permitted: 'Gemini 的模型接口',
  },
};

export class ToolsStore {
  private data = structuredClone(initial);

  read(empty: boolean): ToolsData {
    return empty ? { executors: [], services: [] } : structuredClone(this.data);
  }

  act(action: ToolsAction): Result {
    const { repository, executors, availableExecutor, availableService } = this.data;
    const stale = { kind: 'stale' } as const;
    switch (action.op) {
      case 'approve':
        if (!repository || repository.state !== 'pending' || action.command !== repository.command) return stale;
        if (action.granted.some(name => !repository.requested.includes(name))) {
          return { kind: 'refused', reason: '只能提供服务明确请求的变量。' };
        }
        repository.granted = [...new Set(action.granted)];
        repository.state = 'running';
        break;
      case 'disable':
        if (!repository || repository.state === 'disabled') return stale;
        repository.state = 'disabled';
        repository.granted = [];
        break;
      case 'review':
        if (repository?.state !== 'disabled') return stale;
        repository.state = 'pending';
        break;
      case 'addService':
        if (!availableService) return stale;
        this.data.services.push(availableService);
        this.data.availableService = undefined;
        break;
      case 'addExecutor':
        if (!availableExecutor) return stale;
        executors.push(availableExecutor);
        this.data.availableExecutor = undefined;
        break;
      case 'trial':
      case 'upgrade': {
        const executor = executors.find(entry => entry.name === action.name);
        if (!executor?.update || executor.setup) return stale;
        if (action.op === 'trial') {
          executor.tested = true;
        } else {
          if (!executor.tested) return { kind: 'refused', reason: '请先完成小任务。' };
          executor.version = executor.update;
          executor.update = undefined;
        }
        break;
      }
    }
    return { kind: 'done' };
  }
}
