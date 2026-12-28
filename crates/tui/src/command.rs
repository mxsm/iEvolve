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
    Scroll(isize),
    Send(String),
    Steer(String),
    Queue(String),
    Undo(usize),
    Fork(usize, Option<PathBuf>),
    Invalid,
}

pub(crate) struct Command {
    pub name: &'static str,
    /// English and Chinese.
    pub about: (&'static str, &'static str),
    /// Completion adds a space for the argument.
    argument: bool,
    parse: fn(&str) -> Intent,
}

/// In the order of the menu. The runtime reserves the same names, so that a
/// skill cannot replace a command.
pub(crate) const COMMANDS: &[Command] = &[
    Command {
        name: "model",
        about: ("Switch model and reasoning effort", "切换模型与推理强度"),
        argument: false,
        parse: model,
    },
    Command {
        name: "permissions",
        about: ("Change permissions", "修改权限模式"),
        argument: false,
        parse: permissions,
    },
    Command {
        name: "plan",
        about: ("Plan before editing", "先出计划，再改文件"),
        argument: false,
        parse: plan,
    },
    Command {
        name: "memory",
        about: ("View project memory", "查看项目记忆"),
        argument: false,
        parse: memory,
    },
    Command {
        name: "remember",
        about: ("Remember a project requirement", "记住一条项目要求"),
        argument: true,
        parse: memory,
    },
    Command {
        name: "review",
        about: ("Review Git changes read-only", "只读审查 Git 变更"),
        argument: false,
        parse: review,
    },
    Command {
        name: "diff",
        about: ("Show the changes of this session", "查看本次会话的改动"),
        argument: false,
        parse: |text| alone(text, Intent::Changes),
    },
    Command {
        name: "skills",
        about: ("Browse available skills", "浏览可用技能"),
        argument: false,
        parse: |text| alone(text, Intent::Skills),
    },
    Command {
        name: "packs",
        about: ("View project packs and history", "查看项目能力包和历史记录"),
        argument: false,
        parse: packs,
    },
    Command {
        name: "compact",
        about: ("Compact this session", "压缩当前会话"),
        argument: false,
        parse: |text| alone(text, Intent::Compact),
    },
    Command {
        name: "undo",
        about: ("Restore the state before a message", "回到指定消息之前"),
        argument: true,
        parse: undo,
    },
    Command {
        name: "fork",
        about: ("Branch from a message", "从指定消息创建分支"),
        argument: true,
        parse: fork,
    },
    Command {
        name: "lang",
        about: ("Switch language · en / zh-CN", "切换语言 · en / zh-CN"),
        argument: false,
        parse: language,
    },
];

pub(crate) fn find(name: &str) -> Option<&'static Command> {
    COMMANDS.iter().find(|command| command.name == name)
}

/// The commands that the menu offers for a prefix.
pub(crate) fn matching(prefix: &str) -> Vec<&'static str> {
    COMMANDS
        .iter()
        .map(|command| command.name)
        .filter(|name| cfg!(feature = "learning") || *name != "packs")
        .filter(|name| name.starts_with(prefix))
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
        let mut reserved = ievolve_runtime::BUILTIN_COMMANDS.to_vec();
        if cfg!(not(feature = "learning")) {
            reserved.push("packs");
        }
        names.sort_unstable();
        reserved.sort_unstable();
        assert_eq!(names, reserved);
    }
}
