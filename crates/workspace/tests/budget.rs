use ievolve_workspace::{ChangeKind, Workspace};
use std::{
    fs,
    path::Path,
    time::{Duration, Instant},
};

#[test]
fn repeated_snapshots_of_three_thousand_files_stay_under_one_second()
-> Result<(), Box<dyn std::error::Error>> {
    let dir = tempfile::tempdir()?;
    let project = dir.path().join("project");
    for n in 0..420 {
        fs::create_dir_all(project.join(format!("sub-{n}")))?;
    }
    for n in 0..3000 {
        fs::write(
            project.join(format!("sub-{}/file-{n}", n % 420)),
            format!("const N: usize = {n:04};\r\n"),
        )?;
    }
    let mut workspace = Workspace::open(&project, &dir.path().join("shadow.git"))?;
    let start = Instant::now();
    let first = workspace.snapshot()?;
    eprintln!("First snapshot {:?}", start.elapsed());
    let path = Path::new("sub-0/file-0");
    let mut previous = first;
    for i in 0..5 {
        if i == 4 {
            drop(workspace);
            workspace = Workspace::open(&project, &dir.path().join("shadow.git"))?;
        }
        if i != 0 {
            fs::write(project.join(path), format!("const X: usize = {i:04};\r\n"))?;
        }
        let start = Instant::now();
        let next = workspace.snapshot()?;
        let elapsed = start.elapsed();
        eprintln!("Repeat {}: {elapsed:?}", i + 1);
        assert!(elapsed <= Duration::from_secs(1), "{elapsed:?}");
        let delta = workspace.diff(previous, next)?;
        if i == 0 {
            assert!(delta.is_empty());
        } else {
            assert_eq!(delta.len(), 1);
            assert_eq!(delta[0].path, path);
            assert_eq!(delta[0].kind, ChangeKind::Modified);
        }
        previous = next;
    }
    Ok(())
}
