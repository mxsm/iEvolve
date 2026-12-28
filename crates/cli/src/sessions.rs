//! Finds sessions by the start of their ID, lists them and copies them.

use crate::{
    args::{Fork, Resume, SessionId, Target, usage},
    output::clean,
    project::Project,
    question,
};
use ievolve_runtime::{CloudAccess, Origin, StoredSession, Summary, desktop::Activity};
use std::{
    collections::HashMap,
    error::Error,
    fmt::Write as _,
    io::{self, IsTerminal, Write as _},
    path::Path,
    time::{Duration, SystemTime},
};

/// Older sessions stay reachable by ID. Reading every journal takes too long.
const SHOWN: usize = 20;

type Row = (StoredSession, Option<Summary>);

/// Open a session, or list the sessions when the command names none.
pub(super) fn resume(project: &Project, resume: &Resume) -> Result<(), Box<dyn Error>> {
    let Some(target) = resume.target() else {
        return list(project, resume.all);
    };
    let id = find(&project.root, &target)?;
    question::open(project, Some(&id), &resume.open)
}

/// Turn the session named on the command line into a whole ID.
pub(super) fn find(project: &Path, target: &Target) -> Result<String, Box<dyn Error>> {
    match target {
        Target::Session(id) => matching(project, id),
        Target::Latest => {
            let client = CloudAccess::system()?;
            for session in client.stored_sessions(project)? {
                if client.session_summary(&session)?.is_some() {
                    return Ok(session.id);
                }
            }
            Err("There is no session in this project yet.".into())
        }
    }
}

pub(super) fn matching(project: &Path, id: &SessionId) -> Result<String, Box<dyn Error>> {
    // The operation itself explains why a whole ID is not available.
    if id.complete() {
        return Ok(id.as_str().into());
    }
    let client = CloudAccess::system()?;
    let mut sessions = client.stored_sessions(project)?;
    sessions.retain(|session| session.id.starts_with(id.as_str()));
    match sessions.as_slice() {
        [session] => Ok(session.id.clone()),
        [] => Err(usage(format!(
            "No session in this project starts with {:?}. Run ievolve resume to list them",
            id.as_str()
        ))
        .into()),
        _ => {
            let rows = describe(&client, sessions, usize::MAX);
            Err(usage(format!(
                "Several sessions start with {:?}. Give more characters\n\n{}",
                id.as_str(),
                table(&rows, project, SystemTime::now()).trim_end()
            ))
            .into())
        }
    }
}

/// Read up to `limit` titles. A damaged session must not hide the others.
fn describe(client: &CloudAccess, sessions: Vec<StoredSession>, limit: usize) -> Vec<Row> {
    sessions
        .into_iter()
        .map(|session| {
            let summary = client.session_summary(&session).ok().flatten();
            (session, summary)
        })
        .take(limit)
        .collect()
}

fn list(project: &Project, all: bool) -> Result<(), Box<dyn Error>> {
    let client = CloudAccess::system()?;
    let sessions = if all {
        client.all_stored_sessions(&project.root)?
    } else {
        client.stored_sessions(&project.root)?
    };
    // Look one further to know whether the list is complete.
    let mut rows: Vec<Row> = sessions
        .into_iter()
        .filter_map(|session| {
            let summary = client.session_summary(&session).ok()??;
            Some((session, Some(summary)))
        })
        .take(SHOWN + 1)
        .collect();
    let more = rows.len() > SHOWN;
    rows.truncate(SHOWN);
    let mut out = io::stdout().lock();
    let place = if all { "" } else { " in this project" };
    if rows.is_empty() {
        writeln!(out, "There is no session{place} yet.")?;
    } else {
        write!(out, "{}", table(&rows, &project.root, SystemTime::now()))?;
    }
    if more {
        writeln!(
            out,
            "Showing the latest {SHOWN}. Older sessions open by ID."
        )?;
    }
    out.flush()?;
    if !io::stdin().is_terminal() || !io::stdout().is_terminal() {
        return Err(usage("Name a session, or use --last").into());
    }
    if !rows.is_empty() {
        writeln!(out, "\nOpen one with ievolve resume and its ID.")?;
    }
    Ok(())
}

/// The shortest prefix that tells all listed sessions apart.
fn width(rows: &[Row]) -> usize {
    (8..32)
        .find(|n| {
            let mut seen = HashMap::new();
            rows.iter()
                .all(|(session, _)| seen.insert(&session.id[..*n], ()).is_none())
        })
        .unwrap_or(32)
}

