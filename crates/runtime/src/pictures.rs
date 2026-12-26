use crate::{Selection, User};
use ievolve_core::RunError;
use std::path::Path;

pub(crate) fn attachments(
    project: &Path,
    goal: &str,
    user: Option<&dyn User>,
    selection: &Selection,
) -> Result<Vec<String>, RunError> {
    let mut images = Vec::new();
    let supported = crate::profile(&selection.model)?.images;
    if let Some(pic) = user.and_then(User::picture) {
        if !supported {
            return Err(unsupported());
        }
        images.push(pic.url().to_owned());
    }
    // Never interpret file references copied from untrusted pasted text.
    if !user.is_some_and(User::pasted) {
        for path in goal.split_whitespace().filter_map(|t| t.strip_prefix('@')) {
            let path = path.trim_end_matches([',', '.', ':', '，', '。', '！', '?', '？']);
            if !ievolve_tools::image_path(path) {
                continue;
            }
            if !supported {
                return Err(unsupported());
            }
            if images.len() >= 2 {
                return Err(RunError {
                    code: "image_limit".into(),
                });
            }
            images.push(
                ievolve_tools::project_image(project, path)?
                    .url()
                    .to_owned(),
            );
        }
    }
    Ok(images)
}

pub(crate) fn unsupported() -> RunError {
    RunError {
        code: "images_unsupported".into(),
    }
}

pub(crate) fn has_image(item: &ievolve_core::Item) -> bool {
    if !item.raw.get().contains("input_image") {
        return false;
    }
    serde_json::from_str::<serde_json::Value>(item.raw.get()).is_ok_and(|value| {
        ["content", "output"].into_iter().any(|key| {
            value[key]
                .as_array()
                .is_some_and(|parts| parts.iter().any(|p| p["type"] == "input_image"))
        })
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn pasted_text_has_no_authority_to_attach_project_images()
    -> Result<(), Box<dyn std::error::Error>> {
        struct Paste;
        impl User for Paste {
            fn pasted(&self) -> bool {
                true
            }
            fn answer(&self, _: &ievolve_core::AgentEvent) -> Result<Option<String>, RunError> {
                Ok(None)
            }
        }
        let temp = tempfile::tempdir()?;
        let local = crate::select(crate::LOCAL_MODEL, None)?;
        assert!(attachments(temp.path(), "@photo.png", Some(&Paste), &local)?.is_empty());
        assert!(
            attachments(temp.path(), "@photo.png", None, &local)
                .is_err_and(|e| e.code == "images_unsupported")
        );
        assert!(attachments(temp.path(), "@../photo.png", None, &Selection::default()).is_err());
        assert!(attachments(temp.path(), "mail@photo.png", None, &local)?.is_empty());
        Ok(())
    }
}
