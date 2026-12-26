import { getLocale } from '../../i18n/language';
import type { Result } from '../contract';
import type { Executor, McpService, ToolsAction, ToolsData } from '../../domain/tools';

function fixtures(en: boolean): ToolsData {
  const local = (zh: string, english: string) => en ? english : zh;
  const excluded = [
    local('.env 和密钥', '.env and secrets'),
    local('你平时用的设置', 'Personal settings'),
    local('仅本机的记忆', 'Local memories'),
    local('项目外的文件', 'Files outside the project'),
  ];
  const copy = local('复制一份进去，只拿改动回来', 'Work on a copy and return only changes');
  const sandbox = [
    local('项目的副本', 'Project copy'),
    local('单独给它的设置和登录', 'Separate settings and sign-in'),
    local('这次的会话', 'Current session'),
  ];
  const observed = { text: local('只能看着，超了就停', 'Stop when exceeded') };
  const enforced = { text: local('能强制', 'Enforced') };
  const unknown = { text: local('它没说', 'Unreported'), unknown: true };
  const external: Omit<Executor, 'name' | 'id' | 'status' | 'version' | 'permitted'> = {
    work: copy, sandbox, excluded, level: 3, budgets: [enforced, observed, observed, unknown],
  };

  const executors: Executor[] = [
    {
      id: 'native',
      name: local('原生内核', 'Native kernel'),
      status: local('能用，随应用带着', 'Bundled and ready'),
      version: local('随应用更新', 'Updated with the app'),
      work: local('只在你授权的项目内工作', 'Only the approved project'),
      sandbox: [local('项目目录', 'Project folder'), local('这次的会话', 'Current session'), local('已授权的工具', 'Approved tools')],
      permitted: local('本机模型，不对外连接', 'Local model, no outbound access'), excluded, level: 4, budgets: [enforced, enforced, enforced, enforced],
    },
    {
      ...external, id: 'Codex',
      name: 'Codex',
      status: local('能用，今天做了 3 次', 'Ready · 3 tasks today'),
      version: '0.176.0',
      permitted: local('OpenAI 的模型接口', 'OpenAI model API'),
      note: local('它还想连 crates.io，正在等你同意。', 'Access to crates.io is awaiting approval.'), update: '0.177.0',
    },
    {
      ...external, id: 'DSH',
      name: 'DSH',
      status: local('能用，今天做了 1 次', 'Ready · 1 task today'),
      version: '1.4.0',
      permitted: local('DeepSeek 的模型接口', 'DeepSeek model API'),
      level: 2, budgets: [enforced, observed, unknown, unknown],
    },
    {
      ...external, id: 'Claude Code',
      name: 'Claude Code',
      status: local('还差一个 API key', 'Needs an API key'),
      version: '2.1.0',
      permitted: local('Anthropic 的模型接口', 'Anthropic model API'),
      setup: local(
        '还没有连接模型。在单独的沙箱设置中配置凭据后才能使用。示例不会收集密钥。',
        'No model connected. Configure credentials in the separate sandbox settings first. This sample collects no keys.',
      ),
    },
    {
      ...external, id: 'Pi',
      name: 'Pi',
      status: local('还没安装', 'Not installed'),
      version: '',
      permitted: local('未指定', 'Unspecified'), level: 1,
      setup: local(
        '未检测到可执行程序。安装后还需选择模型并核对权限。示例不会安装软件。',
        'Executable missing. After installation, choose a model and review permissions. This sample installs no software.',
      ),
    },
  ];

  const services: McpService[] = [
    {
      id: 'tickets',
      name: local('工单系统', 'Ticket system'),
      location: local('远程，https://tickets.example.com/mcp', 'Remote · https://tickets.example.com/mcp'),
      tools: [
        {
          name: 'search_tickets',
          description: local('按关键词找工单', 'Search tickets by keyword'),
          claimed: local('只读', 'Read-only'),
          registered: local('只读', 'Read-only'), readOnly: true,
        },
        {
          name: 'get_ticket',
          description: local('看一条工单和它的评论', 'Read a ticket and its comments'),
          claimed: local('只读', 'Read-only'),
          registered: local('只读', 'Read-only'), readOnly: true,
        },
        {
          name: 'add_comment',
          description: local('在工单下面留言', 'Comment on a ticket'),
          claimed: local('会写入', 'Writes data'),
          registered: local('发到外面，收不回来', 'Sends externally, irreversible'),
        },
        { name: 'close_ticket', description: local('关掉一条工单', 'Close a ticket'), claimed: local('没说', 'Unspecified') },
      ],
    },
    {
      id: 'docs-search',
      name: 'docs-search',
      location: local('在本机的沙箱里运行，3 个工具都登记成了只读', 'Local sandbox · 3 tools registered as read-only'),
      tools: [
        {
          name: 'find_docs',
          description: local('按关键词查文档', 'Search docs by keyword'),
          claimed: local('只读', 'Read-only'),
          registered: local('只读', 'Read-only'), readOnly: true,
        },
        {
          name: 'read_doc',
          description: local('读取文档', 'Read a document'),
          claimed: local('只读', 'Read-only'),
          registered: local('只读', 'Read-only'), readOnly: true,
        },
        {
          name: 'list_docs',
          description: local('列出文档目录', 'List documentation'),
          claimed: local('只读', 'Read-only'),
          registered: local('只读', 'Read-only'), readOnly: true,
        },
      ],
    },
  ];

  return {
    executors, services,
    repository: {
      name: 'db-inspector', source: local('写在 shop-core 的 .mcp.json 里，12 月 22 日加进来的', 'Added to .mcp.json in shop-core on Dec 22'),
      command: 'node tools/db-inspector/server.js --schema public', requested: ['DATABASE_URL'], granted: [], state: 'pending',
    },
    availableService: {
      id: 'project-index', name: 'project-index', location: local('仅搜索项目副本，不联网', 'Searches the project copy offline'),
      tools: [{ name: 'find_symbol',
      description: local('查找符号定义', 'Find symbol definitions'),
      claimed: local('只读', 'Read-only') }],
    },
    availableExecutor: {
      ...external, id: 'Gemini CLI',
      name: 'Gemini CLI',
      status: local('能用，还没做过任务', 'Ready · no tasks yet'),
      version: '0.40.0',
      permitted: local('Gemini 的模型接口', 'Gemini model API'),
    },
  };
}

