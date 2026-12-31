use super::*;
use ievolve_evolve::{Capacity, Checkpoint, Control::*, DAILY_MICROS, Kind, Progress::*, Provider};

fn local() -> Capacity {
    Capacity {
        local: true,
        cloud_ceiling: Some(100),
    }
}
fn cloud() -> Capacity {
    Capacity {
        local: false,
        cloud_ceiling: Some(DAILY_MICROS),
    }
}

async fn unexpected(
    _: ievolve_evolve::Job,
    _: Provider,
) -> std::result::Result<Checkpoint, ievolve_store::StoreError> {
    panic!("a blocked job must not call a provider")
}

#[tokio::test]
async fn old_learning_settings_do_not_schedule_local_practice() -> Result {
    let temp = tempfile::tempdir()?;
    let project = temp.path().join("project");
    fs::create_dir(&project)?;
    let server = MockServer::start().await;
    let access = temporary(temp.path(), &server, Arc::new(FakeStore::default()));
    let queue = access.background(&project)?;
    queue.control(Enable)?;
    let db = access.consent.state_root(&project, false)?.join("state.db");
    rusqlite::Connection::open(db)?.execute("UPDATE queue_settings SET local_practice=0", [])?;
    assert!(queue.status()?.settings.enabled);
    assert_eq!(access.practice(&project, None).await?, Off);
    assert!(
        server
            .received_requests()
            .await
            .ok_or("requests")?
            .is_empty()
    );
    queue.control(Enable)?;
    assert!(queue.status()?.settings.local_practice);
    Ok(())
}

#[tokio::test]
async fn foreground_preempts_at_a_checkpoint_and_restart_resumes_once() -> Result {
    let temp = tempfile::tempdir()?;
    let project = temp.path().join("project");
    fs::create_dir(&project)?;
    let server = MockServer::start().await;
    let vault = Arc::new(FakeStore::default());
    let access = temporary(temp.path(), &server, vault.clone());
    let queue = access.background(&project)?;
    assert!(!queue.status()?.settings.enabled);
    assert!(!queue.enqueue("past", Kind::Review, 1)?);
    assert_eq!(queue.step(local(), unexpected).await?, Off);
    queue.control(Enable)?;
    assert!(queue.enqueue("past", Kind::Review, 1)?);
    let mut task = None;
    let step = queue
        .step(local(), async |job, provider| {
            assert_eq!(provider, Provider::Local);
            assert_eq!(job.cursor, 0);
            task = Some(access.consent.foreground()?);
            assert_eq!(queue.step(local(), unexpected).await?, Busy);
            Ok(Checkpoint {
                done: false,
                used_micros: 0,
            })
        })
        .await?;
    assert_eq!(step, Advanced);
    assert_eq!(queue.step(local(), unexpected).await?, Busy);
    assert!(queue.status()?.foreground);
    drop(task);
    drop(queue);
    let second = temporary(temp.path(), &server, vault);
    let queue = second.background(&project)?;
    assert!(!queue.enqueue("past", Kind::Review, 10)?);
    queue.control(Pause)?;
    assert_eq!(queue.step(local(), unexpected).await?, Paused);
    queue.control(Resume)?;
    assert_eq!(
        queue
            .step(local(), async |job, _| {
                assert_eq!((job.cursor, job.kind), (1, Kind::Review));
                Ok(Checkpoint {
                    done: true,
                    used_micros: 0,
                })
            })
            .await?,
        Advanced
    );
    assert!(!queue.enqueue("past", Kind::Review, 2)?);
    assert_eq!(queue.step(local(), unexpected).await?, Empty);
    assert!(queue.enqueue("past", Kind::Practice, 1)?);
    queue.control(Clear)?;
    assert!(queue.status()?.pending.is_empty());
    Ok(())
}

