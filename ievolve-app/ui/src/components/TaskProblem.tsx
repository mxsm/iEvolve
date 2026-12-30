import { useId } from 'react';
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
};

export function TaskProblem({ problem, busy, respond, review, model }: Props) {
  const t = useT();
  const title = useId();
  const { choices, remaining } = problem;
  const catalog = resources.en.translation.errors.task;
  type Kind = { [K in keyof typeof catalog]: typeof catalog[K] extends string ? never : K }[keyof typeof catalog];
  const known = (key: string): key is Kind =>
    Object.hasOwn(catalog, key) && typeof catalog[key as keyof typeof catalog] === 'object';
  const code = known(problem.code) ? problem.code : 'task_stopped';
  const watching = code === 'terminal';
  return <article className="error-card" data-error={code} aria-labelledby={title}>
    <div className="error-info">
      <h2 id={title}>{watching ? <Icon name="term"/> : <Mark kind="bad" size={18}/>}
        {t(`errors.task.${code}.title`)}
      </h2>
      <dl>
        <dt>{t('errors.what')}</dt><dd>{t(`errors.task.${code}.what`)}</dd>
        <dt>{t('errors.now')}</dt><dd>{t(`errors.task.${code}.now`)}</dd>
      </dl>
      {model && choices.includes('retry') && <p className="small">{t('approval.retryModel', { model })}</p>}
      {remaining && <p className="small">{t('errors.task.left', remaining)}</p>}
    </div>
    {(choices.length > 0 || review) && <div className="actions" aria-label={t('errors.actions')} role="group">
      {respond && choices.map((choice, index) =>
        <Button key={choice} variant={index ? 'plain' : 'primary'} disabled={busy}
          onClick={() => respond(choice)}>{t(`errors.task.${choice}`)}</Button>)}
      {review && <Button variant="plain" onClick={review}>{t('errors.task.review')}</Button>}
    </div>}
  </article>;
}