export class ToolsStore {
  private data = fixtures(false);

  read(empty: boolean): ToolsData {
    if (empty) return { executors: [], services: [] };
    const state = structuredClone(this.data);
    if (getLocale() !== 'en') return state;
    const labels = fixtures(true);
    const executors = [...labels.executors, labels.availableExecutor!];
    state.executors = state.executors.map(item => {
      const copy = executors.find(entry => entry.id === item.id)!;
      return {
        ...copy, tested: item.tested, update: item.update,
        version: item.tested ? item.version : copy.version,
      };
    });
    const services = [...labels.services, labels.availableService!];
    state.services = state.services.map(item => services.find(entry => entry.id === item.id)!);
    if (state.availableService) state.availableService = labels.availableService;
    if (state.availableExecutor) state.availableExecutor = labels.availableExecutor;
    if (state.repository) state.repository.source = labels.repository!.source;
    return state;
  }

  act(action: ToolsAction): Result {
    const { repository, executors, availableExecutor, availableService } = this.data;
    const stale = { kind: 'stale' } as const;
    switch (action.op) {
      case 'approve':
        if (!repository || repository.state !== 'pending' || action.command !== repository.command) return stale;
        if (action.granted.some(name => !repository.requested.includes(name))) {
          return { kind: 'refused', reason: getLocale() === 'en' ? 'Share only variables requested by the service.' : '只能提供服务明确请求的变量。' };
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
        const executor = executors.find(entry => entry.id === action.name);
        if (!executor?.update || executor.setup) return stale;
        if (action.op === 'trial') {
          executor.tested = true;
        } else {
          if (!executor.tested) return { kind: 'refused', reason: getLocale() === 'en' ? 'Complete the trial task first.' : '请先完成小任务。' };
          executor.version = executor.update;
          executor.update = undefined;
        }
        break;
      }
    }
    return { kind: 'done' };
  }
}
