use super::*;
use std::error::Error;

const SESSION: &str = "0123456789abcdef0123456789abcdef";

/// Split a documented command the way a shell does. Quotes do not nest.
fn split(line: &str) -> Vec<String> {
    let mut words = vec![];
    let mut word: Option<String> = None;
    let mut quote = None;
    for ch in line.chars() {
        match quote {
            Some(end) if ch == end => quote = None,
            Some(_) => word.get_or_insert_default().push(ch),
            None if ch == '"' || ch == '\'' => {
                quote = Some(ch);
                word.get_or_insert_default();
            }
            None if ch == ' ' => words.extend(word.take()),
            None => word.get_or_insert_default().push(ch),
        }
    }
    words.extend(word);
    words
}

fn read(line: &str) -> Result<Cli, clap::Error> {
    parse(split(line).into_iter().map(Into::into))
}

/// The usage error for a command line that must not start anything.
fn refused(line: &str) -> Result<String, Box<dyn Error>> {
    match read(line) {
        Ok(cli) => Err(format!("{line} was accepted as {cli:?}").into()),
        Err(error) if error.use_stderr() && error.exit_code() == 2 => Ok(error.to_string()),
        Err(error) => Err(format!("{line} was not a usage error: {error}").into()),
    }
}

#[test]
fn isolation_is_required_independently_of_who_approves() -> Result<(), Box<dyn Error>> {
    for prefix in ["", "resume --last", "exec", "exec resume --last"] {
        for mode in ["read-only", "plan", "ask", "auto"] {
            read(&format!(
                "{prefix} --permission-mode {mode} --sandbox-mode required task"
            ))?;
        }
        for mode in ["off", "allow-once", "host"] {
            let error = refused(&format!(
                "{prefix} --permission-mode ask --sandbox-mode {mode} task"
            ))?;
            assert!(error.contains("required"), "{error}");
        }
    }
    let Some(Command::Exec(task)) = read("exec --sandbox --sandbox-mode required task")?.command
    else {
        return Err("expected exec".into());
    };
    assert!(
        matches!(*task, Exec::New(task) if task.sandbox && task.launch.permission_mode.is_none())
    );
    Ok(())
}

#[test]
fn every_command_explains_itself() -> Result<(), Box<dyn Error>> {
    fn walk(command: &clap::Command, path: &str) -> Result<(), Box<dyn Error>> {
        for form in [
            format!("{path} --help"),
            format!("{path} -h"),
            format!("help {path}"),
        ] {
            let Err(help) = read(form.trim()) else {
                return Err(format!("{form} did not print help").into());
            };
            assert_eq!(help.kind(), ErrorKind::DisplayHelp, "{form}");
            assert!(!help.use_stderr() && help.exit_code() == 0, "{form}");
            let text = help.to_string();
            // Arguments can come between the words, as in `eval add <SPLIT> <CLASS> folder`.
            let usage = text.lines().find(|line| line.starts_with("Usage: ievolve"));
            let mut words = usage.unwrap_or_default().split(' ');
            assert!(
                usage.is_some() && path.split_whitespace().all(|name| words.any(|w| w == name)),
                "{form}\n{text}"
            );
        }
        for next in command.get_subcommands().filter(|c| c.get_name() != "help") {
            assert!(next.get_about().is_some(), "{path} {}", next.get_name());
            walk(next, format!("{path} {}", next.get_name()).trim_start())?;
        }
        for arg in command.get_arguments() {
            // A name such as SESSION explains a positional argument.
            assert!(
                arg.is_positional() || arg.is_hide_set() || arg.get_help().is_some(),
                "{path} {arg}"
            );
        }
        Ok(())
    }
    Cli::command().debug_assert();
    walk(&Cli::command(), "")?;
    for flag in ["--version", "-V"] {
        let Err(version) = read(flag) else {
            return Err("expected the version".into());
        };
        assert_eq!(version.exit_code(), 0);
        assert_eq!(
            version.to_string().trim(),
            concat!("ievolve ", env!("CARGO_PKG_VERSION"))
        );
    }
    Ok(())
}

