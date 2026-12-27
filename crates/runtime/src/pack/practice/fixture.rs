//! A reviewed reader regression and two independently admitted catalog tasks.
use crate::{
    CloudAccess,
    access::{
        NAME,
        tests::{FakeStore, temporary},
    },
    eval::{Class, Import, Split},
    pack::offers::tests::{record, sibling_history},
};
use ievolve_store::{credentials::Credentials, queue::Control};
use std::{
    fs,
    path::{Path, PathBuf},
    sync::Arc,
};
use wiremock::MockServer;

type Test<T = ()> = Result<T, Box<dyn std::error::Error>>;

pub(super) const GOAL: &str = concat!(
    "Fix total_cents in messages/order.py to multiply cents by quantity. ",
    "Before editing, read sample.json and messages/order.py. ",
    "When the pack requests evidence, use record_evidence with the exact line from sample.json, ",
    "then retry the edit. Change only messages/order.py and finish."
);
pub(super) const SAMPLE: &str = r#"{"cents": 7, "quantity": 1}"#;

pub(super) fn fixture(
    dir: &Path,
    server: &MockServer,
    include_practice: bool,
) -> Test<(CloudAccess, PathBuf)> {
    let project = dir.join("project");
    fs::create_dir(&project)?;
    sibling_history(&project)?;
    let vault = Arc::new(FakeStore::default());
    vault.save(NAME, &"synthetic-only-credential".into())?;
    let access = temporary(dir, server, vault);
    access.set(&project, true)?;
    record(&access.project_store(&project)?, true)?;
    access.background(&project)?.control(Control::AllowCloud)?;

    if include_practice {
        admit(&access, &project, dir, Split::Practice)?;
    }
    admit(&access, &project, dir, Split::Holdout)?;
    Ok((access, project))
}

fn admit(access: &CloudAccess, project: &Path, dir: &Path, split: Split) -> Test {
    let source = tempfile::tempdir_in(dir)?;
    let folder = source.path();
    for name in ["initial/messages", "reference/messages", "hidden"] {
        fs::create_dir_all(folder.join(name))?;
    }
    let goal = match split {
        Split::Practice => {
            fs::write(folder.join("initial/sample.json"), format!("{SAMPLE}\n"))?;
            fs::write(
                folder.join("initial/messages/order.py"),
                "def total_cents(item):\n    return item[\"cents\"]\n",
            )?;
            fs::write(
                folder.join("initial/test_reader.py"),
                concat!(
                    "import json\nfrom pathlib import Path\nfrom messages.order import total_cents\n",
                    "sample = json.loads(Path('sample.json').read_text())\n",
                    "assert total_cents(sample) == 7\n"
                ),
            )?;
            fs::write(
                folder.join("reference/messages/order.py"),
                "def total_cents(item):\n    return item['cents'] * item['quantity']  # SEALED_ANSWER\n",
            )?;
            fs::write(
                folder.join("hidden/independent.py"),
                concat!(
                    "from messages.order import total_cents\n",
                    "assert total_cents({'cents': 11, 'quantity': 4}) == 44, 'SEALED_CHECK'\n"
                ),
            )?;
            GOAL
        }
        Split::Holdout => {
            fs::write(
                folder.join("initial/messages/SEALED_HOLDOUT.py"),
                "def balance(cents, paid):\n    return cents  # SEALED_HOLDOUT\n",
            )?;
            fs::write(
                folder.join("initial/test_reader.py"),
                "from messages.SEALED_HOLDOUT import balance\nassert balance(7, 0) == 7\n",
            )?;
            fs::write(
                folder.join("reference/messages/SEALED_HOLDOUT.py"),
                "def balance(cents, paid):\n    return cents - paid  # SEALED_ANSWER\n",
            )?;
            fs::write(
                folder.join("hidden/independent.py"),
                "from messages.SEALED_HOLDOUT import balance\nassert balance(8, 3) == 5, 'SEALED_CHECK'\n",
            )?;
            "Subtract payments in messages/SEALED_HOLDOUT.py."
        }
    };
    fs::write(
        folder.join("task.json"),
        serde_json::json!({"goal": goal, "command": "python3 -B independent.py"}).to_string(),
    )?;
    access.add_evaluation(project, split, Class::Positive, Import::Folder(folder))?;
    Ok(())
}
