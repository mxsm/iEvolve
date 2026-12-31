import { useReducer, useState } from 'react';
import { useView } from '../../backend/context';
import { Button, Icon } from '../../components/ui';
import type { Equipment as Data, McpEntry, Project, ProjectService, ToolChange } from '../../domain/generated';
import { refusalText, useT } from '../../i18n';
import { Decisions, Management } from './Management';
import './tools.css';

type Submit = (change: ToolChange) => void;

function Programs({ data, submit }: { data: Data; submit: Submit }) {
  const t = useT();
  const names = { native: t('home.native'), codex: 'Codex', dsh: 'DSH', pi: 'Pi' };
  return <>
    <p>{t('tools.live.hint')}</p>
    <p className="small mute">{data.exercise}</p>
    {data.executors.map(({ id, reason }) => {
      if (id === 'all') return null;
      const native = id === 'native';
      const local = native ? data.local : id !== 'codex';
      const model = native ? data.model : local ? 'qwen3:1.7b' : 'gpt-5.4-mini';
      const control = native ? t('tools.live.controlNative') : id === 'pi' ? t('tools.live.controlPi')
        : id === 'codex' ? t('tools.live.controlCodex') : t('tools.live.controlDsh');
      const budgets = [
        native ? t('tools.live.nativeTime') : t('tools.live.time'),
        native ? t('tools.live.nativeTurns') : id === 'dsh' ? t('tools.live.observed') :
          t('tools.live.calls', { count: id === 'pi' ? 8 : 4 }),
        native ? t('tools.live.tokens') : t('tools.live.observed'),
        local ? t('tools.live.zero') : native ? t('tools.live.cloudCost') : t('tools.live.unknown'),
      ];
      return <article key={id} data-executor={id} className="executor-details card knowledge-record">
        <header>
          <h2>{names[id]}</h2><code className="small">{model}</code>
          <span className="grow"/>
          {reason ? <p className="mute">{refusalText(t, {code: reason, details: {}})}</p> : <>
            <span className="c-ok">{t('tools.live.ready')}</span>
            <Button data-exercise onClick={() => submit({op: 'trial', who: id})}>{t('tools.executor.trial')}</Button>
          </>}
        </header>
        <section className="executor-map" aria-label={names[id] + ' · ' + t('tools.executor.boundaries')}>
          <div><h3>{t('tools.executor.project')}</h3>{t(native ? 'tools.live.native' : 'tools.live.copy')}</div>
          <Icon name="arrow"/>
          <div className="executor-environment"><h3><Icon name="shieldok" size={15}/>{t('tools.executor.inside')}</h3>
            {t('tools.live.inside')}</div>
          <Icon name="arrow"/>
          <div><h3>{t('tools.executor.outside')}</h3>{t(local ? 'tools.live.local' : 'tools.live.cloud')}</div>
        </section>
        <div className="executor-excluded small mute"><h3>{t('tools.executor.excluded')}</h3>{t('tools.live.excluded')}</div>
        <p>{control}</p>
        <section><h3>{t('tools.executor.budget')}</h3>
          <dl className="executor-budget small">{(['time', 'rounds', 'tokens', 'cost'] as const).map((item, i) =>
            <div key={item}><dt className="mute">{t(`tools.executor.${item}`)}</dt><dd>{budgets[i]}</dd></div>)}</dl>
        </section>
      </article>;
    })}
  </>;
}

function Registration({ submit }: {submit: Submit}) {
  const t = useT();
  const [remote, choose] = useState(false);
  const [name, rename] = useState('');
  const [command, program] = useState('');
  const [args, setArgs] = useState('');
  const [env, variables] = useState('');
  const [url, address] = useState('');
  const lines = (s: string) => s ? s.replace(/\n$/, '').split('\n') : [];
  return <section className="card knowledge-record" data-server-form>
    <h2 className="h2">{t('tools.live.form')}</h2>
    <p className="small mute">{t('tools.live.formNote')}</p>
    <div className="service-form">
      <label>{t('tools.live.name')}<input value={name} maxLength={128} onChange={e => rename(e.target.value)}/></label>
      <label>{t('tools.live.transport')}<select value={remote ? 'https' : 'stdio'} onChange={e => choose(e.target.value === 'https')}>
        <option value="stdio">stdio</option><option value="https">HTTPS</option></select></label>
      {remote ? <label>{t('tools.live.url')}<input value={url} maxLength={4096} onChange={e => address(e.target.value)}/></label> : <>
        <label>{t('tools.live.program')}<input value={command} onChange={e => program(e.target.value)}/></label>
        <label>{t('tools.live.args')}<textarea value={args} rows={3} onChange={e => setArgs(e.target.value)}/></label>
        <label>{t('tools.live.env')}<textarea value={env} rows={3} onChange={e => variables(e.target.value)}/></label>
      </>}
    </div>
    <div className="actions"><Button disabled={!name.trim() || !(remote ? url : command).trim()}
      onClick={() => submit(remote ? {op: 'registerRemote', name, url}
        : {op: 'registerLocal', name, command, args: lines(args), env: lines(env)})}>{t('tools.live.register')}</Button></div>
  </section>;
}