#[test]
fn earlier_command_lines_keep_their_meaning() -> Result<(), Box<dyn Error>> {
    for (old, new) in [
        ("tui", ""),
        ("--project .. tui", "--project .."),
        (
            "tui --mode ask --max-usd 0.25 --lang zh --theme mono --motion off",
            "--permission-mode ask --max-usd 0.25 --lang zh-CN --theme mono --motion off",
        ),
        (
            "tui --model qwen3:1.7b --effort none",
            "-m qwen3:1.7b --effort none",
        ),
        ("tui --session SESSION", "resume SESSION"),
        (
            "--project .. tui --mode auto --session SESSION --max-usd 1",
            "--project .. resume SESSION --permission-mode auto --max-usd 1",
        ),
        ("run --json 'Fix it'", "exec --json 'Fix it'"),
        (
            "--project .. run --json 'Fix it'",
            "exec --project .. --json 'Fix it'",
        ),
        ("run --json '- fix it'", "exec --json -- '- fix it'"),
        ("run --json -1", "exec --json -- -1"),
        ("run --json help", "exec --json -- help"),
        ("run --json resume", "exec --json -- resume"),
        (
            "run --json --sandbox 'Count lines'",
            "exec --sandbox --json 'Count lines'",
        ),
        (
            "run --json --mode ask --plan 'Plan it'",
            "exec --json --permission-mode ask --plan 'Plan it'",
        ),
        (
            "run --json --model a --effort b --mode auto --deny-write x --deny-write y \
             --check a=b=c --check -x=y --remove-check z --without-packs --max-seconds 1 \
             --max-turns 2 --max-tokens 3 --max-usd 4.5 'Fix it'",
            "exec 'Fix it' --max-usd 4.5 --max-tokens 3 --max-turns 2 --max-seconds 1 \
             --without-packs --remove-check z --check a=b=c --check=-x=y --deny-write x \
             --deny-write y --permission-mode auto --effort b --model a --json",
        ),
        (
            "resume --json SESSION 'What next?'",
            "exec resume SESSION 'What next?' --json",
        ),
        (
            "--project .. resume --json SESSION --approve-plan --max-usd 1 '-- - go'",
            "--project .. exec resume --json SESSION --approve-plan --max-usd 1 -- '-- - go'",
        ),
        (
            "resume --json SESSION --mode auto --approve-plan 'Start'",
            "exec resume --json SESSION --permission-mode auto --approve-plan 'Start'",
        ),
        ("run --json /review", "review --json"),
        (
            "run --json --mode read-only --max-usd 0.12 --model qwen3:1.7b '/review branch fix/cart main'",
            "review --json --max-usd 0.12 --model qwen3:1.7b --branch fix/cart --base main",
        ),
        (
            "run --json --max-turns 2 '/review commit HEAD'",
            "review --json --max-turns 2 --commit HEAD",
        ),
        (
            "auth openai --from-file 'my key'",
            "login --from-file 'my key'",
        ),
    ] {
        // This prompt starts with two dashes, which the earlier form refused.
        if old.contains("'-- - go'") {
            assert!(read(&old.replace("SESSION", SESSION)).is_err());
            assert!(read(&new.replace("SESSION", SESSION)).is_ok());
            continue;
        }
        // Earlier commands never read standard input, for example inside a shell loop.
        let new = if old.contains("run --json") && !old.contains("/review") {
            new.replacen("exec", "exec --no-stdin", 1)
        } else if old.contains("resume --json") {
            new.replacen("exec resume", "exec resume --no-stdin", 1)
        } else {
            new.into()
        };
        let [before, after] =
            [old, new.as_str()].map(|line| read(&line.replace("SESSION", SESSION)));
        assert_eq!(
            format!("{:?}", before.map_err(|e| format!("{old}\n{e}"))?),
            format!("{:?}", after.map_err(|e| format!("{new}\n{e}"))?),
            "{old}"
        );
    }
    Ok(())
}

