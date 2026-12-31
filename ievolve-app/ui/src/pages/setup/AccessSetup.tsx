import { useLayoutEffect, useRef, useState } from 'react';
import { href, type Route } from '../../app/routes';
import { useBackend } from '../../backend/context';
import { LanguageSelector } from '../../components/LanguageSelector';
import { Button, Icon } from '../../components/ui';
import type { Project, SharedPreferences } from '../../domain/generated';
import { useT } from '../../i18n';
import { actionProblem, ProjectReview } from '../native/Connections';
import './setup.css';

export function SetupHeading({ title, explanation }: {title:string; explanation:string}) {
  return <header className="setup-heading">
    <span className="setup-signal" data-state="ready"><Icon name="folder" size={29} width={1.6}/></span>
    <div><h1>{title}</h1><p className="mute">{explanation}</p></div>
    <LanguageSelector compact/>
  </header>;
}

type Props = {prefs:SharedPreferences; projects:Project[]; route:Route; enabled:(id:string) => void};

export function AccessSetup({prefs, projects, route, enabled}: Props) {
  const t = useT();
  const backend = useBackend();
  const current = route.project ? projects.find(p => p.id === route.project) : projects[0];
  const project = current?.id;
  const fromDraft = route.source === 'draft';
  const setDefault = route.source === 'defaults';
  const checked = prefs.values.startup === 'local';
  const filesOnly = prefs.values.startup === 'fileReview';
  const destination = route.source === 'permissions' ? '/manage/access' : route.source === 'project' ? '/settings/project' :
    setDefault || route.source === 'advanced' ? '/settings/model' : '/';
  const back = href(destination, project ? {project} : {});
  const [reviewing, review] = useState(false);
  const [problem, show] = useState('');
  const active = useRef(false);
  const running = useRef(false);
  useLayoutEffect(() => {
    active.current = true;
    return () => { active.current = false; };
  }, []);

  const intent = t(setDefault ? 'native.accessDefaults' : fromDraft ? 'native.accessDraft' : 'native.accessUnchanged');

  async function finish(choice: 'read' | 'files' | 'local') {
    const readOnly = choice === 'read';
    if (reviewing || running.current || (!readOnly && !project)) return;
    if (readOnly && !checked && !filesOnly) { location.hash = back; return; }
    running.current = true;
    review(true);
    show('');
    try {
      const result = choice === 'files' && project
        ? await backend.act({type:'reviewFiles', project, revision:prefs.revision, setDefault})
        : await backend.act({type:'finishSetup',readOnly,revision:prefs.revision,project:project ?? null,
          ...(!readOnly && setDefault ? {setDefault:true} : {})});
      if (!active.current) return;
      if (result.kind === 'done') {
        if (!readOnly && fromDraft && project) enabled(project);
        location.hash = back;
      } else if (result.kind === 'refused' && result.reason.code === 'approval_declined') {
        show(t(choice === 'files' ? 'native.fileReviewDeclined' : 'native.accessDeclined'));
      } else show(actionProblem(t,result));
    } catch {
      if (active.current) show(t('setup.failed'));
    } finally {
      running.current = false;
      if (active.current) review(false);
    }
  }

  return <main className="setup access-setup scroll" data-ready data-setup>
    <div className="setup-body">
      <SetupHeading title={t('native.accessTitle')} explanation={t('native.accessOnly')}/>
      <div className="access-intent">
        {current && <strong><Icon name="folder" size={17}/>{current.name}</strong>}
        <p className="mute">{!project ? t('native.accessNoProject') :
          checked ? t('native.accessActive') : intent + ' ' + t('native.askNote')}</p>
        {!project && <a href={href('/setup')}>{t('setup.chooseFolder')}</a>}
      </div>
      {project && <section className="setup-file-review">
        <div>
          <h2>{t(filesOnly ? 'native.fileReviewActive' : 'native.fileReviewOption')}</h2>
          <p className="mute small">{t('native.fileReviewReason')}</p>
        </div>
        {!filesOnly && <Button data-review-files disabled={reviewing} onClick={() => void finish('files')}>
          {t('native.fileReview')}
        </Button>}
      </section>}
      {problem && <p role="alert">{problem}</p>}
      {project && reviewing && <ProjectReview project={project} busy/>}
      <footer>
        <a href={back}>{t('native.accessBack')}</a>
        <Button data-setup-read disabled={reviewing} onClick={() => void finish('read')}>
          {t(checked || filesOnly ? 'native.accessAllRead' : 'native.accessStay')}
        </Button>
        {!checked &&
          <Button data-enable-access variant="primary" disabled={!project || reviewing}
            onClick={() => void finish('local')}>{t('native.accessReview')}<Icon name="arrow" size={16}/></Button>}
      </footer>
    </div>
  </main>;
}