function Rule({ name, tool, submit }: {name: string; tool: McpEntry; submit: Submit}) {
  const t = useT();
  const [effect, setEffect] = useState(tool.effect ?? 'unknown');
  const [seconds, timeout] = useState(String(tool.seconds));
  return <tr>
    <td><code>{tool.name}</code></td>
    <td>{tool.hints.map(h => <div key={h}>{h}</div>)}{!tool.hints.length && '—'}</td>
    <td>
      {!tool.effect && <p className="small mute">{t('tools.mcp.unregistered')}</p>}
      <select value={effect} aria-label={t('tools.live.effect')} onChange={e => setEffect(e.target.value)}>
        <option value="unknown">{t('tools.live.unspecified')}</option>
        <option value="read">{t('tools.live.read')}</option>
        <option value="write">{t('tools.live.write')}</option>
        <option value="send">{t('tools.live.send')}</option>
      </select>
    </td>
    <td><input type="number" min={1} max={300} aria-label={t('tools.live.timeout')} value={seconds} onChange={e => timeout(e.target.value)}/></td>
    <td><Button size="s" disabled={!Number.isInteger(+seconds) || +seconds < 1 || +seconds > 300}
      onClick={() => submit({ op: 'rule', name, tool: tool.name, effect, seconds: +seconds })}>{t('tools.live.record')}</Button></td>
  </tr>;
}

function Service({ row, submit }: {row: ProjectService; submit: Submit}) {
  const t = useT();
  const [env, select] = useState<string[]>([]);
  const {name, status} = row;
  return <section className="card mcp-review" data-mcp-service>
    <header><h2 className="h2">{name}</h2><span className="chip">{t(`tools.live.${status}`)}</span></header>
    {row.command && <code className="mcp-command">{row.command}</code>}
    {row.requested.length > 0 && <p>{t('tools.mcp.requested', {variables: row.requested.join(', ')})}</p>}
    {status === 'pending' && row.requested.map(key => <label key={key}>
      <input type="checkbox" checked={env.includes(key)}
        onChange={e => select(e.target.checked ? [...env, key] : env.filter(k => k !== key))}/>{key}</label>)}
    {status === 'approved' && <p className="small">{row.selected.length ?
      t('tools.mcp.granted', {variables: row.selected.join(', ')}) : t('tools.mcp.none')}</p>}
    <div className="actions">
      {status === 'pending' && <Button onClick={() => submit({op: 'reviewServer', name, env})}>{t('tools.live.review')}</Button>}
      {status === 'approved' && <Button onClick={() => submit({op: 'discover', name})}>{t('tools.live.discover')}</Button>}
      {row.granted && <Button onClick={() => submit({op: 'revoke', name})}>{t('tools.live.revoke')}</Button>}
    </div>
    {status === 'approved' && <p className="small mute">{t('tools.live.ruleHelp')}</p>}
    {row.discovered && <p>{t(row.tools.length ? 'tools.live.last' : 'tools.live.none')}</p>}
    {row.tools.length > 0 && <div className="mcp-service service-rules">
      <table className="table"><thead><tr>
        <th>{t('tools.mcp.tool')}</th><th>{t('tools.mcp.claimed')}</th><th>{t('tools.mcp.registered')}</th>
        <th>{t('tools.live.timeout')}</th><th>{t('tools.live.record')}</th>
      </tr></thead>
        <tbody>{row.tools.map(tool => <Rule key={tool.name} tool={tool} name={name} submit={submit}/>)}</tbody>
      </table>
    </div>}
  </section>;
}

function Board({project, servers}: {project: string; servers: boolean}) {
  const t = useT();
  const [tick, refresh] = useReducer(n => n + 1, 0);
  const {snapshot, error} = useView('equipment', {project}, String(tick));
  return <Decisions project={project} refresh={refresh}>{act => {
    if (!snapshot) return <p role="status">{error ?? t('common.loading')}</p>;
    const data = snapshot.data;
    const submit: Submit = change => act({type: 'manageTools', project, revision: data.revision, change});
    if (!servers) return <Programs data={data} submit={submit}/>;
    return <>
      {!data.servers.length && data.writable && <p>{t('tools.live.empty')}</p>}
      {data.servers.map(row => <Service key={row.name + data.revision} row={row} submit={submit}/>)}
      {data.writable ? <Registration key={data.revision} submit={submit}/> : <p role="alert">{t('tools.live.unavailable')}</p>}
    </>;
  }}</Decisions>;
}

export function Equipment({projects, servers}: {projects: Project[]; servers: boolean}) {
  const t = useT();
  return <Management projects={projects} title={t(servers ? 'nav.mcp' : 'nav.executors')}>
    {project => <Board key={project} project={project} servers={servers}/>}
  </Management>;
}
