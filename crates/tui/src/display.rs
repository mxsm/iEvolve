#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct DisplayOptions {
    pub language: Language,
    pub theme: Theme,
    pub motion: Motion,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Language {
    #[default]
    English,
    Chinese,
}
impl Language {
    pub(crate) fn text(self, en: &'static str, zh: &'static str) -> &'static str {
        match self {
            Self::English => en,
            Self::Chinese => zh,
        }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Theme {
    #[default]
    Terminal,
    Dark,
    Mono,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Motion {
    #[default]
    Full,
    Off,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Status {
    Ready,
    Editing,
    Attached,
    Running,
    Reviewing,
    StoppingReview,
    Stopping,
    Question,
    Approval,
    Watch,
}
impl Status {
    pub fn reviewing(self) -> bool {
        matches!(self, Self::Reviewing | Self::StoppingReview)
    }

    pub fn label(self, lang: Language) -> &'static str {
        match self {
            Self::Ready => lang.text("ready", "就绪"),
            Self::Editing => lang.text("editing", "编辑中"),
            Self::Attached => lang.text("image attached", "已附图片"),
            Self::Running => lang.text("running", "执行中"),
            Self::Reviewing => lang.text("reviewing", "审查中"),
            Self::StoppingReview => lang.text("stopping review", "正在停止审查"),
            Self::Stopping => lang.text("stopping", "正在停止"),
            Self::Question => lang.text("question", "提问"),
            Self::Approval => lang.text("approval", "等待授权"),
            Self::Watch => lang.text("watch", "旁观"),
        }
    }
    pub fn prompt(self, lang: Language) -> Option<&'static str> {
        match self {
            Self::Approval => Some(lang.text(
                "Approval · type yes to allow or no with a reason",
                "授权 · 输入 yes 允许，或输入 no 并说明原因",
            )),
            Self::Question => Some(lang.text("Question · enter an answer", "提问 · 输入回答")),
            _ => None,
        }
    }
}