fn table(rows: &[Row], project: &Path, now: SystemTime) -> String {
    let width = width(rows);
    let mut text = format!(
        "{:width$}  {:<12}  {:<14}  SESSION\n",
        "ID", "UPDATED", "STATE"
    );
    for (session, summary) in rows {
        let state = match session.activity {
            Activity::Stopped => "idle",
            Activity::Running | Activity::Waiting | Activity::Terminal => "open elsewhere",
        };
        let title = match summary {
            None => "(review or subagent)".into(),
            Some(summary) => {
                let origin = match &summary.origin {
                    Origin::Interface => String::new(),
                    Origin::Command => " (exec)".into(),
                    Origin::Agent(name) => format!(" ({name})"),
                };
                format!("{}{origin}", summary.title)
            }
        };
        let _ = writeln!(
            text,
            "{:width$}  {:<12}  {state:<14}  {}",
            &session.id[..width],
            ago(now.duration_since(session.updated).unwrap_or_default()),
            clean(&title)
        );
        if session.project != project {
            let path = readable(&session.project);
            let _ = writeln!(text, "{:width$}  in {}", "", clean(&path));
        }
    }
    text
}

/// Windows adds a prefix to canonical paths that `cd` and other tools refuse.
fn readable(path: &Path) -> String {
    let path = path.to_string_lossy();
    path.strip_prefix(r"\\?\").unwrap_or(&path).to_owned()
}

fn ago(time: Duration) -> String {
    match time.as_secs() {
        0..60 => "just now".into(),
        s @ 60..3600 => format!("{} min ago", s / 60),
        s @ 3600..86400 => format!("{} h ago", s / 3600),
        s => format!("{} days ago", s / 86400),
    }
}

pub(super) fn fork(project: &Path, fork: &Fork) -> Result<(), Box<dyn Error>> {
    let id = matching(project, &fork.session)?;
    let target = match &fork.directory {
        Some(path) => path.clone(),
        None => {
            let name = project.file_name().ok_or("Give a directory for the copy")?;
            let mut name = name.to_owned();
            name.push("-fork");
            project.with_file_name(name)
        }
    };
    let child = CloudAccess::system()?
        .fork_session(project, &id, fork.before, &target)
        .map_err(|error| failed(&error.code, &id))?;
    let path = clean(&readable(&target.canonicalize()?));
    println!(
        "Created \"{path}\" with session {child}.\n\
         It is a separate project without network access. To continue with a cloud model:\n  \
         ievolve -C \"{path}\" egress allow openai\n  \
         ievolve -C \"{path}\" resume {}",
        &child[..8]
    );
    Ok(())
}

/// Explain an error about a session and keep its code for searching.
pub(super) fn failed(code: &str, id: &str) -> Box<dyn Error> {
    let hint = match code {
        "session_busy" => {
            return format!(
                "Another terminal is using this session. Follow it with: \
                 ievolve watch --json {id} ({code})"
            )
            .into();
        }
        "session_missing" => "This project has no such session. Run ievolve resume to list them.",
        "invalid_message" => "The session has no such message, or its last command is unfinished.",
        "command_check_required" => {
            "A command did not finish. Open the session once to settle it, then try again."
        }
        "memory_scope_changed" => {
            "The conversation quotes project memory, which must stay in this project."
        }
        "fork_destination_in_use" => "The folder exists or was used before. Name a new one.",
        "fork_sensitive_snapshot" => "The project files contain a secret, so nothing was copied.",
        "fork_copy_failed" => "The files could not be copied. Choose a folder outside the project.",
        _ => return code.into(),
    };
    format!("{hint} ({code})").into()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row(id: &str, project: &str, title: Option<&str>, origin: Origin) -> Row {
        let session = StoredSession {
            project: project.into(),
            id: format!("{id:0<32}"),
            created_at: 0,
            updated: SystemTime::UNIX_EPOCH,
            activity: Activity::Stopped,
        };
        let title = title.map(Into::into);
        (session, title.map(|title| Summary { title, origin }))
    }

    #[test]
    fn a_table_tells_sessions_projects_and_origins_apart() {
        let mut rows = vec![
            row("abcdef0123", "one", Some("Fix the cart"), Origin::Interface),
            row("abcdef0129", "one", Some("Explain"), Origin::Command),
            row("77", "two", Some("Port it"), Origin::Agent("codex".into())),
            row("88", "one", None, Origin::Interface),
        ];
        rows[1].0.activity = Activity::Terminal;
        let now = SystemTime::UNIX_EPOCH + Duration::from_secs(7300);
        assert_eq!(
            table(&rows, Path::new("one"), now),
            "\
ID          UPDATED       STATE           SESSION
abcdef0123  2 h ago       idle            Fix the cart
abcdef0129  2 h ago       open elsewhere  Explain (exec)
7700000000  2 h ago       idle            Port it (codex)
            in two
8800000000  2 h ago       idle            (review or subagent)
"
        );
    }

    #[test]
    fn times_are_short() {
        for (seconds, expected) in [
            (59, "just now"),
            (60, "1 min ago"),
            (86_399, "23 h ago"),
            (172_800, "2 days ago"),
        ] {
            assert_eq!(ago(Duration::from_secs(seconds)), expected);
        }
    }
}
