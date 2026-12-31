import { useState } from 'react';
import { href } from '../../app/routes';
import { Button, Icon, Mark } from '../../components/ui';
import type { Equipment, McpEntry, ProjectService, ToolChange } from '../../domain/generated';
import { useT } from '../../i18n';
import { Disclosure, PreferencesSection } from '../settings/Preferences';

type Submit = (change: ToolChange) => void;

function Registration({ submit, empty }: {submit: Submit; empty: boolean}) {
  const t = useT();
  const [remote, choose] = useState(false);
  const [name, rename] = useState('');
  const [command, program] = useState('');
  const [args, setArgs] = useState('');
  const [env, variables] = useState('');
  const [url, address] = useState('');
  const lines = (s: string) => s ? s.replace(/\n$/, '').split('\n') : [];
  return <details className="pref-list pref-expand" open={empty} data-registration>
    <summary className="pref-row">
      <Icon name="plus"/><span>{t('tools.live.form')}</span>
      <span className="pref-end"><Icon name="right" size={16}/></span>
    </summary>
    <div className="pref-expanded" data-server-form>
      <p className="small mute">{t('tools.live.formNote')}</p>
      <div className="tool-fields">
        <label>{t('tools.live.name')}<input value={name} maxLength={128} onChange={e => rename(e.target.value)}/></label>
        <label>{t('tools.live.transport')}<select value={remote ? 'https' : 'stdio'} onChange={e => choose(e.target.value === 'https')}>
          <option value="stdio">stdio</option><option value="https">HTTPS</option></select></label>
        {remote ? <label>{t('tools.live.url')}<input autoComplete="off" value={url} maxLength={4096} onChange={e => address(e.target.value)}/></label> : <>
          <label>{t('tools.live.program')}<input autoComplete="off" value={command} onChange={e => program(e.target.value)}/></label>
          <label>{t('tools.live.args')}<textarea value={args} rows={3} onChange={e => setArgs(e.target.value)}/></label>
          <label>{t('tools.live.env')}<textarea value={env} rows={3} onChange={e => variables(e.target.value)}/></label>
        </>}
      </div>
      <div className="actions"><Button disabled={!name.trim() || !(remote ? url : command).trim()}
        onClick={() => submit(remote ? {op: 'registerRemote', name, url}
          : {op: 'registerLocal', name, command, args: lines(args), env: lines(env)})}>{t('tools.live.register')}</Button></div>
    </div>
  </details>;
}

function Rule({ name, tool, submit }: {name: string; tool: McpEntry; submit: Submit}) {
  const t = useT();
  const [effect, setEffect] = useState(tool.effect ?? 'unknown');
  const [seconds, timeout] = useState(String(tool.seconds));
  const effectName = (key: string | null) => t(key === 'read' ? 'tools.live.read' :
    key === 'write' ? 'tools.live.write' : key === 'send' ? 'tools.live.send' : 'tools.live.unspecified');
  return <Disclosure title={tool.name} icon={tool.effect === 'read' ? 'search' : 'terminal'}
    status={<span>{tool.effect ? effectName(tool.effect) : t('tools.mcp.ask')} · {tool.seconds} s</span>}>
    <div className="tool-hints">
      <span>{t('tools.mcp.claimed')}</span>
      {tool.hints.length ? tool.hints.map(h => <code key={h}>{h}</code>) : '—'}
    </div>
    {!tool.effect && <p className="small mute">{t('tools.mcp.unregistered')}</p>}
    <div className="tool-fields">
      <label>{t('tools.live.effect')}
        <select value={effect} onChange={e => setEffect(e.target.value)}>
          {['unknown', 'read', 'write', 'send'].map(key => <option key={key} value={key}>{effectName(key)}</option>)}
        </select>
      </label>
      <label>{t('tools.live.timeout')}
        <input type="number" min={1} max={300} value={seconds} onChange={e => timeout(e.target.value)}/>
      </label>
    </div>
    <Button disabled={!Number.isInteger(+seconds) || +seconds < 1 || +seconds > 300}
      onClick={() => submit({ op: 'rule', name, tool: tool.name, effect, seconds: +seconds })}>{t('tools.live.record')}</Button>
  </Disclosure>;
}

