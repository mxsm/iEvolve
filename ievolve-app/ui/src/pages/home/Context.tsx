import { useSkillSuggestions } from '../../app/skillSuggestions';
import { useId, useMemo, useState, type KeyboardEvent } from 'react';
import { href } from '../../app/routes';
import { useView } from '../../backend/context';
import { Icon } from '../../components/ui';
import { useT } from '../../i18n';
import { matches } from '../library/catalog';
import { Picker } from '../library/Picker';
import type { Draft } from './drafts';

type Context = Pick<Draft, 'skill' | 'files'>;
export type ComposerContents = Pick<Draft, 'skill' | 'files' | 'text' | 'pasted'>;
type Source = { project: string; live?: boolean; native: boolean };
type Row = { id: string; title: string; detail: string; icon: 'file' | 'skill' | 'image' };
type Props = Source & { draft: ComposerContents; apply: (context: Context) => void };
type Kind = 'files' | 'skills';
const image = (name: string) => /\.(jpe?g|png)$/i.test(name) && !/\s/.test(name);

// The preview and start must see exactly the same task. Spaces, punctuation
// and filenames are literal prompt text, never shell arguments.
export function contextPrompt(text: string, { skill, files }: Context) {
  const task = text.trim();
  if (!task) return '';
  const refs = files?.map(path => '@' + (/\s|[",.:，。！?？]$/.test(path) ? JSON.stringify(path) : path));
  return [(skill ? '/' + skill + ' ' : '') + task, ...(refs ?? [])].join('\n');
}

function useChoices(kind: Kind | undefined, { project, live, native }: Source) {
  const t = useT();
  const files = useView('composer', kind === 'files' ? { project, files: true } : undefined);
  const skills = native && kind === 'skills';
  const access = useView('projectAccess', skills && live ? { project } : undefined);
  const sample = useView('access', skills && !live ? {} : undefined);
  const result = kind === 'files' ? files : live ? access : sample;
  const data = files.snapshot?.data;
  const tools = access.snapshot?.data?.skills ?? sample.snapshot?.data?.skills;
  const rows = useMemo<Row[]>(() => {
    if (kind === 'files') return (data?.files ?? []).map(id => {
      const split = id.lastIndexOf('/');
      return {
        id, title: id.slice(split + 1), detail: split < 0 ? t('home.root') : id.slice(0, split),
        icon: image(id) ? 'image' : 'file',
      };
    });
    return (tools ?? []).filter(skill => skill.usage !== 'off').map(({ name, purpose }) =>
      ({ id: name, title: '/' + name, detail: purpose, icon: 'skill' }));
  }, [kind, data, tools, t]);
  const empty = result.error ? t('common.failed') : !result.snapshot ? t('common.loading') :
    t(kind === 'files' ? 'home.noFiles' : 'home.noSkills');
  return { rows, empty, limited: data?.limited };
}

function toggle(context: Context, kind: Kind, id: string): Context {
  if (kind === 'skills') return { skill: context.skill === id ? undefined : id };
  const files = context.files ?? [];
  return { files: files.includes(id) ? files.filter(other => other !== id) : [...files, id] };
}

export function ContextPicker({ kind, draft, apply, dismiss, ...source }: Props & { kind: Kind; dismiss: () => void }) {
  const t = useT();
  const [staged, stage] = useState<Context>({ skill: draft.skill, files: draft.files });
  const { rows, empty, limited } = useChoices(kind, source);
  const files = kind === 'files';
  const label = t(files ? 'home.files' : 'home.skills');
  const hint = t(files ? 'home.findFiles' : 'home.findSkills');
  const entries = rows.map(row => {
    const checked = files ? !!staged.files?.includes(row.id) : row.id === staged.skill;
    return { ...row, checked, side: checked ? t('home.added') : undefined };
  });
  const info = source.native && !draft.pasted ? 'home.fileHint' : 'home.referenceHint';
  return <Picker title={t('home.addContext')} search={label} hint={hint} label={label}
    entries={entries} match={(q, row) => matches(q, row.id, row.detail)}
    select={{ toggle: id => stage(prev => ({ ...prev, ...toggle(prev, kind, id) })),
      apply: () => apply(staged), limit: 80, more: t('home.narrow') }}
    empty={empty} noMatches={entries.length ? t('home.noMatches') : empty}
    notice={files ? (limited ? t('home.narrow') + ' ' : '') + t(info) : t('home.skillHint')}
    footer={() => files
      ? <span className="mute">{t('home.fileCount', { count: staged.files?.length ?? 0 })}</span>
      : <a className="library-link" href={href('/manage/skills', { project: source.project })} onClick={dismiss}>
          {t('home.manageSkills')}<Icon name="right" size={14}/></a>}
    submit={t('home.done')} dismiss={dismiss}/>;
}

export function ContextChips({ draft, apply, disabled, native }: Props & { disabled: boolean }) {
  const t = useT();
  const { skill, files } = draft;
  if (!skill && !files?.length) return null;
  const chip = (kind: Kind, id: string) => {
    const picture = native && !draft.pasted && image(id);
    const label = kind === 'skills' ? '/' + id : id;
    const detail = picture ? t('home.image', { name: id }) : label;
    return <button type="button" key={kind + id} title={detail} aria-label={t('home.remove', { name: detail })}
      disabled={disabled} onClick={() => apply(toggle(draft, kind, id))}>
      <Icon name={kind === 'skills' ? 'skill' : picture ? 'image' : 'file'} size={16}/>
      <bdi className="clip">{kind === 'skills' ? label : id.split('/').pop()}</bdi><Icon name="x" size={12}/>
    </button>;
  };
  return <div className="context-chips scroll">
    {skill && chip('skills', skill)}
    {files?.map(file => chip('files', file))}
    {files?.some(image) && <small>{t(native && !draft.pasted ? 'home.imageHint' : 'home.referenceHint')}</small>}
  </div>;
}

type Token = { kind: Kind; from: number; to: number; query: string; index: number };

export function useMentions(source: Source, draft: ComposerContents, insert: (patch: ComposerContents, caret: number) => void) {
  const t = useT();
  const id = useId();
  const [token, set] = useState<Token>();
  const [suggestSkills] = useSkillSuggestions(source.project);
  const { rows, empty } = useChoices(token?.kind, source);
  const choices = token ? rows.filter(row => matches(token.query, row.id, row.detail)).slice(0, 6) : [];
  const active = token ? choices[token.index] ?? choices[0] : undefined;
  const close = () => set(undefined);

  function change(value: string, to: number) {
    const match = /(?:^|\s)([@/])([^\s@]*)$/.exec(value.slice(0, to));
    if (!match || (match[1] === '/' && (!source.native || !suggestSkills)) || /\S/.test(value.charAt(to))) { close(); return; }
    const query = match[2] ?? '';
    set({ kind: match[1] === '@' ? 'files' : 'skills', from: to - 1 - query.length, to, query, index: 0 });
  }
  function select(row: Row) {
    if (!token) return;
    const value = draft.text ?? '';
    const text = value.slice(0, token.from) + value.slice(token.to);
    const context = token.kind === 'skills' ? { skill: row.id } :
      { files: [...new Set([...(draft.files ?? []), row.id])] };
    insert({ ...context, text }, token.from);
    close();
  }
  function key(event: KeyboardEvent<HTMLTextAreaElement>) {
    if (!token || event.nativeEvent.isComposing || event.nativeEvent.keyCode === 229) return false;
    if (event.key === 'Escape') { close(); event.stopPropagation(); event.preventDefault(); return true; }
    if (event.altKey || event.metaKey || event.shiftKey || event.ctrlKey) return false;
    if (event.key === 'Enter') {
      event.preventDefault();
      if (active && !event.repeat) select(active);
      else close();
      return true;
    }
    if (active && (event.key === 'ArrowUp' || event.key === 'ArrowDown')) {
      event.preventDefault();
      const index = choices.indexOf(active) + (event.key === 'ArrowUp' ? -1 : 1);
      set({ ...token, index: (index + choices.length) % choices.length });
      return true;
    }
    if (['ArrowLeft', 'ArrowRight', 'Home', 'End', 'Tab'].includes(event.key)) close();
    return false;
  }
  const menu = token && <div className="context-suggestions" id={id} role="listbox"
    aria-label={t(token.kind === 'files' ? 'home.files' : 'home.skills')}>
    {choices.map((row, index) => <div key={row.id} id={id + index} role="option" aria-selected={row === active}
      onMouseDown={event => event.preventDefault()} onClick={() => select(row)}>
      <Icon name={row.icon} size={16}/><bdi className="clip">{row.title}</bdi><small className="clip">{row.detail}</small>
    </div>)}
    {!choices.length && <div role="option" aria-disabled="true" aria-selected="false">{rows.length ? t('home.noMatches') : empty}</div>}
  </div>;
  return { menu, change, close, key, controls: token ? id : undefined, active: active ? id + choices.indexOf(active) : undefined };
}
