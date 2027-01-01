import { useLayoutEffect, useRef, useState } from 'react';
import { href } from '../../app/routes';
import { useDefaults } from '../../app/shared';
import { allowed, chordOf, commands, defaults, storeBindings, useBindings, type Binding, type Bindings } from '../../app/shortcuts';
import { Button, Icon, IconButton } from '../../components/ui';
import { useT } from '../../i18n';
import { matches } from '../library/catalog';
import { PageHeading, PreferencesSection } from './Preferences';

const labels = {
  newSession: 'nav.newSession', search: 'nav.search', sidebar: 'settings.keySidebar',
  terminal: 'settings.keyTerminal', settings: 'nav.settings',
} as const;

function Keys({ value }: { value: string }) {
  return <span className="key-caps">{value.split('+').map(key =>
    <kbd key={key}>{key === 'Control' ? 'Ctrl' : key}</kbd>)}</span>;
}

function ChangeKey({ action, bindings, close }: { action: Binding; bindings: Bindings; close: (saved: boolean) => void }) {
  const t = useT();
  const ref = useRef<HTMLDialogElement>(null);
  const capture = useRef<HTMLDivElement>(null);
  const [candidate, record] = useState(bindings[action]);
  const [restricted, reject] = useState(false);
  const [failed, report] = useState(false);
  const conflict = commands.find(other => action !== other && bindings[other] === candidate);
  useLayoutEffect(() => {
    const dialog = ref.current!;
    const opener = document.activeElement;
    if (dialog.showModal) dialog.showModal();
    else dialog.open = true;
    capture.current?.focus();
    return () => {
      dialog.close?.();
      if (opener instanceof HTMLElement && opener.isConnected) opener.focus();
    };
  }, []);
  const canSave = !restricted && !conflict && candidate !== bindings[action];
  function save() {
    if (!canSave) return;
    if (storeBindings({ ...bindings, [action]: candidate })) close(true);
    else report(true);
  }
  return <dialog ref={ref} className="key-dialog" aria-labelledby="change-key" aria-describedby="change-key-hint"
    onCancel={e => { e.preventDefault(); close(false); }}
    onKeyDown={e => {
      e.stopPropagation();
      if (e.nativeEvent.isComposing || e.keyCode === 229) return;
      if (e.repeat) { e.preventDefault(); return; }
      if (e.key === 'Enter' && !e.ctrlKey && !e.metaKey && !e.altKey && e.target === capture.current) {
        e.preventDefault();
        save();
        return;
      }
      if (e.key === 'Escape') { e.preventDefault(); close(false); return; }
      if (['Shift', 'Control', 'Meta', 'Alt', 'Tab'].includes(e.key)) return;
      if ((e.key === 'Enter' || e.key === ' ') && !e.ctrlKey) return;
      e.preventDefault();
      const next = chordOf(e.nativeEvent);
      reject(!next);
      report(false);
      if (next) record(next);
      capture.current?.focus();
    }}>
    <header><h2 id="change-key">{t('settings.keyChange', { name: t(labels[action]) })}</h2>
      <IconButton label={t('nav.close')} icon="close" onClick={() => close(false)}/></header>
    <p id="change-key-hint">{t('settings.keyCapture')}</p>
    <div className="key-allowed">{allowed.map(key => <kbd key={key}>{key}</kbd>)}</div>
    <div className="key-result" role="status" ref={capture} tabIndex={-1}>
      <Keys value={candidate}/>
      {failed ? t('settings.keySaveError') : restricted ? t('settings.keyRestricted') :
        conflict ? t('settings.keyConflict', { name: t(labels[conflict]) }) : null}
    </div>
    <footer className="pref-actions">
      <Button onClick={() => close(false)}>{t('settings.cancel')}</Button>
      <Button variant="primary" disabled={!canSave} onClick={save}>{t('nav.profile.save')}</Button>
    </footer>
  </dialog>;
}

