import type { NativeReview } from '../domain/generated';
import { providerName } from '../domain/native';
import { useT } from '../i18n';
import { Icon } from './ui';

export function NativeReviewBody({ review }: { review: NativeReview }) {
  const { op, project, host, provider } = review;
  const t = useT();
  return <>
    {op === 'grant' ? <>
      <p>{t('native.outbound')}</p>
      <p>{t(provider === 'deepseek' ? 'native.deepseekMemory' : 'native.openaiMemory')}</p>
    </> : <p>{t(op === 'remove' ? 'native.removeHint' : 'native.importHint')}</p>}
    <dl>
      <div><dt><Icon name="folder" size={17}/>{t('nav.project')}</dt><dd><bdi>{project}</bdi></dd></div>
      {op !== 'remove' && <div><dt><Icon name="globe" size={17}/>{t('native.sendTo')}</dt><dd>{host}</dd></div>}
    </dl>
    {op === 'grant' && <p className="small mute">{t('native.consent', {provider:providerName[provider]})}</p>}
    {op === 'replace' && <p className="small mute">{t('native.replaceHint')}</p>}
  </>;
}
