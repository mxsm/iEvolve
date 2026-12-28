import { useState } from 'react';
import { useBackend, useView } from '../../backend/context';
import type { Refused } from '../../backend/refusal';
import { Button, Icon } from '../../components/ui';
import type { McpService, RepositoryService, ToolsAction } from '../../domain/tools';
import { refusalText, useT } from '../../i18n';
import './tools.css';

function ToolTable({ service, initial }: { service: McpService; initial: boolean }) {
  const t = useT();
  const [open, setOpen] = useState(initial);
  return <section className="mcp-service">
    <h2>
      <button aria-expanded={open} onClick={() => setOpen(!open)}>
        <span className="h2">{service.name}</span>
        <span className="c-ok small">{t('tools.mcp.connected')}</span>
        <span className="small mute">{service.location}</span>
        <Icon name={open ? 'down' : 'right'} size={14}/>
      </button>
    </h2>
    {open && <table className="table" aria-label={t('tools.mcp.table', { name: service.name })}>
      <thead><tr>
        <th scope="col">{t('tools.mcp.tool')}</th>
        <th scope="col">{t('tools.mcp.description')}</th>
        <th scope="col">{t('tools.mcp.claimed')}</th>
        <th scope="col">{t('tools.mcp.registered')}</th>
        <th scope="col">{t('tools.mcp.usage')}</th>
      </tr></thead>
      <tbody>{service.tools.map(tool => <tr key={tool.name}>
        <th scope="row"><code>{tool.name}</code></th>
        <td>{tool.description}</td>
        <td>{tool.claimed}</td>
        <td>{tool.registered ?? <span className="c-sun">{t('tools.mcp.unregistered')}</span>}</td>
        <td>{t(tool.readOnly ? 'tools.mcp.direct' : 'tools.mcp.ask')}</td>
      </tr>)}</tbody>
    </table>}
  </section>;
}

type Act = (action: ToolsAction) => Promise<void>;
function Review({ service, act, busy }: { service: RepositoryService; act: Act; busy: boolean }) {
  const t = useT();
  const [granted, setGranted] = useState<string[]>([]);
  const [show, setShow] = useState(false);
  const { state, name, command, requested } = service;
  const pending = state === 'pending';
  return <section className={pending ? 'mcp-review card gold' : 'mcp-review card'}>
    <header>
      <h2 className="h2">{pending ? t('tools.mcp.request', { name }) : name}</h2>
      {!pending && <span role="status" className={state === 'running' ? 'c-ok' : 'mute'}>
        {t(state === 'running' ? 'tools.mcp.running' : 'tools.mcp.disabled')}
      </span>}
      <p className="mute small">{service.source}</p>
    </header>
    <code className="mcp-command">{command}</code>
    {pending ? requested.map(variable => <label key={variable}>
      <input type="checkbox" checked={granted.includes(variable)} disabled={busy} onChange={e =>
        setGranted(e.target.checked ? [...granted, variable] : granted.filter(name => name !== variable))}/>
      <span>{t('tools.mcp.share')} <code>{variable}</code> {t('tools.mcp.shareHint')}</span>
    </label>) : <p>
      {t('tools.mcp.requested', { variables: requested.join(t('tools.mcp.separator')) })}{' '}
      {service.granted.length ? t('tools.mcp.granted', { variables: service.granted.join(t('tools.mcp.separator')) }) : t('tools.mcp.none')}
    </p>}
    <div className="actions">
      {pending && <Button disabled={busy} variant="primary" onClick={() => act({ type: 'tools', op: 'approve', command, granted })}>{t('tools.mcp.approve')}</Button>}
      {state === 'disabled' ?
        <Button disabled={busy} onClick={() => act({ type: 'tools', op: 'review' })}>{t('tools.mcp.review')}</Button> :
        <Button disabled={busy} onClick={() => act({ type: 'tools', op: 'disable' })}>{t(pending ? 'tools.mcp.decline' : 'tools.mcp.disable')}</Button>}
      <Button aria-expanded={show} onClick={() => setShow(!show)}>{t('tools.mcp.config')}</Button>
      <p className="mute small">{t(pending ? 'tools.mcp.pendingHint' :
        state === 'running' ? 'tools.mcp.disableHint' : 'tools.mcp.reviewHint')}</p>
    </div>
    {show && <pre className="mcp-command mono">{JSON.stringify({ mcpServers: { [name]: { command, requestedEnv: requested } } }, null, 2)}</pre>}
  </section>;
}

export function Mcp({ scene }: { scene?: string }) {
  const t = useT();
  const backend = useBackend();
  const { snapshot, error } = useView('tools', { scene });
  const [adding, setAdding] = useState(false);
  const [busy, setBusy] = useState(false);
  const [problem, setProblem] = useState<Refused | { kind: 'stale' | 'failed' }>();
  async function act(action: ToolsAction) {
    setBusy(true);
    setProblem(undefined);
    try {
      const result = await backend.act(action);
      if (result.kind !== 'done') setProblem(result);
      else setAdding(false);
    } catch {
      setProblem({ kind: 'failed' });
    } finally {
      setBusy(false);
    }
  }
  if (!snapshot) return <main className="state-page" role="status">{error || t('tools.mcp.loading')}</main>;
  const { services, repository, availableService } = snapshot.data;
  if (!services.length && !repository) return <main className="state-page">
    <Icon name="plug" size={32}/><h1 className="h1">{t('tools.mcp.empty')}</h1>
    <p>{t('tools.mcp.emptyHint')}</p>
  </main>;
  const pending = repository?.state === 'pending';
  return <main className="page scroll tools-page">
    <header className="page-head">
      <h1>{t(pending ? 'tools.mcp.pending' : 'nav.mcp')}</h1>
      <p>{t(pending ? 'tools.mcp.noStartup' : 'tools.mcp.priority')}</p>
      {availableService && <Button className="end" aria-expanded={adding} onClick={() => setAdding(!adding)}>{t('tools.mcp.add')}</Button>}
    </header>
    {adding && availableService && <section className="tools-notice card">
      <p className="grow">{t('tools.mcp.effect', { name: availableService.name, location: availableService.location })}</p>
      <Button disabled={busy} onClick={() => act({ type: 'tools', op: 'addService' })}>{t('tools.mcp.confirm')}</Button>
      <Button onClick={() => setAdding(false)}>{t('tools.cancel')}</Button>
    </section>}
    {problem && <p role="alert" className="c-bad">
      {problem.kind === 'refused' ? refusalText(t, problem.reason) : t(problem.kind === 'stale' ? 'tools.mcp.stale' : 'tools.mcp.failed')}
    </p>}
    {repository && <Review key={repository.command + repository.state} service={repository} act={act} busy={busy}/>}
    {services.map((service, index) => <ToolTable key={service.id} service={service} initial={index === 0}/>)}
    <footer className="mcp-notes small mute">
      <p>{t('tools.mcp.claimHint')}</p>
      <p>{t('tools.mcp.inputHint')}</p>
      <p>{t('tools.mcp.outputHint')}</p>
      <p>{t('tools.mcp.localHint')}</p>
    </footer>
  </main>;
}
