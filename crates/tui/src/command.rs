//! Every slash command. The menu, the parser and the help read this table.
use crate::{
    Language,
    packs::{Query, valid_id},
};
use ievolve_runtime::{ReviewTarget, SessionMode};
use std::path::PathBuf;

/// What the user asked for with a key or a command.
#[derive(Debug, PartialEq)]
pub(crate) enum Intent {
    PasteImage,
    ClearDraft,
    Skills,
    Packs(Query),
    Memory(String),
    Review(ReviewTarget),
    Outside(Box<Intent>),
    None,
    /// Stop the task, clear the draft or leave.
    Interrupt,
    Leave,
    Stop,
    /// Esc without anything to stop or clear.
    GoBack,
    /// Recall an older or newer message.
    Previous,
    Next,
    Search,
    OpenEditor,
    Compact,
    /// Show what the session changed.
    Changes,
    Models,
    Language(Option<Language>),
    Model(String, Option<String>),
    /// Show the modes, or choose one for the next message.
    Mode(Option<SessionMode>),
    /// Plan, optionally starting with this message.
    Plan(Option<String>),
    ApprovePlan,
    /// Go on to the next mode.
    NextMode,
    /// List the keys.
    Shortcuts,
    /// List the commands and the keys.
    Help,
    Status,
    Sandbox,
    /// Copy the last reply.
    Copy,
    /// Start another session, and optionally clear the screen.
    Fresh(bool),
    /// Choose another session.
    Resume,
    /// Write project instructions.
    Init,
    Servers,
    SignIn,
    SignOut,
    /// Keep the conversation in the terminal, or use the whole window.
    Layout,
    Exit,
    /// Run this command without the model.
    Command(String),
    /// The command has to wait until the task is over.
    Busy,
    Scroll(isize),
    Send(String),
    Steer(String),
    Queue(String),
    Undo(usize),
    Fork(usize, Option<PathBuf>),
    Invalid,
}

/// What a command does while a task is running.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Running {
    /// It works at once.
    Works,
    /// The new choice counts for the next message.
    NextMessage,
    /// It starts after the task.
    Queued,
    /// It shows its list, but changes nothing.
    Shows,
    /// The user has to stop the task or wait.
    Waits,
}

impl Running {
    pub fn about(self, l: Language) -> &'static str {
        match self {
            Self::Works => "",
            Self::NextMessage => l.text("applies to the next message", "下一条消息生效"),
            Self::Queued => l.text("runs after the task", "排到当前任务之后"),
            Self::Shows => l.text("only shows the list", "只能查看"),
            Self::Waits => l.text("stop the task first", "需要先停止任务"),
        }
    }
}

pub(crate) struct Command {
    pub name: &'static str,
    /// Another name for the same command.
    pub alias: Option<&'static str>,
    /// English and Chinese.
    pub about: (&'static str, &'static str),
    pub running: Running,
    /// Completion adds a space for the argument.
    argument: bool,
    parse: fn(&str) -> Intent,
}

const fn command(
    name: &'static str,
    about: (&'static str, &'static str),
    running: Running,
    parse: fn(&str) -> Intent,
) -> Command {
    Command {
        name,
        alias: None,
        about,
        running,
        argument: false,
        parse,
    }
}

impl Command {
    const fn or(mut self, alias: &'static str) -> Self {
        self.alias = Some(alias);
        self
    }

    const fn takes_text(mut self) -> Self {
        self.argument = true;
        self
    }
}

