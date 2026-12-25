import { useState } from 'react';
import { useBackend, useView } from '../../backend/context';
import { Button, Icon } from '../../components/ui';
import type { McpService, RepositoryService, ToolsAction } from '../../domain/tools';
import './tools.css';

function ToolTable({ service, initial }: { service: McpService; initial: boolean }) {
  const [open, setOpen] = useState(initial);
  return <section className="mcp-service">
    <h2>
      <button aria-expanded={open} onClick={() => setOpen(!open)}>
        <span className="h2">{service.name}</span>
        <span className="c-ok small">已连上</span>
        <span className="small mute">{service.location}</span>
        <Icon name={open ? 'down' : 'right'} size={14}/>
      </button>
    </h2>
    {open && <table className="table" aria-label={service.name + '的工具'}>
      <thead><tr>
        <th scope="col">工具</th>
        <th scope="col">做什么</th>
        <th scope="col">它自称</th>
        <th scope="col">你登记的影响</th>
        <th scope="col">用的时候</th>
      </tr></thead>
      <tbody>{service.tools.map(tool => <tr key={tool.name}>
        <th scope="row"><code>{tool.name}</code></th>
        <td>{tool.description}</td>
        <td>{tool.claimed}</td>
        <td>{tool.registered ?? <span className="c-sun">还没登记</span>}</td>
        <td>{tool.registered === '只读' ? '直接用' : '每次先问你'}</td>
      </tr>)}</tbody>
    </table>}
  </section>;
}

type Act = (action: ToolsAction) => Promise<void>;
function Review({ service, act, busy }: { service: RepositoryService; act: Act; busy: boolean }) {
  const [granted, setGranted] = useState<string[]>([]);
  const [show, setShow] = useState(false);
  const { state, name, command, requested } = service;
  const pending = state === 'pending';
  return <section className={pending ? 'mcp-review card gold' : 'mcp-review card'}>
    <header>
      <h2 className="h2">{name}{pending && ' 想在你的电脑上运行'}</h2>
      {!pending && <span role="status" className={state === 'running' ? 'c-ok' : 'mute'}>
        {state === 'running' ? '已启动' : '已停用'}
      </span>}
      <p className="mute small">{service.source}</p>
    </header>
    <code className="mcp-command">{command}</code>
    {pending ? requested.map(variable => <label key={variable}>
      <input type="checkbox" checked={granted.includes(variable)} disabled={busy} onChange={e =>
        setGranted(e.target.checked ? [...granted, variable] : granted.filter(name => name !== variable))}/>
      <span>把 <code>{variable}</code> 也给它。它要了，默认不给</span>
    </label>) : <p>请求的变量：{requested.join('、')}。{service.granted.length ? '已提供 ' + service.granted.join('、') : '未提供任何变量'}。</p>}
    <div className="actions">
      {pending && <Button disabled={busy} variant="primary" onClick={() => act({ type: 'tools', op: 'approve', command, granted })}>允许启动</Button>}
      {state === 'disabled' ?
        <Button disabled={busy} onClick={() => act({ type: 'tools', op: 'review' })}>重新查看请求</Button> :
        <Button disabled={busy} onClick={() => act({ type: 'tools', op: 'disable' })}>{pending ? '不用它' : '停用服务'}</Button>}
      <Button aria-expanded={show} onClick={() => setShow(!show)}>看配置文件</Button>
      <p className="mute small">{pending ? '只模拟启动这条命令，并提供勾选的变量。命令或配置改变后会再问你。' :
        state === 'running' ? '停用会停止服务并撤回变量授权。' : '重新查看不会自动启动。'}</p>
    </div>
    {show && <pre className="mcp-command mono">{JSON.stringify({ mcpServers: { [name]: { command, requestedEnv: requested } } }, null, 2)}</pre>}
  </section>;
}

export function Mcp({ scene }: { scene?: string }) {
  const backend = useBackend();
  const { snapshot, error } = useView('tools', { scene });
  const [adding, setAdding] = useState(false);
  const [busy, setBusy] = useState(false);
  const [problem, setProblem] = useState('');
  async function act(action: ToolsAction) {
    setBusy(true);
    setProblem('');
    try {
      const result = await backend.act(action);
      if (result.kind !== 'done') setProblem(result.kind === 'refused' ? result.reason : '配置已变化，请重新核对。');
      else setAdding(false);
    } catch {
      setProblem('服务状态更新失败，请重试。');
    } finally {
      setBusy(false);
    }
  }
  if (!snapshot) return <main className="state-page" role="status">{error || '正在加载服务…'}</main>;
  const { services, repository, availableService } = snapshot.data;
  if (!services.length && !repository) return <main className="state-page">
    <Icon name="plug" size={32}/><h1 className="h1">还没有 MCP 服务</h1>
    <p>项目声明的服务会先显示在这里，等你核对命令和环境变量。</p>
  </main>;
  const pending = repository?.state === 'pending';
  return <main className="page scroll tools-page">
    <header className="page-head">
      <h1>{pending ? '仓库带了 1 个服务，等你点头' : 'MCP 服务'}</h1>
      <p>{pending ? '在你同意之前，它不会启动' : '工具的影响以你的登记为准'}</p>
      {availableService && <Button className="end" aria-expanded={adding} onClick={() => setAdding(!adding)}>加一个服务</Button>}
    </header>
    {adding && availableService && <section className="tools-notice card">
      <p className="grow">模拟接入 {availableService.name}。{availableService.location}，调用前每次都会问你。</p>
      <Button disabled={busy} onClick={() => act({ type: 'tools', op: 'addService' })}>确认添加</Button>
      <Button onClick={() => setAdding(false)}>取消</Button>
    </section>}
    {problem && <p role="alert" className="c-bad">{problem}</p>}
    {repository && <Review key={repository.command + repository.state} service={repository} act={act} busy={busy}/>}
    {services.map((service, index) => <ToolTable key={service.name} service={service} initial={index === 0}/>)}
    <footer className="mcp-notes small mute">
      <p>工具自称的影响只供参考，是否放行看你登记的</p>
      <p>调用时填的内容，对方都看得到</p>
      <p>它返回的内容算外部来源，不会当成你的话</p>
      <p>项目设成本机时，远程服务一律停用</p>
    </footer>
  </main>;
}
