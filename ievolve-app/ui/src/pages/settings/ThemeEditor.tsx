import { useMemo, useState, useSyncExternalStore, type CSSProperties } from 'react';
import { useLocalPreference, writePreference } from '../../app/localPreference';
import { Icon } from '../../components/ui';
import { useT } from '../../i18n';
import { SelectField, Toggle } from './Preferences';

const fonts = ['Segoe UI','Noto Sans SC','Microsoft YaHei UI','Arial'];
const codeFonts = ['JetBrains Mono Variable','Cascadia Mono','Consolas'];
const fields = ['accent','background','foreground'] as const;
type Colors = Record<typeof fields[number],string>;
type Look = Colors & {
  contrast:number;
  ui:string;
  code:string;
  size:number;
  pointer:boolean;
  glass:boolean;
};

function luminance(hex:string) {
  const values = [1,3,5].map(i => {
    const s = parseInt(hex.slice(i,i+2),16)/255;
    return s <= .04045 ? s/12.92 : ((s+.055)/1.055)**2.4;
  });
  return values[0]!*.2126+values[1]!*.7152+values[2]!*.0722;
}

function isLook(data:unknown,dark:boolean): data is Look {
  if (!data || typeof data !== 'object') return false;
  const row = data as Look;
  return fields.every(field => typeof row[field] === 'string' && /^#[a-f0-9]{6}$/i.test(row[field])) &&
    typeof row.pointer === 'boolean' && typeof row.glass === 'boolean' &&
    (dark ? luminance(row.background)<.18 : luminance(row.background)>.4) &&
    Number.isInteger(row.contrast) && row.contrast >= 0 && row.contrast <= 100 &&
    fonts.includes(row.ui) && codeFonts.includes(row.code) && Number.isInteger(row.size) && row.size >= 11 && row.size <= 22;
}

function legible({foreground,background}: Colors) {
  const a = luminance(foreground), b = luminance(background);
  return (Math.max(a,b)+.05)/(Math.min(a,b)+.05) >= 4.5;
}

function subscribe(update:()=>void) {
  const observer = new MutationObserver(update);
  observer.observe(document.documentElement,{attributes:true,attributeFilter:['data-theme']});
  return () => observer.disconnect();
}

function useLook() {
  const dark = useSyncExternalStore(subscribe,() => document.documentElement.dataset.theme !== 'light');
  const key = dark ? 'appearance.dark.v1':'appearance.light.v1';
  const raw = useLocalPreference(key);
  const value = useMemo(() => {
    if (!raw) return;
    try {
      const look:unknown = JSON.parse(raw);
      if (isLook(look,dark) && legible(look)) return look;
    } catch { /* Unreadable customizations leave the default theme in place. */ }
  }, [dark,raw]);
  return {key,dark,value};
}

export function useWindowAppearance() {
  const {value} = useLook();
  if (!value) return {};
  const mix = (percent:number) => `color-mix(in srgb,${value.foreground} ${percent}%,${value.background})`;
  const ink = value.contrast / 100;
  const style = {
    '--ws-bg':value.background, '--bg':value.background, '--ws-text':value.foreground, '--ink':value.foreground,
    '--ws-ink':value.foreground, '--ws-blue':value.accent, '--run':value.accent,
    '--desk-bar':mix(2), '--desk-side':mix(2), '--desk-active':mix(10), '--desk-edge':mix(9),
    '--desk-dim':mix(54 + ink*12), '--desk-sub':mix(57 + ink*16), '--desk-label':mix(72 + ink*16),
    '--ws-muted':mix(57 + ink*17), '--ws-sub':mix(72 + ink*18), '--desk-input':mix(11),
    '--desk-input-edge':mix(18), '--ws-panel':mix(4), '--ws-floating':mix(9),
    '--desktop-font':`"${value.ui}",var(--sans)`, '--mono':`"${value.code}",monospace`, '--desktop-code-size':value.size+'px',
  } as CSSProperties;
  return {style,'data-custom-font':true,'data-code':true,'data-glass':value.glass,'data-pointer':value.pointer};
}

export function ThemeEditor() {
  const t = useT();
  const {key,dark,value} = useLook();
  const [status, report] = useState('');
  const [data, importing] = useState<string>();
  const [draft, set] = useState<{key:string; look:Look}>();
  const defaults = useMemo(() => {
    const root = getComputedStyle(document.documentElement);
    const color = (token:string) => root.getPropertyValue(token).trim().replace(/^#([0-9a-f])([0-9a-f])([0-9a-f])$/i,'#$1$1$2$2$3$3');
    return {background:color('--ws-bg'),foreground:color('--ws-text'),accent:color('--ws-blue'),
      ui:fonts[0]!,code:codeFonts[0]!,size:14,contrast:dark?60:45,glass:false,pointer:true};
  }, [dark]);
  const look = draft?.key === key ? draft.look : value ?? defaults;
  function change(patch: Partial<Look>) {
    const next = {...look, ...patch};
    set({key,look:next});
    if (!isLook(next,dark) || !legible(next)) { report(t('nav.lowContrast')); return; }
    report(writePreference(key,JSON.stringify(next)) ? '' : t('common.failed'));
  }
  function load() {
    try {
      const theme:unknown = JSON.parse(data ?? '');
      if (isLook(theme,dark) && legible(theme)) {
        change(theme);
        importing(undefined);
        return;
      }
    } catch { /* Show the localized import error below. */ }
    report(t('nav.invalidTheme'));
  }
  return <details className="look-editor">
    <summary>{t('nav.themeEditor')} · {t(dark?'nav.dark':'nav.light')}</summary>
    <div className="look-actions">
      <button type="button" onClick={() => importing(data === undefined ? '' : undefined)}><Icon name="share" size={15}/>{t('nav.importTheme')}</button>
      <button type="button" onClick={async () => {
        try { await navigator.clipboard.writeText(JSON.stringify(look,null,2)); report(t('nav.copiedText')); }
        catch { report(t('nav.copyFailed')); }
      }}><Icon name="copy" size={15}/>{t('nav.themeCopy')}</button>
      <button type="button" onClick={() => {
        if (!writePreference(key,null)) { report(t('common.failed')); return; }
        set(undefined); importing(undefined); report('');
      }}>{t('nav.resetLook')}</button>
      {status && <output>{status}</output>}
    </div>
    {data !== undefined && <>
      <textarea className="look-import" aria-label={t('nav.themeData')} placeholder={t('nav.themeData')} maxLength={4096} value={data} onChange={e => importing(e.target.value)}/>
      <button className="btn" type="button" onClick={load}>{t('nav.saveTheme')}</button>
    </>}
    <pre className="look-preview" style={{background:look.background,color:look.foreground,fontFamily:look.code,fontSize:look.size}}>
      <span style={{color:look.accent}}>const</span>{' theme = {\n  contrast: '+look.contrast+',\n  accent: "'+look.accent+'"\n}'}
    </pre>
    <div className="look-colors">
      {fields.map(field => <label key={field}><input type="color" value={look[field]} aria-label={t(`nav.${field}`)}
        onChange={e => change({[field]:e.target.value})}/>{t(`nav.${field}`)}<code>{look[field].toUpperCase()}</code></label>)}
    </div>
    <label className="look-range">{t('nav.contrast')}<input type="range" min={0} max={100} value={look.contrast}
      onChange={e => change({contrast:e.target.valueAsNumber})}/>{look.contrast}</label>
    <div className="pref-list">
      <SelectField title={t('nav.uiFont')} icon="doc" value={look.ui} change={ui => change({ui})}>
        {fonts.map(font => <option key={font}>{font}</option>)}
      </SelectField>
      <SelectField title={t('nav.codeFont')} icon="terminal" value={look.code} change={code => change({code})}>
        {codeFonts.map(font => <option key={font}>{font}</option>)}
      </SelectField>
      <SelectField title={t('nav.codeSize')} icon="edit" value={String(look.size)} change={size => change({size:Number(size)})}>
        {Array.from({length:12},(_,i) => <option key={i} value={i+11}>{i+11} px</option>)}
      </SelectField>
      <Toggle title={t('nav.glass')} icon="side" disabled={false} value={look.glass} change={glass => change({glass})}/>
      <Toggle title={t('nav.pointer')} icon="pick" disabled={false} value={look.pointer} change={pointer => change({pointer})}/>
    </div>
  </details>;
}