#[test]
fn only_earlier_forms_come_with_a_note() -> Result<(), Box<dyn Error>> {
    let note =
        |line: &str| legacy::note(&split(line).into_iter().map(Into::into).collect::<Vec<_>>());
    for (line, new) in [
        ("tui --lang zh", "`ievolve`"),
        ("tui --session SESSION", "`ievolve resume <session-id>`"),
        (
            "--project .. run --json 'private goal'",
            "`ievolve exec --json`",
        ),
        ("run 'private goal'", "`ievolve exec`"),
        ("run --json /review", "`ievolve review --json`"),
        (
            "resume --json SESSION 'private goal'",
            "`ievolve exec resume --json`",
        ),
        ("auth openai --from-file private", "`ievolve login`"),
    ] {
        let text = note(line).ok_or(line)?;
        assert!(text.contains(new), "{text}");
        assert!(!text.contains("private"), "{text}");
    }
    for line in [
        "",
        "'Fix it'",
        "exec --json 'Fix it'",
        "resume SESSION",
        "exec resume --json SESSION 'Go on'",
        "review --json",
        "login",
        "agent codex 'Fix it'",
        "--mode ask",
        "-- run --json hi",
    ] {
        assert_eq!(note(line), None, "{line}");
    }
    Ok(())
}

#[test]
fn short_options_mean_the_same_as_commands() -> Result<(), Box<dyn Error>> {
    for (short, long) in [
        ("-p 'Fix it'", "exec 'Fix it'"),
        ("--print", "exec"),
        ("-p -", "exec -"),
        (
            "--model x -p 'Fix it' --json",
            "exec --model x 'Fix it' --json",
        ),
        ("'Fix it' -p -o out.txt", "exec 'Fix it' -o out.txt"),
        ("-C dir -p hi", "-C dir exec hi"),
        ("-p review", "exec review"),
        ("-- -p", "-- -p"),
        ("-c", "resume --last"),
        ("-c 'Go on'", "resume --last 'Go on'"),
        ("--mode ask -c", "resume --last --mode ask"),
        ("-r", "resume"),
        ("-r abcd", "resume abcd"),
        ("-r abcd 'Go on'", "resume abcd 'Go on'"),
        ("-p -c 'Go on'", "exec resume --last 'Go on'"),
        ("-c -p --json -- -x", "exec resume --last --json -- -x"),
        ("'Go on' -p -r abcd", "exec resume abcd 'Go on'"),
        ("e hi", "exec hi"),
        (
            "exec --output-format stream-json hi",
            "exec hi --output-format stream-json",
        ),
    ] {
        let [short, long] = [short, long].map(|line| read(line).map(|cli| format!("{cli:?}")));
        assert_eq!(short?, long?);
    }
    Ok(())
}