#[tokio::test]
async fn background_needs_both_grants_and_never_debits_a_task() -> Result {
    let temp = tempfile::tempdir()?;
    let project = temp.path().join("first");
    let other = temp.path().join("second");
    fs::create_dir(&project)?;
    fs::create_dir(&other)?;
    let server = MockServer::start().await;
    let vault = Arc::new(FakeStore::default());
    vault.save(NAME, &FAKE.into())?;
    let access = temporary(temp.path(), &server, vault);
    let queue = access.background(&project)?;
    queue.control(Enable)?;
    assert!(queue.enqueue("one", Kind::Review, 1)?);
    assert!(queue.control(AllowCloud).is_err());
    access.set(&project, true)?;
    assert_eq!(queue.step(cloud(), unexpected).await?, NoProvider);
    queue.control(AllowCloud)?;
    access.set(&project, false)?;
    assert_eq!(queue.step(cloud(), unexpected).await?, NoProvider);
    access.set(&project, true)?;
    queue
        .step(local(), async |_, provider| {
            assert_eq!(provider, Provider::Local);
            Ok(Checkpoint {
                done: false,
                used_micros: 0,
            })
        })
        .await?;
    assert_eq!(queue.status()?.spent_micros, 0);
    let limits = crate::Limits {
        usd_micros: 0,
        ..crate::DEFAULT_LIMITS
    };
    assert!(
        access
            .run_session(&project, None, "blocked", limits, None, |_| Ok(()))
            .await
            .is_err()
    );
    assert_eq!(
        queue
            .step(cloud(), async |_, provider| {
                assert_eq!(
                    provider,
                    Provider::Cloud {
                        model: "gpt-6-luna",
                        max_micros: DAILY_MICROS
                    }
                );
                assert_eq!(queue.status()?.spent_micros, DAILY_MICROS);
                Ok(Checkpoint {
                    done: false,
                    used_micros: DAILY_MICROS,
                })
            })
            .await?,
        Advanced
    );
    assert_eq!(queue.step(cloud(), unexpected).await?, Limit);
    let isolated = access.background(&other)?;
    assert!(!isolated.status()?.settings.enabled);
    assert!(isolated.status()?.pending.is_empty());
    assert_eq!(isolated.status()?.spent_micros, DAILY_MICROS);
    Mock::given(method("POST")).and(path("/v1/responses"))
        .respond_with(answer_with_calls(serde_json::json!([{"type":"message","role":"assistant","content":[{"type":"output_text","text":"Ok"}]}])))
        .expect(1).mount(&server).await;
    let mut seen = false;
    access
        .run_session(&project, None, "hello", crate::DEFAULT_LIMITS, None, |_| {
            if access.consent.foreground_active().unwrap_or_default() {
                seen = true;
            }
            Ok(())
        })
        .await?;
    assert!(seen && !queue.status()?.foreground);
    assert_eq!(queue.status()?.spent_micros, DAILY_MICROS);
    assert_eq!(server.received_requests().await.ok_or("requests")?.len(), 1);
    Ok(())
}

#[tokio::test]
async fn one_worker_yields_to_a_task_and_discards_a_cleared_step() -> Result {
    let temp = tempfile::tempdir()?;
    let project = temp.path().join("project");
    fs::create_dir(&project)?;
    let server = MockServer::start().await;
    let access = temporary(temp.path(), &server, Arc::new(FakeStore::default()));
    let queue = access.background(&project)?;
    queue.control(Enable)?;
    queue.enqueue("job", Kind::Consolidate, 1)?;
    let mut task = None;
    let mut sequence = Vec::new();
    let mut steps = Vec::new();
    queue
        .drive(
            async |last| {
                sequence.push(last);
                match last {
                    None => Some(local()),
                    Some(Advanced) => {
                        task = access.consent.foreground().ok();
                        Some(local())
                    }
                    Some(Busy) => {
                        drop(task.take());
                        Some(local())
                    }
                    _ => None,
                }
            },
            async |job, _| {
                steps.push(job.cursor);
                if job.cursor == 1 {
                    queue.control(Clear)?;
                }
                assert!(job.cursor < 2);
                Ok(Checkpoint {
                    done: false,
                    used_micros: 0,
                })
            },
        )
        .await?;
    assert_eq!(sequence, [None, Some(Advanced), Some(Busy), Some(Cleared)]);
    assert_eq!(steps, [0, 1]);
    assert!(queue.status()?.pending.is_empty());
    Ok(())
}
#[test]
fn a_foreground_session_waits_for_the_queue_catalog_but_not_a_session_writer() -> Result {
    let dir = tempfile::tempdir()?;
    let vault = FakeStore::default();
    let catalog = ievolve_store::Store::open_in(dir.path(), &vault)?;
    catalog.queue_settings()?;
    let checkpoint = std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(150));
        drop(catalog);
    });
    let session = ievolve_supervisor::Session::open(dir.path(), &vault, None);
    checkpoint.join().map_err(|_| "checkpoint panicked")?;
    let session = session?;
    let second = ievolve_supervisor::Session::open(dir.path(), &vault, Some(session.id()));
    assert_eq!(
        second.err().map(|err| err.code).as_deref(),
        Some("session_busy")
    );
    Ok(())
}
