import { useT } from '../../i18n';

const navigation = [
  ['nav.newSession', 'Ctrl', 'N'],
  ['nav.search', 'Ctrl', 'K'],
  ['nav.settings', 'Ctrl', ','],
  ['nav.dismiss', 'Esc'],
] as const;
const sidebar = [
  ['nav.toggleProject', 'Enter'],
  ['nav.resize', '←', '→'],
  ['nav.resetWidth', 'Enter'],
] as const;

export function Shortcuts() {
  const t = useT();
  return <main className="page shortcut-page scroll" tabIndex={0} data-ready>
    <h1 className="h1">{t('nav.profile.shortcuts')}</h1>
    {([['nav.navigation', navigation], ['nav.sidebar', sidebar]] as const).map(([heading, commands]) =>
      <section key={heading} aria-label={t(heading)}>
        <h2>{t(heading)}</h2>
        <dl>{commands.map(([label, ...keys]) =>
          <div key={label}><dt>{t(label)}</dt>
            <dd>{keys.map(key => <kbd key={key}>{key}</kbd>)}</dd>
          </div>)}</dl>
      </section>)}
  </main>;
}