#[test]
fn other_commands_keep_their_form() -> Result<(), Box<dyn Error>> {
    let lines = "
        watch --json SESSION
        events --json SESSION --after 0
        events --json SESSION --after 3 --timings
        events --json SESSION --after 3 --progress
        events --json SESSION --after 18446744073709551615
        undo SESSION 1
        undo abcd 1
        fork abcd
        login
        login --with-api-key
        auth openai
        logout
        doctor
        completion bash
        fork abcd ../copy --before 2
        exec resume --last hi
        remember Keep old readers working
        remember 'Protocol | clients | legacy,readV1 | Keep old readers'
        remember '- starts with a dash'
        remember use --json where possible
        memory
        memory list
        evidence status
        evidence on
        evidence off
        evidence export
        evidence search parseHTTPReply
        evidence search --after
        egress status
        egress log
        egress allow openai
        egress revoke openai
        egress local
        egress unrestricted
        egress selected openai search example.org
        mcp status
        mcp tools cart
        mcp approve cart
        mcp approve cart CART_FLAG OTHER
        mcp rule cart total read 15
        mcp revoke cart
        sandbox check
        sandbox status
        sandbox status --json
        sandbox preflight
        sandbox preflight --json --check test=true
        sandbox tools status
        sandbox tools clear
        sandbox tools set /opt/rust 'C:/Program Files/rust'
        agent dsh folder goal
        agent dsh folder '- goal'
        agent dsh folder --task-mcp --max-seconds 9 --check a=b goal
        agent dsh folder --dsh-home home --max-requests 4 goal
        agent codex folder --max-requests 5 --task-mcp goal
        agent pi folder --max-seconds 300 --check 'unit=test x = x' goal
        agent continue run
        agent restart run
        agent delete run";
    let learning = "
        queue status
        queue on
        queue off
        queue pause
        queue resume
        queue clear
        queue allow-cloud
        queue revoke-cloud
        queue consolidate
        queue retrospect
        queue reviews
        queue history
        queue practice
        queue proposals
        queue rejections
        queue reject 3 'Too broad'
        pack check folder
        pack add folder
        pack list
        pack show compat
        pack show compat 2
        pack approve compat
        pack confirm compat 2
        pack reject compat 2 'Too broad'
        pack disable compat
        pack rollback compat
        pack history compat
        eval list
        eval show 1
        eval remove 1
        eval run cart
        eval run cart --arms A,B,C,D --model gpt-6-luna --effort low --max-usd 2
        eval run cart --resume latest
        eval report cart --run 7 --json
        eval add practice positive folder ../task
        eval add practice regression commit id --goal g --command c --hide t
        eval add holdout positive task s 1 --requirement r --hide t";
    for line in lines.lines().skip(1) {
        let line = line.trim().replace("SESSION", SESSION);
        read(&line).map_err(|error| format!("{line}\n{error}"))?;
        // Every command also accepts the project options.
        read(&format!("-C sub --project .. {line}")).map_err(|error| format!("{line}\n{error}"))?;
    }
    for line in learning.lines().skip(1).map(str::trim) {
        if cfg!(feature = "learning") {
            read(line).map_err(|error| format!("{line}\n{error}"))?;
        } else {
            assert!(refused(line)?.contains("not part of this build"), "{line}");
        }
    }
    Ok(())
}

#[test]
fn a_misspelled_command_starts_nothing() -> Result<(), Box<dyn Error>> {
    for (line, name) in [
        ("reviw", "review"),
        ("Review", "review"),
        ("resum", "resume"),
        ("exce", "exec"),
        ("exce --json 'Fix it'", "exec"),
        ("reviw --help", "review"),
        ("lgoin --from-file key", "login"),
        ("evnts", "events"),
        ("hlep", "help"),
        ("--mode ask reviw", "review"),
        ("-C . reviw", "review"),
        ("tui --lang en reviw", "review"),
    ] {
        let text = refused(line)?;
        assert!(text.contains(&format!("'{name}'")), "{line}\n{text}");
        assert!(text.contains("ievolve -- "), "{line}\n{text}");
    }
    for (line, prompt) in [
        ("-- reviw", "reviw"),
        ("-- review", "review"),
        ("--mode ask -- reviw", "reviw"),
        ("'reviw the parser'", "reviw the parser"),
        ("hello", "hello"),
        ("fix", "fix"),
        ("why?", "why?"),
        ("/review", "/review"),
        ("解释", "解释"),
        ("-- '- fix it'", "- fix it"),
    ] {
        let cli = read(line).map_err(|error| format!("{line}\n{error}"))?;
        assert!(cli.command.is_none(), "{line}");
        assert_eq!(cli.open.prompt.as_deref(), Some(prompt));
    }
    Ok(())
}