/// In the order of the menu. The runtime reserves the same names, so that a
/// skill cannot replace a command.
pub(crate) const COMMANDS: &[Command] = &[
    command(
        "help",
        ("Show commands and keys", "查看命令和快捷键"),
        Running::Works,
        |text| alone(text, Intent::Help),
    ),
    command(
        "status",
        (
            "Show the session, model, permissions and cost",
            "查看会话、模型、权限和费用",
        ),
        Running::Works,
        |text| alone(text, Intent::Status),
    ),
    command(
        "sandbox",
        (
            "Check command isolation, network and tool folders",
            "检查命令隔离、网络和工具目录",
        ),
        Running::Waits,
        |text| alone(text, Intent::Sandbox),
    ),
    command(
        "model",
        ("Switch model and reasoning effort", "切换模型与推理强度"),
        Running::Waits,
        model,
    ),
    command(
        "permissions",
        (
            "Change permissions or ask again about allowed actions",
            "修改权限模式，收回“不再询问”",
        ),
        Running::NextMessage,
        permissions,
    ),
    command(
        "plan",
        ("Plan before editing", "先出计划，再改文件"),
        Running::Queued,
        plan,
    ),
    command(
        "diff",
        ("Show the changes of this session", "查看本次会话的改动"),
        Running::Works,
        |text| alone(text, Intent::Changes),
    ),
    command(
        "review",
        ("Review Git changes read-only", "只读审查 Git 变更"),
        Running::Waits,
        review,
    ),
    command(
        "copy",
        ("Copy the last reply", "复制最后的答复"),
        Running::Works,
        |text| alone(text, Intent::Copy),
    ),
    command(
        "new",
        ("Start a new session", "开始新会话"),
        Running::Waits,
        |text| alone(text, Intent::Fresh(false)),
    ),
    command(
        "clear",
        (
            "Start a new session and clear the screen",
            "开始新会话并清屏",
        ),
        Running::Waits,
        |text| alone(text, Intent::Fresh(true)),
    ),
    command(
        "resume",
        ("Continue an earlier session", "继续以前的会话"),
        Running::Waits,
        |text| alone(text, Intent::Resume),
    ),
    command(
        "undo",
        ("Restore the state before a message", "回到指定消息之前"),
        Running::Waits,
        undo,
    )
    .takes_text(),
    command(
        "fork",
        ("Branch from a message", "从指定消息创建分支"),
        Running::Waits,
        fork,
    )
    .takes_text(),
    command(
        "compact",
        ("Compact this session", "压缩当前会话"),
        Running::Waits,
        |text| alone(text, Intent::Compact),
    ),
    command(
        "init",
        (
            "Write AGENTS.md with instructions for this project",
            "为项目生成 AGENTS.md",
        ),
        Running::Queued,
        |text| alone(text, Intent::Init),
    ),
    command(
        "memory",
        ("View project memory", "查看项目记忆"),
        Running::Waits,
        memory,
    ),
    command(
        "remember",
        ("Remember a project requirement", "记住一条项目要求"),
        Running::Waits,
        memory,
    )
    .takes_text(),
    command(
        "skills",
        ("Browse available skills", "浏览可用技能"),
        Running::Waits,
        |text| alone(text, Intent::Skills),
    ),
    command(
        "packs",
        ("View project packs and history", "查看项目能力包和历史记录"),
        Running::Waits,
        packs,
    ),
    command(
        "mcp",
        ("Show and approve MCP servers", "查看和授权外部工具（MCP）"),
        Running::Shows,
        |text| alone(text, Intent::Servers),
    ),
    command(
        "login",
        (
            "Save an OpenAI key or use Ollama",
            "登录 OpenAI 或改用 Ollama",
        ),
        Running::Waits,
        |text| alone(text, Intent::SignIn),
    ),
    command(
        "logout",
        ("Remove the saved OpenAI key", "删除已保存的 OpenAI 密钥"),
        Running::Waits,
        |text| alone(text, Intent::SignOut),
    ),
    command(
        "lang",
        ("Switch language · en / zh-CN", "切换语言 · en / zh-CN"),
        Running::Waits,
        language,
    ),
    command(
        "tui",
        (
            "Switch between full screen and terminal history",
            "切换全屏和终端滚动历史",
        ),
        Running::Works,
        |text| alone(text, Intent::Layout),
    ),
    command("exit", ("Exit", "退出"), Running::Waits, |text| {
        alone(text, Intent::Exit)
    })
    .or("quit"),
];

pub(crate) fn find(name: &str) -> Option<&'static Command> {
    COMMANDS
        .iter()
        .find(|command| command.name == name || command.alias == Some(name))
}

/// The commands of this build.
pub(crate) fn available() -> impl Iterator<Item = &'static Command> {
    COMMANDS
        .iter()
        .filter(|command| cfg!(feature = "learning") || command.name != "packs")
}

/// The commands that the menu offers for a prefix.
pub(crate) fn matching(prefix: &str) -> Vec<&'static str> {
    let named = |name: &str| !prefix.is_empty() && name.starts_with(prefix);
    available()
        .filter(|c| c.name.starts_with(prefix) || c.alias.is_some_and(named))
        .map(|command| command.name)
        .collect()
}

/// The draft after completing a command from the menu.
pub(crate) fn completed(name: &str) -> String {
    let space = find(name).is_some_and(|command| command.argument);
    format!("/{name}{}", if space { " " } else { "" })
}

/// The first word of a draft that starts with a slash.
pub(crate) fn name(text: &str) -> Option<&str> {
    text.split_whitespace().next()?.strip_prefix('/')
}

/// The command after `!`. A pasted text can start with an image in Markdown,
/// or have more lines than the user has read.
pub(crate) fn typed(text: &str, pasted: bool) -> Option<&str> {
    let command = text.trim().strip_prefix('!')?.trim();
    let message = command.is_empty() || command.starts_with('[');
    (!message && !(pasted && command.contains('\n'))).then_some(command)
}

/// What a command does during a task. The words after it can matter.
pub(crate) fn while_running(text: &str) -> Running {
    name(text)
        .and_then(find)
        .map_or(Running::Waits, |command| command.running)
}

pub(crate) fn parse(text: &str) -> Intent {
    if text == "/" {
        return Intent::Skills;
    }
    name(text)
        .and_then(find)
        .map_or(Intent::Invalid, |command| (command.parse)(text))
}

fn alone(text: &str, intent: Intent) -> Intent {
    if text.contains(char::is_whitespace) {
        Intent::Invalid
    } else {
        intent
    }
}