type Row = [label: string, key: string, action?: Binding | 'send'];
export function Shortcuts({ project }: { project?: string }) {
  const t = useT();
  const bindings = useBindings();
  const modified = useDefaults()?.modifiedEnter;
  const [query, search] = useState('');
  const [recording, record] = useState(false);
  const [editing, change] = useState<Binding>();
  const [saved, report] = useState<boolean>();
  const navigation = (id: Binding): Row => [t(labels[id]), bindings[id], id];
  const groups: [string, Row[]][] = [
    [t('settings.keyInput'), [
      navigation('newSession'), navigation('search'),
      [t('nav.commandMenu'),'Control+Shift+P'], [t('nav.findInChat'),'Control+F'],
      [t('nav.nextMatch'),'Control+G'], [t('nav.previousMatch'),'Shift+Enter'],
      [t('settings.sendAction'), modified ? 'Control+Enter' : 'Enter', 'send'], [t('settings.lineAction'), 'Shift+Enter'],
    ]],
    [t('settings.keyWindow'), [
      navigation('sidebar'), navigation('terminal'), navigation('settings'),
      [t('nav.projectDialog'), 'Control+O'], [t('nav.profile.shortcuts'), 'Control+/'],
      [t('nav.backward'), 'Control+['], [t('nav.forward'), 'Control+]'],
      [t('nav.zoomIn'), 'Control+='], [t('nav.zoomOut'), 'Control+-'], [t('nav.zoomReset'), 'Control+0'],
      [t('nav.pinChat'), 'Control+Alt+P'], [t('nav.renameChat'), 'Control+Alt+R'],
      [t('nav.archiveChat'),'Control+Shift+A'], [t('nav.unreadChat'),'Control+Shift+U'],
      [t('nav.chatByNumber'),'Control+1–9'], [t('nav.attentionChat'),'Control+Alt+A'],
      [t('nav.switchPanel'),'Control+Alt+B'], [t('nav.reviewOpen'),'Control+Shift+G'],
      [t('nav.browserOpen'),'Control+T'], [t('nav.browserAddress'),'Control+L'],
      [t('nav.browserReload'),'Control+R'], [t('nav.browserClose'),'Control+W'],
      [t('nav.dismiss'), 'Esc'], [t('settings.keyPanel'), 'F1'],
    ]],
    [t('nav.sidebar'), [
      [t('nav.toggleProject'), 'Enter'], [t('nav.resize'), '← / →'], [t('nav.resetWidth'), 'Enter'],
    ]],
  ];
  const visible = groups.map(([title, rows]) => ({
    title, items: rows.filter(([label, keys]) => matches(query, recording ? '' : title, recording ? '' : label, keys, keys.replace('Control', 'Ctrl'))),
  })).filter(({ items }) => items.length);
  return <main className="preferences scroll" data-ready>
    <div className="pref-content shortcut-page">
      <PageHeading title={t('nav.profile.shortcuts')} detail={t('settings.keyNotes')} platform="Windows"/>
      <div className="key-tools">
        <label className="library-input"><Icon name="search" size={17}/>
          <input type="search" aria-label={t('settings.keyFilter')} placeholder={t(recording?'nav.recordKeys':'settings.keyFilter')}
            onKeyDown={e => {
              if (!recording || e.key === 'Tab' || e.nativeEvent.isComposing) return;
              e.preventDefault();
              e.stopPropagation();
              if (e.key === 'Escape') { record(false); search(''); return; }
              if (e.key === 'Backspace') { search(''); return; }
              if (['Shift','Control','Alt','Meta'].includes(e.key)) return;
              const key = e.key.length === 1 ? e.key.toUpperCase() : e.key;
              search([e.ctrlKey && 'Control', e.altKey && 'Alt', e.shiftKey && 'Shift', key].filter(Boolean).join('+'));
            }}
            value={query} onChange={e => search(e.target.value)}/>
        </label>
        <button className="library-link" aria-pressed={recording} title={t('nav.recordKeys')} aria-label={t('nav.recordKeys')}
          onClick={e => { record(!recording); search(''); e.currentTarget.parentElement?.querySelector('input')?.focus(); }}>
          <Icon name="keyboard" size={16}/>
        </button>
        <button className="library-link" onClick={() => report(storeBindings(defaults))}>
          <Icon name="undo" size={16}/>{t('settings.keyReset')}
        </button>
        {saved !== undefined && <span role="status" className={saved ? 'pref-saved' : 'pref-error'}>
          {t(saved ? 'settings.keySaved' : 'settings.keySaveError')}
        </span>}
      </div>
      {!visible.length && <p role="status" className="pref-note">{t('settings.keyNone')}</p>}
      {visible.map(({ title, items }) => <PreferencesSection key={title} heading={title}>
        {items.map(([label, value, action]) =>
          <div key={label} className="key-line"><span>{label}</span>
            {action === 'send' ? <a href={href('/settings/general', project ? { project } : {})} title={t('settings.keyGeneral')}>
              <span className="sr">{t('settings.keyGeneral')} </span><Keys value={value}/><Icon name="right" size={15}/>
            </a> : action ? <button type="button" aria-haspopup="dialog" onClick={() => { report(undefined); change(action); }}>
              <span className="sr">{t('settings.keyChange', { name: label })} </span><Keys value={value}/>
            </button> : <Keys value={value}/>}
          </div>)}
      </PreferencesSection>)}
      <p className="pref-note">{t('settings.keyTip')}</p>
      {editing && <ChangeKey action={editing} bindings={bindings} close={success => {
        change(undefined);
        if (success) report(true);
      }}/>}
    </div>
  </main>;
}