#[test]
fn usage_errors_name_the_bad_argument() -> Result<(), Box<dyn Error>> {
    for (line, named) in [
        ("--nope", "--nope"),
        ("fix the cart", "'the'"),
        ("fix the cart", "Put quotes around"),
        ("--lang en fix the cart", "Put quotes around"),
        ("egress nope", "unrecognized subcommand 'nope'"),
        ("''", "PROMPT"),
        ("--mode unsafe", "unsafe"),
        ("--image a --image b --image c", "--image"),
        ("--mode", "--permission-mode"),
        ("--model x exec --json hi", "--model"),
        ("'Fix it' review --json", "PROMPT"),
        ("exec --json resume SESSION hi", "--json"),
        ("exec resume --json hi there", "Invalid session ID"),
        ("run --json '/review branch topic' extra", "extra"),
        ("run --json --mode ask /review", "--mode"),
        ("run --json --sandbox /review", "--sandbox"),
        ("resume abc", "Invalid session ID"),
        ("resume 'Fix it'", "Invalid session ID"),
        ("resume --last abcd hi", "--last"),
        ("resume --last --all", "--all"),
        ("resume --all abcd", "--all"),
        ("resume --last ' '", "prompt is empty"),
        ("exec resume", "SESSION"),
        ("-c -r abcd", "--resume"),
        ("-r 'Fix it'", "Invalid session ID"),
        ("-c resume abcd", "--continue"),
        ("fork", "SESSION"),
        ("fork abcd copy --before 0", "Invalid message number"),
        ("resume SESSION --json hi", "--json"),
        ("exec --json --output-format text hi", "--output-format"),
        ("exec --output-format xml hi", "stream-json"),
        ("exec -o", "--output"),
        ("exec ''", "PROMPT"),
        ("-pm x hi", "-p"),
        ("resume SESSION -p hi", "-p"),
        ("tui 'Fix it'", "Fix it"),
        ("tui undo SESSION 1", "PROMPT"),
        ("tui --lang en undo SESSION 1", "--lang"),
        ("tui --session SESSION --session SESSION", "--session"),
        ("auth other --from-file key", "Do not write the key"),
        ("login secret", "Do not write the key"),
        ("login --from-file key --with-api-key", "--with-api-key"),
        ("completion cmd", "powershell"),
        ("watch SESSION", "--json"),
        ("events --json SESSION", "--after"),
        ("events --json SESSION --after -1", "Invalid event sequence"),
        ("events --json SESSION --after +1", "Invalid event sequence"),
        ("undo SESSION 0", "Invalid message number"),
        ("review --json --branch topic", "--base"),
        ("egress", "ievolve egress"),
        ("egress allow other", "other"),
        ("egress selected", "NAME"),
        ("mcp rule cart total delete 5", "delete"),
        ("sandbox tools set", "FOLDER"),
        ("agent dsh folder --dsh-home home goal", "--max-requests"),
        ("agent codex folder goal", "--max-requests"),
        ("agent codex folder --max-requests 9 goal", "--max-requests"),
        ("remember", "ENTRY"),
        ("memory show 0", "ID"),
    ] {
        let text = refused(&line.replace("SESSION", SESSION))?;
        assert!(text.contains(named), "{line}\n{text}");
    }
    if !cfg!(feature = "live") {
        for line in ["--record out", "exec --json --record out hi"] {
            assert!(refused(line)?.contains("--record"));
        }
    }
    Ok(())
}

#[test]
fn decimal_dollars_are_exact() {
    for (s, n) in [
        ("0.000001", 1),
        ("0.010", 10_000),
        ("3", 3_000_000),
        ("0.99", 990_000),
    ] {
        assert_eq!(micros(s), Some(n));
    }
    for bad in [
        "",
        "+2",
        "-3",
        "0",
        "1.",
        "2.0000001",
        "2e6",
        ".1",
        "18446744073709.551616",
    ] {
        assert_eq!(micros(bad), None);
    }
}