fn arguments(text: &str) -> std::iter::Skip<std::str::SplitWhitespace<'_>> {
    text.split_whitespace().skip(1)
}

fn memory(text: &str) -> Intent {
    Intent::Memory(text.into())
}

fn review(text: &str) -> Intent {
    ReviewTarget::parse(text).map_or(Intent::Invalid, Intent::Review)
}

fn model(text: &str) -> Intent {
    let mut words = arguments(text);
    match (words.next(), words.next(), words.next()) {
        (None, _, _) => Intent::Models,
        (Some(model), effort, None) => Intent::Model(model.into(), effort.map(str::to_owned)),
        _ => Intent::Invalid,
    }
}

fn permissions(text: &str) -> Intent {
    let mut words = arguments(text);
    match (words.next(), words.next()) {
        (None, _) => Intent::Mode(None),
        (Some(name), None) => {
            SessionMode::parse(name).map_or(Intent::Invalid, |mode| Intent::Mode(Some(mode)))
        }
        _ => Intent::Invalid,
    }
}

fn plan(text: &str) -> Intent {
    match text["/plan".len()..].trim() {
        "" => Intent::Plan(None),
        "approve" => Intent::ApprovePlan,
        goal => Intent::Plan(Some(goal.into())),
    }
}

fn language(text: &str) -> Intent {
    let mut words = arguments(text);
    match (words.next(), words.next()) {
        (None, None) => Intent::Language(None),
        (Some(tag), None) => {
            Language::parse(tag).map_or(Intent::Invalid, |lang| Intent::Language(Some(lang)))
        }
        _ => Intent::Invalid,
    }
}

// The whole namespace stays reserved without the learning feature. A local
// pack command must never fall through to the project skill resolver.
fn packs(text: &str) -> Intent {
    let mut words = arguments(text);
    let action = words.next();
    let id = words.next().filter(|id| valid_id(id));
    Intent::Packs(match (action, id, words.next(), words.next()) {
        (None, _, _, _) => Query::List,
        (Some("history"), Some(id), None, None) => Query::History(id.into()),
        #[cfg(feature = "learning")]
        (Some("stats"), Some(id), None, None) => Query::Stats(id.into()),
        #[cfg(feature = "learning")]
        (Some("wrong"), Some(id), Some(raw), None) if raw.bytes().all(|b| b.is_ascii_digit()) => {
            raw.parse::<i64>()
                .ok()
                .filter(|n| *n > 0)
                .map_or(Query::Help, |n| Query::Wrong(id.into(), n))
        }
        _ => Query::Help,
    })
}

/// A message number and the text after it.
fn numbered(text: &str) -> Option<(usize, Option<&str>)> {
    let mut fields = text.splitn(3, ' ').skip(1);
    let number = fields.next()?.parse().ok().filter(|n| *n > 0)?;
    Some((number, fields.next().map(str::trim)))
}

fn undo(text: &str) -> Intent {
    match numbered(text) {
        Some((number, None)) => Intent::Undo(number),
        _ => Intent::Invalid,
    }
}

fn fork(text: &str) -> Intent {
    numbered(text).map_or(Intent::Invalid, |(number, path)| {
        Intent::Fork(number, path.map(PathBuf::from))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_table_and_the_reserved_names_agree() {
        let mut names: Vec<_> = COMMANDS.iter().map(|command| command.name).collect();
        names.extend(COMMANDS.iter().filter_map(|command| command.alias));
        let mut reserved = ievolve_runtime::BUILTIN_COMMANDS.to_vec();
        if cfg!(not(feature = "learning")) {
            reserved.push("packs");
        }
        names.sort_unstable();
        reserved.sort_unstable();
        assert_eq!(names, reserved);
    }

    #[test]
    fn every_command_parses_and_has_two_descriptions() {
        for command in COMMANDS {
            assert!(!command.about.0.is_empty() && !command.about.1.is_empty());
            let names = [Some(command.name), command.alias];
            for name in names.into_iter().flatten() {
                assert_eq!(find(name).map(|c| c.name), Some(command.name));
                assert!(matching(name).contains(&command.name) || name == "packs");
                if !command.argument {
                    assert_ne!(parse(&format!("/{name}")), Intent::Invalid, "{name}");
                }
            }
        }
        assert_eq!(parse("/exit now"), Intent::Invalid);
        assert_eq!(parse("/sandbox"), Intent::Sandbox);
        assert_eq!(parse("/sandbox off"), Intent::Invalid);
        assert_eq!(matching("q"), ["exit"]);
    }

    #[test]
    fn an_exclamation_mark_starts_a_command_but_not_a_picture() {
        assert_eq!(typed("!npm test", false), Some("npm test"));
        assert_eq!(typed(" ! ls -a ", true), Some("ls -a"));
        assert_eq!(typed("!a\nb", false), Some("a\nb"));
        for (text, pasted) in [
            ("!", false),
            ("![cart](cart.png)", false),
            ("ls!", false),
            ("!a\nb", true),
        ] {
            assert_eq!(typed(text, pasted), None, "{text}");
        }
    }
}
