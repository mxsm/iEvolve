import type { NativeReview } from '../domain/generated';
import { providerName } from '../domain/native';
import { useT } from '../i18n';
import { Icon } from './ui';

// Format only the project row. The original facts and approval identity stay with the host.
function projectLabel(path: string) {
  if (!path.startsWith('\\\\?\\')) return path;
  const rest = path.slice(4);
  if (/^[a-z]:\\/i.test(rest)) return rest;
  if (/^UNC\\[^\\]+\\[^\\]+/i.test(rest)) return '\\\\' + rest.slice(4);
  return path;
}

export function ReviewProject({ project }: { project: string }) {
  const t = useT();
  return <div>
    <dt><Icon name="folder" size={17}/>{t('nav.project')}</dt>
    <dd><bdi>{projectLabel(project)}</bdi></dd>
  </div>;
}

export function NativeReviewBody({ review }: { review: NativeReview }) {
  const { op, project, host, provider } = review;
  const t = useT();
  return <>
    {op === 'grant' ? <>
      <p>{t('native.outbound')}</p>
      <p>{t(provider === 'deepseek' ? 'native.deepseekMemory' : 'native.openaiMemory')}</p>
    </> : <p>{t(op === 'remove' ? 'native.removeHint' : 'native.importHint')}</p>}
    <dl>
      <ReviewProject project={project}/>
      {op !== 'remove' && <div><dt><Icon name="globe" size={17}/>{t('native.sendTo')}</dt><dd>{host}</dd></div>}
    </dl>
    {op === 'grant' && <p className="small mute">{t('native.consent', {provider:providerName[provider]})}</p>}
    {op === 'replace' && <p className="small mute">{t('native.replaceHint')}</p>}
  </>;
}