/// Commands in code blocks and inline code. A placeholder becomes a value that
/// the command accepts, and an optional part is checked with and without it.
fn documented(markdown: &str) -> Vec<String> {
    let mut found = vec![];
    let mut fenced = false;
    for line in markdown.lines() {
        if line.trim_start().starts_with("```") {
            fenced = !fenced;
        } else if fenced {
            // A command can come after a pipe and write to a file.
            let line = line.trim();
            let at = line.find("| ievolve").map_or(0, |at| at + 2);
            let line = if line.starts_with("ievolve") {
                line
            } else {
                &line[at..]
            };
            let end = line.rfind(" > ").filter(|end| !line[*end..].contains('"'));
            let line = &line[..end.unwrap_or(line.len())];
            found.extend(line.starts_with("ievolve").then_some(line));
        } else {
            let code = line.split('`').skip(1).step_by(2);
            found.extend(code.filter(|text| text.starts_with("ievolve")));
        }
    }
    found
        .into_iter()
        .filter_map(|text| text.strip_prefix("ievolve"))
        .filter(|rest| rest.is_empty() || rest.starts_with(' '))
        // An ellipsis stands for arguments that the text does not spell out.
        .filter(|rest| !rest.contains("..."))
        .flat_map(|rest| {
            let mut short = String::new();
            let mut optional = false;
            for ch in rest.chars() {
                match ch {
                    '[' => optional = true,
                    ']' => optional = false,
                    _ if !optional => short.push(ch),
                    _ => {}
                }
            }
            [short, rest.replace(['[', ']'], "")]
        })
        .map(|text| {
            let mut text = text.replace("SESSION_ID", SESSION).replace(" ID", " 1");
            // This placeholder stands for any options, or for none.
            text = text.replace(" options", "");
            for (name, value) in [
                ("<session-id>", SESSION),
                ("<positive-id>", "1"),
                ("<version>", "1"),
            ] {
                text = text.replace(name, value);
            }
            text.replace(['<', '>'], "").replace(" version", " 1")
        })
        .collect()
}

#[test]
fn completion_covers_every_command() -> Result<(), Box<dyn Error>> {
    use clap::ValueEnum;
    for shell in clap_complete::Shell::value_variants() {
        let mut script = Vec::new();
        completion(*shell, &mut script)?;
        let script = String::from_utf8(script)?;
        for command in Cli::command().get_subcommands() {
            assert!(script.contains(command.get_name()), "{shell}");
        }
    }
    Ok(())
}

#[test]
fn help_lists_each_command_once() -> Result<(), Box<dyn Error>> {
    let Err(help) = read("--help") else {
        return Err("expected help".into());
    };
    let help = help.to_string();
    let (common, advanced) = help
        .split_once("Advanced commands:")
        .ok_or("missing advanced commands")?;
    for command in Cli::command().get_subcommands() {
        let line = format!("\n  {} ", command.get_name());
        let group = ADVANCED.contains(&command.get_name());
        assert_eq!(advanced.contains(&line), group, "{line}");
        assert_eq!(common.contains(&line), !group, "{line}");
    }
    Ok(())
}

#[test]
fn documented_commands_are_valid() -> Result<(), Box<dyn Error>> {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let names = Cli::command();
    for (file, least) in [
        ("docs/cli.md", 150),
        ("docs/getting-started.md", 10),
        ("docs/assets/terminal/README.md", 1),
        ("README.md", 2),
        ("README.zh-CN.md", 2),
    ] {
        let commands = documented(&std::fs::read_to_string(root.join(file))?);
        assert!(commands.len() >= least, "{file}: {}", commands.len());
        for line in commands {
            let words = split(&line);
            let learning =
                ["queue", "pack", "eval"].map(|name| words.first() == Some(&name.into()));
            if !cfg!(feature = "learning")
                && (learning.contains(&true) || line.contains("memory candidates"))
            {
                continue;
            }
            // The text can name a command without showing how to call it.
            let mut command = Some(&names);
            for word in &words {
                command = command.and_then(|command| command.find_subcommand(word));
            }
            if command.is_some() {
                continue;
            }
            match read(line.trim()) {
                Ok(_) => {}
                Err(error) if !error.use_stderr() => {}
                Err(error) => return Err(format!("{file}: ievolve{line}\n{error}").into()),
            }
        }
    }
    Ok(())
}
