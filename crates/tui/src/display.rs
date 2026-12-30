#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct DisplayOptions {
    pub language: Language,
    pub theme: Theme,
    pub motion: Motion,
    pub screen: Screen,
}

/// Where the conversation goes.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Screen {
    /// The whole terminal, which returns to its earlier content on exit.
    Full,
    /// The history of the terminal, where it stays after exit.
    #[default]
    Scrollback,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Language {
    #[default]
    English,
    Chinese,
}
impl Language {
    pub fn parse(tag: &str) -> Option<Self> {
        if tag.eq_ignore_ascii_case("en") {
            Some(Self::English)
        } else if tag.eq_ignore_ascii_case("zh-CN") || tag.eq_ignore_ascii_case("zh") {
            Some(Self::Chinese)
        } else {
            None
        }
    }

    pub(crate) fn switched(self) -> Self {
        match self {
            Self::English => Self::Chinese,
            Self::Chinese => Self::English,
        }
    }

    pub(crate) fn text(self, en: &'static str, zh: &'static str) -> &'static str {
        match self {
            Self::English => en,
            Self::Chinese => zh,
        }
    }
}

/// Why the sandbox cannot run, with a way to repair it.
pub(crate) fn sandbox_fault(fault: ievolve_runtime::Fault) -> (&'static str, &'static str) {
    use ievolve_runtime::Fault::*;
    match fault {
        Windows => (
            "Native process containers are unavailable. Update Windows 11 and check the MXC security policy.",
            "原生进程容器不可用。请更新 Windows 11，并检查系统是否允许 MXC 进程容器。",
        ),
        Unsupported => (
            "Command isolation requires Windows 11 or Linux.",
            "命令隔离目前仅支持 Windows 11 和 Linux。",
        ),
        Python => (
            "The sandbox needs Python 3. Install the python3 package on Linux.",
            "沙箱缺少 Python 3。请在 Linux 中安装 python3。",
        ),
        Bubblewrap => (
            "The sandbox needs Bubblewrap. Install the bubblewrap package on Linux.",
            "沙箱缺少 Bubblewrap。请在 Linux 中安装 bubblewrap。",
        ),
        Inconclusive => (
            "The sandbox did not pass its test. Run ievolve sandbox check for the reason.",
            "沙箱没有通过检查。请运行 ievolve sandbox check 查看原因。",
        ),
    }
}

// Keep the runtime code visible so users can search logs in either language.
pub(crate) fn error_hint_zh(code: &str) -> Option<&'static str> {
    Some(match code {
        "images_unsupported" => "此模型不支持图片。请选择支持图片的模型，或新建纯文本会话。",
        "image_unavailable" => {
            "请使用项目内可读的 PNG 或 JPEG。图片不能超过 4 MiB、单边 4096 像素或总计 800 万像素。无法读取忽略文件和链接。"
        }
        "no_pending_plan" => "还没有可以批准的计划。先用 /plan 让它写一份。",
        "plan_not_approved" => "计划未批准，仍在计划模式。可以发送消息继续修改。",
        "image_limit" => "每条消息最多可附两张图片。",
        "image_context_limit" => "图片超出剩余上下文容量。请缩小图片或新建会话。",
        "clipboard_image_unavailable" => {
            "剪贴板中没有可读图片。可用 @path 引用项目内的 PNG 或 JPEG。"
        }
        "unsupported_model" => "不支持该模型。输入 /model 查看可用模型。",
        "unsupported_effort" => "不支持该推理强度。输入 /model 查看可用选项。",
        "ollama_unavailable" => "请在本机启动 Ollama 后重试。",
        "model_unavailable" => "请在 Ollama 中安装 qwen3:1.7b 后重试。",
        "model_not_found" => "模型不可用。请检查模型名称和项目权限。",
        "session_missing" => "找不到会话，请先发送一条消息或检查会话 ID。",
        "session_busy" => "此会话正在其他终端中使用。",
        "review_in_progress" => "正在审查变更，请等待完成或按 Esc 停止。",
        "invalid_submission" => "当前无法提交，请检查输入和任务状态。",
        "prompt_expired" => "本次确认已失效。",
        "preview_required" => "请先预览要删除的内容。",
        "verification_failed" => "项目检查未通过，请查看失败详情。",
        "not_verified" => "未能完成验证，请查看检查记录。",
        _ => return None,
    })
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
            // Nothing that the user answers here allows an action.
            Self::Question => Some(lang.text(
                "The model asks · an answer grants no permission",
                "模型提问 · 回答不会批准任何操作",
            )),
            _ => None,
        }
    }
}
