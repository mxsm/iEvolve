use ievolve_core::RunError;
pub use ievolve_model::openai::LOCAL_MODEL;
use ievolve_model::openai::{DEFAULT_EFFORT, DEFAULT_MODEL, LOCAL_EFFORT};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ModelProfile {
    pub name: &'static str,
    pub context: u64,
    pub tools: bool,
    pub images: bool,
    pub efforts: &'static [&'static str],
    pub edit_format: &'static str,
    pub destination: &'static str,
}

// Responses API effort matrix and individual context and input capabilities:
// https://developers.openai.com/api/docs/guides/deployment-checklist
// https://developers.openai.com/api/docs/models/gpt-6.3-astra
// https://developers.openai.com/api/docs/models/gpt-6.2-sol
// https://developers.openai.com/api/docs/models/gpt-6.1-terra
// https://developers.openai.com/api/docs/models/gpt-6-luna
const REASONING: &[&str] = &["low", "medium", "high", "xhigh", "max"];
const OPTIONAL: &[&str] = &["none", "low", "medium", "high", "xhigh", "max"];

const fn openai(name: &'static str, efforts: &'static [&'static str]) -> ModelProfile {
    ModelProfile {
        name,
        context: 1_050_000,
        tools: true,
        images: true,
        efforts,
        edit_format: "search_replace",
        destination: "openai",
    }
}

// The harness uses the edit format selected in docs/experiments/models.md.
// Local inference is limited to 8192 tokens with thinking disabled.
// https://ollama.com/library/qwen3:1.7b
// https://ollama.com/library/qwen3/tags
pub const PROFILES: &[ModelProfile] = &[
    openai("gpt-6.3-astra", REASONING),
    openai("gpt-6.2-sol", REASONING),
    openai("gpt-6.1-terra", OPTIONAL),
    openai("gpt-6-luna", OPTIONAL),
    ModelProfile {
        name: LOCAL_MODEL,
        context: 8192,
        tools: true,
        images: false,
        efforts: &[LOCAL_EFFORT],
        edit_format: "search_replace",
        destination: "local",
    },
];

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Selection {
    pub model: String,
    pub effort: String,
}

impl Selection {
    pub fn local(&self) -> bool {
        self.model == LOCAL_MODEL
    }
}

impl Default for Selection {
    fn default() -> Self {
        Self {
            model: DEFAULT_MODEL.into(),
            effort: DEFAULT_EFFORT.into(),
        }
    }
}

pub fn profile(name: &str) -> Result<&'static ModelProfile, RunError> {
    PROFILES
        .iter()
        .find(|p| p.name == name)
        .ok_or_else(|| RunError {
            code: "unsupported_model".into(),
        })
}

pub fn select(name: &str, effort: Option<&str>) -> Result<Selection, RunError> {
    let spec = profile(name)?;
    let effort = effort.unwrap_or(if name == LOCAL_MODEL {
        LOCAL_EFFORT
    } else {
        DEFAULT_EFFORT
    });
    if !spec.efforts.contains(&effort) {
        return Err(RunError {
            code: "unsupported_effort".into(),
        });
    }
    Ok(Selection {
        model: name.into(),
        effort: effort.into(),
    })
}

pub fn model_hint(code: &str) -> Option<&'static str> {
    match code {
        "images_unsupported" => Some(
            "This model cannot read images. Choose an image-capable model or start a text-only session.",
        ),
        "image_unavailable" => Some(
            "Use a readable project PNG or JPEG up to 4 MiB, 4096 pixels per side and 8 megapixels. Ignored files and links are blocked.",
        ),
        "no_pending_plan" => {
            Some("There is no finished plan to approve. Ask for one in plan mode.")
        }
        "plan_not_approved" => Some("The plan was not approved. The session stays in plan mode."),
        "image_limit" => Some("Attach up to two images per message."),
        "image_context_limit" => Some(
            "The new images exceed the remaining context. Try a smaller image or start a fresh session.",
        ),
        "clipboard_image_unavailable" => {
            Some("No readable clipboard image. Use @path for a project PNG or JPEG.")
        }
        "unsupported_model" => {
            Some("Unsupported model. Use /model in the terminal UI to list available names.")
        }
        "unsupported_effort" => Some(
            "Unsupported reasoning effort. Use /model in the terminal UI to see the supported levels.",
        ),
        "ollama_unavailable" | "model_unavailable" | "model_not_found" => {
            Some(ievolve_model::openai::guidance(
                &ievolve_core::ModelError::NeedsUser { code: code.into() },
            ))
        }
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn profile_inventory_covers_exactly_the_supported_models_and_destinations()
    -> Result<(), RunError> {
        assert_eq!(PROFILES.len(), 5);
        for name in [
            "gpt-6.3-astra",
            "gpt-6.2-sol",
            "gpt-6.1-terra",
            "gpt-6-luna",
        ] {
            let spec = profile(name)?;
            assert_eq!(spec.name, name);
            assert_eq!(spec.destination, "openai");
            assert_eq!(spec.context, 1_050_000);
            assert!(spec.tools && spec.images);
            assert_eq!(spec.edit_format, "search_replace");
            let selection = select(name, None)?;
            assert!(!selection.local());
            assert_eq!(selection.effort, "medium");
            for effort in ["low", "medium", "high", "xhigh", "max"] {
                assert_eq!(select(name, Some(effort))?.effort, effort);
            }
            let permits_none = matches!(name, "gpt-6.1-terra" | "gpt-6-luna");
            assert_eq!(select(name, Some("none")).is_ok(), permits_none);
        }
        let spec = profile("qwen3:1.7b")?;
        assert_eq!(spec.context, 8192);
        assert!(spec.tools && !spec.images);
        assert_eq!(spec.efforts, ["none"]);
        assert_eq!(spec.destination, "local");
        let selection = select(spec.name, None)?;
        assert!(selection.local());
        assert_eq!(selection.effort, "none");
        Ok(())
    }

    #[test]
    fn unknown_names_and_incompatible_efforts_never_fall_back() {
        assert_eq!(
            Selection::default(),
            Selection {
                model: "gpt-6.1-terra".into(),
                effort: "medium".into()
            }
        );
        for name in ["", "Terra", "qwen3", "gpt-6.2-sol ", "unknown"] {
            assert!(select(name, None).is_err_and(|e| e.code == "unsupported_model"));
        }
        for (name, effort) in [
            (LOCAL_MODEL, "low"),
            ("gpt-6.2-sol", "none"),
            ("gpt-6-luna", "minimal"),
            ("gpt-6.1-terra", ""),
        ] {
            assert!(select(name, Some(effort)).is_err_and(|e| e.code == "unsupported_effort"));
        }
    }
}
