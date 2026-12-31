import { useId } from 'react';
import { href } from '../app/routes';
import type { SessionProblem, TaskRemedy } from '../domain/generated';
import { useT } from '../i18n';
import { resources } from '../i18n/resources';
import { Button, Icon, Mark } from './ui';
import './errors.css';

type Props = {
  problem: SessionProblem;
  busy?: boolean;
  respond?: (choice: TaskRemedy) => void;
  review?: () => void;
  model?: string;
  project?: string;
  changes?: () => void;
};

export function TaskProblem({ problem, busy, respond, review, model, project, changes }: Props) {
  const t = useT();
  const title = useId();
  const { choices, remaining } = problem;
  const catalog = resources.en.translation.errors.task;
  type Kind = { [K in keyof typeof catalog]: typeof catalog[K] extends string ? never : K }[keyof typeof catalog];
  const known = (key: string): key is Kind =>
    Object.hasOwn(catalog, key) && typeof catalog[key as keyof typeof catalog] === 'object';
  const code = known(problem.code) ? problem.code : 'task_stopped';
  const watching = code === 'terminal';
  const stopped = code === 'interrupted';
  const modelSettings = project && ['invalid_api_key', 'project_consent_required', 'insufficient_quota',
    'original_model_unknown', 'provider_busy', 'local_model_required'].includes(code);
  const showChanges = changes && (stopped || code === 'publish_conflict' || code === 'recovery_required' || code === 'task_stopped');
  return <article className="error-card task-problem" data-error={code} aria-labelledby={title}>
    <div className="error-info">
      <h2 id={title}>{watching ? <Icon name="term"/> : stopped ? <Icon name="pause"/> : <Mark kind="bad" size={18}/>}
        {t(`errors.task.${code}.title`)}
      </h2>
      <dl>
        <dt>{t('errors.what')}</dt><dd>{t(`errors.task.${code}.what`)}</dd>
        <dt>{t('errors.now')}</dt><dd>{t(`errors.task.${code}.now`)}</dd>
      </dl>
      {model && modelSettings && <p className="problem-model"><Icon name="cpu" size={17}/><bdi>{model}</bdi></p>}
      {model && choices.includes('retry') && <p className="small">{t('approval.retryModel', { model })}</p>}
      {remaining && <p className="small">{t('errors.task.left', remaining)}</p>}
    </div>
    {((respond && choices.length > 0) || modelSettings || showChanges || review) && <div className="actions" aria-label={t('errors.actions')} role="group">
      {modelSettings && <a className="btn" href={href('/settings/model', { project })}>
        {t('nav.model')}<Icon name="right" size={14}/>
      </a>}
      {review && <Button onClick={review}>{t('errors.task.review')}</Button>}
      {showChanges && <Button onClick={changes}>{t('session.openChanges')}</Button>}
      {respond && choices.map((choice, index) =>
        <Button key={choice} variant={index ? 'plain' : 'primary'} disabled={busy}
          onClick={() => respond(choice)}>{t(`errors.task.${choice}`)}</Button>)}
    </div>}
  </article>;
}