function Service({ row, submit }: { row: ProjectService; submit: Submit }) {
  const t = useT();
  const [env, select] = useState<string[]>([]);
  const { name, status } = row;
  return <>
    <PreferencesSection heading={name}>
      <div className="pref-inset">
        {row.command && <code className="tool-command">{row.command}</code>}
        {row.requested.length > 0 && <p>{t('tools.mcp.requested', {variables: row.requested.join(', ')})}</p>}
        {status === 'pending' && row.requested.map(key => <label className="actions" key={key}>
          <input type="checkbox" checked={env.includes(key)}
            onChange={e => select(e.target.checked ? [...env, key] : env.filter(k => k !== key))}/>{key}
        </label>)}
        {status === 'approved' && <p className="small">{row.selected.length ?
          t('tools.mcp.granted', {variables: row.selected.join(', ')}) : t('tools.mcp.none')}</p>}
        {status === 'approved' && <p className="small mute">{t('tools.live.ruleHelp')}</p>}
        {status === 'pending' && <p className="small mute">{t('tools.pendingNote')}</p>}
        {status !== 'approved' && status !== 'pending' && <p>{t(`tools.live.${status}`)}</p>}
        {row.discovered && <p>{t(row.tools.length ? 'tools.live.last' : 'tools.live.none')}</p>}
        <div className="actions">
          {status === 'pending' && <Button variant="primary" onClick={() => submit({op: 'reviewServer', name, env})}>{t('tools.live.review')}</Button>}
          {status === 'approved' && <Button onClick={() => submit({op: 'discover', name})}>{t('tools.live.discover')}</Button>}
          {row.granted && <Button onClick={() => submit({op: 'revoke', name})}>{t('tools.live.revoke')}</Button>}
        </div>
      </div>
    </PreferencesSection>
    {status === 'approved' && !!row.tools.length && <PreferencesSection heading={t('tools.rules', {name})}>
      {row.tools.map(tool => <Rule key={tool.name} tool={tool} name={name} submit={submit}/>)}
    </PreferencesSection>}
  </>;
}

export function McpServices({ data, submit, project }: { data: Equipment; submit: Submit; project: string }) {
  const t = useT();
  const [name, choose] = useState('');
  const current = data.servers.find(row => row.name === name) ?? data.servers[0];
  return <>
    <PreferencesSection heading={t('tools.servers')}>
      {!current && <p className="pref-note">{t('tools.live.empty')}</p>}
      {data.servers.map(row => {
        const approved = row.status === 'approved';
        const pending = row.status === 'pending';
        const transport = row.command.startsWith('[') ? 'stdio' : /^https:\/\//i.test(row.command) ? 'HTTPS' : '';
        return <button className="pref-row tool-service" data-mcp-service key={row.name} aria-pressed={current === row}
          onClick={() => choose(row.name)}>
          <Icon name={transport === 'HTTPS' ? 'globe' : 'plug'}/>
          <span><bdi>{row.name}</bdi>
            {transport && <small>{transport}{approved && ' · ' + t('tools.toolCount', {value: row.tools.length})}</small>}
          </span>
          <span className="pref-end">
            <span className="tool-state" data-state={approved ? 'ready' : pending ? 'pending' : 'idle'}>
              <Mark kind={approved ? 'ok' : pending ? 'ask' : 'idle'} size={15}/>
              {t(approved ? 'tools.approved' : pending ? 'tools.pending' : 'tools.unavailable')}
            </span><Icon name="right" size={16}/>
          </span>
        </button>;
      })}
    </PreferencesSection>
    {current && <Service key={current.name + data.revision} row={current} submit={submit}/>}
    {data.writable ? <Registration key={data.revision} empty={!current} submit={submit}/> :
      <p role="alert" className="pref-error">{t('tools.live.unavailable')}</p>}
    <a className="pref-related" href={href('/manage/access', { project })}>
      <Icon name="shield"/>{t('tools.serverAccess')}<Icon name="right" size={16}/>
    </a>
  </>;
}
