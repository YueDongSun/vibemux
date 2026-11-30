//! One command tree. The daemon lifecycle, daemon-backed control verbs and native
//! harness parsers remain their boundary owners; this module only routes to them.
use crate::{
    CliCommand,
    failure::Failure,
    mcp_commands::{self, McpOptions},
    parse_cli_arguments,
};
use std::{collections::BTreeMap, ffi::OsString, path::PathBuf};

pub const DEFAULT_WIDTH: u16 = 100;
pub const DEFAULT_HEIGHT: u16 = 28;
/// Strict bound for the daemon-free inspection and native harness commands.
const MAX_ARGUMENTS: usize = 32;
/// Hard bound for the daemon-backed control verbs, whose parsers own their own
/// grammar (repeated `--label` and similar options) and have no tighter limit.
const MAX_CONTROL_ARGUMENTS: usize = 1024;
/// The daemon lifecycle and daemon-backed control verbs routed to
/// [`parse_cli_arguments`].
const CONTROL_VERBS: [&str; 15] = [
    "harnesses",
    "switch",
    "dispatch",
    "decide",
    "decisions",
    "dsh",
    "workflow",
    "slots",
    "context",
    "session",
    "prompt",
    "tasks",
    "plugins",
    "capabilities",
    "terminal",
];

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Format {
    Auto,
    Text,
    Json,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Topic {
    Root,
    Daemon,
    Harness,
    Control,
    Workspace,
    Probe,
    Ui,
    Mcp,
}

pub enum Command {
    Help(Topic),
    Version,
    /// Daemon lifecycle plus every daemon-backed control verb.
    Control(CliCommand),
    Harness(vibemux_harness_native::cli::Command),
    Probe {
        report_path: Option<PathBuf>,
    },
    /// Claude Desktop MCP registration; local configuration only.
    Mcp(McpOptions),
    Workspace {
        project_root: Option<PathBuf>,
    },
    Status {
        project_root: Option<PathBuf>,
    },
    Ui {
        project_root: Option<PathBuf>,
        report_path: Option<PathBuf>,
        once: bool,
        width: u16,
        height: u16,
    },
}

pub struct Invocation {
    pub format: Format,
    pub command: Command,
}

pub fn parse(arguments: impl IntoIterator<Item = OsString>) -> Result<Invocation, Failure> {
    let arguments = arguments
        .into_iter()
        .take(MAX_CONTROL_ARGUMENTS + 1)
        .collect::<Vec<_>>();
    if arguments.len() > MAX_CONTROL_ARGUMENTS {
        return Err(usage());
    }
    let mut format = Format::Auto;
    let mut start = 0;
    if arguments
        .first()
        .is_some_and(|argument| argument == "--json")
    {
        format = Format::Json;
        start = 1;
    } else if arguments
        .first()
        .is_some_and(|argument| argument == "--format")
    {
        format = match arguments.get(1).and_then(|value| value.to_str()) {
            Some("auto") => Format::Auto,
            Some("text") => Format::Text,
            Some("json") => Format::Json,
            _ => return Err(usage()),
        };
        start = 2;
    }
    let arguments = &arguments[start..];
    let first = arguments.first().and_then(|argument| argument.to_str());
    if !first.is_some_and(is_control_verb)
        && (arguments.len() > MAX_ARGUMENTS
            || arguments.iter().any(|argument| argument.len() > 8192))
    {
        return Err(usage());
    }
    let command = match first {
        None => Command::Help(Topic::Root),
        Some("--version") if arguments.len() == 1 => Command::Version,
        Some("--help" | "-h") if arguments.len() == 1 => Command::Help(Topic::Root),
        Some("help") if arguments.len() <= 2 => {
            Command::Help(topic(arguments.get(1).and_then(|value| value.to_str()))?)
        }
        Some(
            "daemon" | "harness" | "workspace" | "probe" | "ui" | "mcp" | "harnesses" | "switch"
            | "dispatch" | "decide" | "decisions" | "dsh" | "workflow" | "slots" | "context"
            | "session" | "prompt" | "tasks" | "plugins" | "capabilities" | "terminal",
        ) if arguments.len() == 2 && matches!(arguments[1].to_str(), Some("--help" | "-h")) => {
            Command::Help(topic(first)?)
        }
        Some("daemon") if arguments.len() == 1 => Command::Help(Topic::Daemon),
        Some("daemon") => Command::Control(
            parse_cli_arguments(arguments.iter().cloned())
                .map_err(|source| Failure::with_source("cli_invalid_arguments", source))?,
        ),
        Some(verb) if is_control_verb(verb) => Command::Control(
            parse_cli_arguments(arguments.iter().cloned())
                .map_err(|source| Failure::with_source("cli_invalid_arguments", source))?,
        ),
        Some("harness") => {
            match vibemux_harness_native::cli::parse_arguments(arguments[1..].iter().cloned())
                .map_err(|source| Failure::with_source("cli_invalid_arguments", source))?
            {
                vibemux_harness_native::cli::Command::Help => Command::Help(Topic::Harness),
                vibemux_harness_native::cli::Command::Version => Command::Version,
                command => Command::Harness(command),
            }
        }
        Some("workspace") if arguments.len() == 1 => Command::Help(Topic::Workspace),
        Some("workspace")
            if arguments
                .get(1)
                .is_some_and(|argument| argument == "status") =>
        {
            let options = options(&arguments[2..], &["--project-root"], false)?;
            Command::Workspace {
                project_root: options.get("--project-root").map(PathBuf::from),
            }
        }
        Some("status") => {
            let options = options(&arguments[1..], &["--project-root"], false)?;
            Command::Status {
                project_root: options.get("--project-root").map(PathBuf::from),
            }
        }
        Some("mcp") => Command::Mcp(
            mcp_commands::parse_arguments(&arguments[1..])
                .map_err(|error| Failure::new(error.code()))?,
        ),
        Some("probe") => {
            let options = options(&arguments[1..], &["--report"], false)?;
            Command::Probe {
                report_path: options.get("--report").map(PathBuf::from),
            }
        }
        Some("ui") => {
            let options = options(
                &arguments[1..],
                &["--report", "--project-root", "--width", "--height"],
                true,
            )?;
            let once = options.contains_key("--once");
            if !once
                && (format == Format::Json
                    || options.contains_key("--width")
                    || options.contains_key("--height"))
            {
                return Err(usage());
            }
            let width = dimension(options.get("--width"), DEFAULT_WIDTH, 40..=240)?;
            let height = dimension(options.get("--height"), DEFAULT_HEIGHT, 12..=80)?;
            Command::Ui {
                project_root: options.get("--project-root").map(PathBuf::from),
                report_path: options.get("--report").map(PathBuf::from),
                once,
                width,
                height,
            }
        }
        _ => return Err(usage()),
    };
    Ok(Invocation { format, command })
}

fn options(
    arguments: &[OsString],
    allowed: &[&str],
    allow_once: bool,
) -> Result<BTreeMap<String, OsString>, Failure> {
    let mut options = BTreeMap::new();
    let mut index = 0;
    while index < arguments.len() {
        let name = arguments[index].to_str().ok_or_else(usage)?;
        if options.contains_key(name) {
            return Err(usage());
        }
        if allow_once && name == "--once" {
            options.insert(name.to_string(), OsString::new());
            index += 1;
            continue;
        }
        if !allowed.contains(&name) {
            return Err(usage());
        }
        let value = arguments
            .get(index + 1)
            .filter(|value| !value.is_empty())
            .ok_or_else(usage)?;
        options.insert(name.to_string(), value.clone());
        index += 2;
    }
    Ok(options)
}

fn dimension(
    value: Option<&OsString>,
    default: u16,
    bounds: std::ops::RangeInclusive<u16>,
) -> Result<u16, Failure> {
    let value = match value {
        Some(value) => value
            .to_str()
            .and_then(|value| value.parse().ok())
            .ok_or_else(usage)?,
        None => default,
    };
    if !bounds.contains(&value) {
        return Err(usage());
    }
    Ok(value)
}

fn is_control_verb(verb: &str) -> bool {
    CONTROL_VERBS.contains(&verb)
}

fn topic(value: Option<&str>) -> Result<Topic, Failure> {
    match value {
        None => Ok(Topic::Root),
        Some("daemon") => Ok(Topic::Daemon),
        Some("harness") => Ok(Topic::Harness),
        Some(verb) if is_control_verb(verb) => Ok(Topic::Control),
        Some("workspace" | "status") => Ok(Topic::Workspace),
        Some("probe") => Ok(Topic::Probe),
        Some("ui") => Ok(Topic::Ui),
        Some("mcp") => Ok(Topic::Mcp),
        _ => Err(usage()),
    }
}
fn usage() -> Failure {
    Failure::new("cli_invalid_arguments")
}

const MCP_HELP: &str = "Claude Desktop MCP registration (local only)\n\n  vibemuxctl mcp install [--project-root <path>] [--client claude-desktop] [--binary <path>] [--config <path>]\n  vibemuxctl mcp status  [--project-root <path>] [--client claude-desktop] [--binary <path>] [--config <path>]\n  vibemuxctl mcp doctor  [--project-root <path>] [--client claude-desktop] [--binary <path>] [--config <path>] [--bundle <dir>]\n\nMerges mcpServers.vibemux into the client configuration. install backs up an\nunmodified file to a timestamped .bak and writes atomically; status and doctor\nnever write. doctor --bundle writes a redacted JSON report.\nNo daemon, MCP host, or model request is started.\n";

const CONTROL_HELP: &str = "Usage:\n  vibemuxctl daemon start [--project-root <path>] [--daemon-executable <path>]\n  vibemuxctl daemon health [--project-root <path>]\n  vibemuxctl daemon stop [--project-root <path>] [--expected-process-id <pid>]\n  vibemuxctl daemon inspect [--project-root <path>]\n  vibemuxctl daemon recover --confirmation <sha256> [--project-root <path>]\n  vibemuxctl harnesses [--cached] [--project-root <path>]\n  vibemuxctl switch <harness> [--project-root <path>]
  vibemuxctl dispatch catalog [--project-root <path>]
  vibemuxctl dispatch probe <harness> [--project-root <path>]
  vibemuxctl dispatch submit <harness> --prompt-file <path|-> [--request-id <uuid>] [--project-root <path>]
  vibemuxctl dispatch submit --decision <decision_id> --prompt-file <path|-> [--request-id <uuid>] [--project-root <path>]
  vibemuxctl dispatch status <request_id> [--project-root <path>]
  vibemuxctl dispatch output <request_id> [--after-sequence <n>] [--project-root <path>]
  vibemuxctl dispatch cancel <request_id> [--project-root <path>]
  vibemuxctl dispatch provision [--no-execution] [--project-root <path>]
  vibemuxctl dispatch provision --write --yes [--no-execution] [--force] [--project-root <path>]
  vibemuxctl decide route --prompt-file <path|-> [--label <label>]... [--allow-external] [--project-root <path>]
  vibemuxctl decisions list [--after-sequence <n>] [--limit <n>] [--project-root <path>]
  vibemuxctl decisions show <decision_id> [--project-root <path>]
  vibemuxctl workflow prepare --request-file <path> --policy-file <path> [--project-root <path>]
  vibemuxctl workflow intake|followup --request-file <path> [--project-root <path>]
  vibemuxctl workflow submit --request-file <path> [--project-root <path>]
  vibemuxctl workflow operation <event_id> [--project-root <path>]
  vibemuxctl workflow list [--after <workflow_id>] [--limit <1..32>] [--project-root <path>]
  vibemuxctl workflow readiness [--project-root <path>]
  vibemuxctl workflow qualify --slot <slot_id> --event-id <uuid> [--project-root <path>]
  vibemuxctl workflow reports <workflow_id> [--after-sequence <n>] [--include-content] [--project-root <path>]
  vibemuxctl workflow start --contract <sha256> --request-id <uuid> [--project-root <path>]
  vibemuxctl workflow status|pause|cancel|purge <workflow_id> [--project-root <path>]
  vibemuxctl workflow export <workflow_id> --out <new-or-empty-dir> [--project-root <path>]
  vibemuxctl slots list [--project-root <path>]
  vibemuxctl context share --bundle <bundle_id> --to <session_id> [--project-root <path>]
  vibemuxctl session inspect <session_id> [--prompts] [--project-root <path>]
  vibemuxctl session attach <session_id> [--project-root <path>]
  vibemuxctl prompt evaluate --candidate <candidate_id> --suite <suite_id> [--project-root <path>]
  vibemuxctl prompt versions|rollback [--project-root <path>]
  vibemuxctl workflow planning_profiles [--project-root <path>]
  vibemuxctl workflow plan_request --request-file <path|-> [--project-root <path>]
  vibemuxctl workflow planning_observation --query-file <path|-> [--project-root <path>]
  vibemuxctl dsh open [--session-id <id>] [--project-root <path>]
  vibemuxctl dsh prompt --prompt-file <path|-> [--project-root <path>]
  vibemuxctl dsh poll [--after-sequence <n>] [--project-root <path>]
  vibemuxctl dsh status|cancel|close [--project-root <path>]
  vibemuxctl tasks list [--after <task_id>] [--limit <limit>] [--project-root <path>]
  vibemuxctl tasks show <task_id> [--project-root <path>]
  vibemuxctl tasks events <task_id> [--after-sequence <n>] [--limit <limit>] [--project-root <path>]
  vibemuxctl plugins status [--project-root <path>]
  vibemuxctl capabilities [--project-root <path>]
  vibemuxctl terminal inspect <task_id> <run_id> [--plugin-id <id>] [--project-root <path>]
  vibemuxctl terminal link <task_id> <run_id> --instance-id <id> --pane-id <pane_id> [--plugin-id <id>] [--project-root <path>]
  vibemuxctl terminal focus|unlink <binding_id> [--project-root <path>]
";

pub fn help(topic: Topic) -> String {
    match topic {
        Topic::Harness => vibemux_harness_native::cli::help("vibemuxctl harness"),
        Topic::Daemon => "Daemon lifecycle (explicit operations)\n\n  vibemuxctl daemon start [--project-root <path>] [--daemon-executable <path>]\n  vibemuxctl daemon health [--project-root <path>]\n  vibemuxctl daemon stop [--project-root <path>] [--expected-process-id <pid>]\n  vibemuxctl daemon inspect [--project-root <path>]\n  vibemuxctl daemon recover --confirmation <sha256> [--project-root <path>]\n\nNo daemon starts automatically. Recovery remains confirmation-gated.\n".to_string(),
        Topic::Workspace => "Workspace inventory (read-only)\n\n  vibemuxctl workspace status [--project-root <path>]\n  vibemuxctl status [--project-root <path>]\n\nShows local branches, worktrees, and cached-ref ancestry; no fetch, merge, or cleanup.\nGlobal output flags go before the command: --format text|json|auto.\n".to_string(),
        Topic::Probe => "Diagnostic metadata\n\n  vibemuxctl probe [--report <saved_report.json>]\n\nSaved reports are bounded, validated and redacted. Without --report, fixed local\nread-only probes run. Authentication and inference are separate, untested claims.\n".to_string(),
        Topic::Mcp => MCP_HELP.to_string(),
        Topic::Ui => "Read-only console (ADR 042)\n\n  vibemuxctl ui [--report <saved_report.json>] [--project-root <path>]\n  vibemuxctl --format text ui --once [--report <file>] [--width <40..240>] [--height <12..80>]\n\n1-7: views (Overview, Harnesses, Workspace, Tasks, Daemon, Sessions, Decisions)\nTab: next view, or next pane | L: layouts (single, split, grid) | z: zoom\nj/k/arrows: selection | Enter: open task or details | /: filter | r: refresh\nt: theme | ?: help | q/Esc: quit\nThe live console polls the running daemon's content-free state every 5 s;\n--once renders the probe and workspace views only.\nNo native TUI attach, daemon start, or model request is performed.\n".to_string(),
        Topic::Control => CONTROL_HELP.to_string(),
        Topic::Root => format!("VibeMux {}

Usage: vibemuxctl [--format auto|text|json] <command>

Inspect (no daemon)
  status              Workspace and existing daemon health
  workspace status    Local branch/worktree inventory (cached refs)
  probe               Fixed read-only probes or a saved report
  ui                  Navigable read-only dashboard (--once for snapshots)

Operate explicitly (daemon)
  daemon              start | health | stop | inspect | recover
  harnesses, switch   Harness registry and project default
  dispatch            Daemon-owned harness dispatch (ADR 029)
  decide, decisions   Advisory harness routing (ADR 034)
  workflow, slots, context, session, prompt
                      Dual-track workflows (ADR 031)
  dsh                 DSH sessions (ADR 032)
  tasks               Read-only Task/Run list and detail
  plugins             Read-only plugin registry status
  capabilities        Read-only daemon capability catalog
  terminal            Observation-only pane inspect | link | focus | unlink
  help control        Full syntax for the daemon-backed verbs

Integrate (local, no daemon)
  mcp                 Register the read-only MCP host with Claude Desktop

Native harness (standalone, no daemon)
  harness             catalog | replay | probe | dispatch

Output
  auto                Text in a terminal, JSON when redirected
  --json              Shorthand for --format json (before command)
  help <command>      Detailed command help
  --version           Package version

Help and version are always text. Native harness execution remains opt-in.
Python reference CLI and standalone Rust binaries remain available.
", env!("CARGO_PKG_VERSION")),
    }
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use super::*;

    #[test]
    fn ui_help_names_the_console_keys_and_its_limits() {
        let text = help(Topic::Ui);
        for key in [
            "1-7: views",
            "L: layouts",
            "z: zoom",
            "/: filter",
            "r: refresh",
            "t: theme",
            "Tab:",
            "q/Esc: quit",
        ] {
            assert!(text.contains(key), "{key}: {text}");
        }
        assert!(text.contains("No native TUI attach, daemon start, or model request"));
    }

    #[test]
    fn grouped_commands_preserve_literal_paths_and_format_is_explicit() {
        let invocation = parse(
            [
                "--format",
                "text",
                "workspace",
                "status",
                "--project-root",
                "literal ; & path",
            ]
            .map(OsString::from),
        )
        .unwrap();
        assert_eq!(invocation.format, Format::Text);
        assert!(
            matches!(invocation.command, Command::Workspace { project_root: Some(path) } if path.as_path() == Path::new("literal ; & path"))
        );
        let invocation =
            parse(["harness", "catalog", "--config", "--format"].map(OsString::from)).unwrap();
        assert!(
            matches!(invocation.command, Command::Harness(vibemux_harness_native::cli::Command::Catalog { config_path }) if config_path.as_path() == Path::new("--format"))
        );
    }
    #[test]
    fn flags_and_noninteractive_ui_are_validated_without_io() {
        for args in [
            vec!["workspace", "clean"],
            vec!["ui", "--width", "80"],
            vec!["ui", "--once", "--once"],
            vec!["ui", "--once", "--width", "9999"],
            vec!["--format", "other", "probe"],
            vec!["--json", "ui"],
        ] {
            assert!(parse(args.into_iter().map(OsString::from)).is_err());
        }
    }

    #[test]
    fn mcp_verbs_route_to_the_local_mcp_parser() {
        let invocation = parse(
            [
                "mcp",
                "install",
                "--project-root",
                "proj",
                "--binary",
                "bin/vibemux_mcp",
                "--config",
                "client.json",
            ]
            .map(OsString::from),
        )
        .unwrap();
        assert!(matches!(
            invocation.command,
            Command::Mcp(options)
                if options.verb == mcp_commands::McpVerb::Install
                    && options.project_root.as_deref() == Some(Path::new("proj"))
                    && options.binary.as_deref() == Some(Path::new("bin/vibemux_mcp"))
                    && options.config.as_deref() == Some(Path::new("client.json"))
        ));
        assert!(matches!(
            parse(["mcp", "doctor", "--bundle", "out"].map(OsString::from))
                .unwrap()
                .command,
            Command::Mcp(options)
                if options.verb == mcp_commands::McpVerb::Doctor
                    && options.bundle.as_deref() == Some(Path::new("out"))
        ));
        assert!(matches!(
            parse(["mcp", "--help"].map(OsString::from))
                .unwrap()
                .command,
            Command::Help(Topic::Mcp)
        ));
        assert!(matches!(
            parse(["help", "mcp"].map(OsString::from)).unwrap().command,
            Command::Help(Topic::Mcp)
        ));
        for arguments in [
            vec!["mcp"],
            vec!["mcp", "install", "--client", "other"],
            vec!["mcp", "install", "--bundle", "out"],
            vec!["mcp", "status", "--unknown", "value"],
        ] {
            assert!(parse(arguments.into_iter().map(OsString::from)).is_err());
        }
    }

    #[test]
    fn the_observation_verbs_route_to_the_control_parser_and_the_control_help() {
        let binding = "11111111-1111-4111-8111-111111111111";
        for verb in ["tasks", "plugins", "capabilities", "terminal"] {
            let invocation = parse([verb, "--help"].map(OsString::from)).unwrap();
            assert!(matches!(invocation.command, Command::Help(Topic::Control)));
            assert!(help(Topic::Control).contains(&format!("vibemuxctl {verb} ")));
        }
        for arguments in [
            vec!["tasks", "list"],
            vec!["plugins", "status"],
            vec!["capabilities"],
            vec!["terminal", "focus", binding],
        ] {
            let invocation = parse(arguments.into_iter().map(OsString::from)).unwrap();
            assert!(matches!(invocation.command, Command::Control(_)));
        }
        for arguments in [
            vec!["tasks"],
            vec!["tasks", "create"],
            vec!["plugins", "restart"],
            vec!["capabilities", "extra"],
            vec!["terminal", "send", binding],
        ] {
            let error = parse(arguments.into_iter().map(OsString::from)).err();
            assert_eq!(
                error.map(|failure| failure.code().to_string()),
                Some("cli_invalid_arguments".to_string())
            );
        }
    }

    /// The documented value for a `<placeholder>` in a command line.
    fn placeholder_value(name: &str) -> &'static str {
        match name {
            "sha256" | "confirmation_from_inspect" => {
                "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef"
            }
            "new_dir" => "export_dir",
            "path" => "input_path",
            "path|-" => "-",
            "n" => "0",
            "limit" => "5",
            "pane_id" => "7",
            "uuid" | "id" | "request_id" | "decision_id" | "workflow_id" | "bundle_id"
            | "session_id" | "candidate_id" | "suite_id" | "task_id" | "run_id" | "binding_id" => {
                "11111111-1111-4111-8111-111111111111"
            }
            other => panic!("undocumented placeholder <{other}>"),
        }
    }

    /// One documented argument: a `<placeholder>` gets a valid value and
    /// anything else is literal.
    fn documented_argument(token: &str) -> String {
        match token
            .strip_prefix('<')
            .and_then(|name| name.strip_suffix('>'))
        {
            Some(name) => placeholder_value(name).to_string(),
            None => token.to_string(),
        }
    }

    /// Every argument list one documented command line stands for: a
    /// `status|pause` token is each alternative, an optional group such as
    /// `[--prompts]` or `[--after-sequence <n>]` is present or absent, and a
    /// `<placeholder>`, even one such as `<path|->`, is one argument.
    fn documented_argument_lists(command_line: &str) -> Vec<Vec<String>> {
        let mut lists = vec![Vec::new()];
        let mut tokens = command_line
            .split_whitespace()
            .map(|token| token.trim_matches('\''));
        while let Some(token) = tokens.next() {
            let alternatives: Vec<Vec<&str>> = if let Some(first) = token.strip_prefix('[') {
                let mut group = vec![first];
                while !group.last().is_some_and(|last| last.ends_with(']')) {
                    group.push(tokens.next().expect("closed optional group"));
                }
                if let Some(last) = group.last_mut() {
                    *last = last.trim_end_matches(']');
                }
                vec![group, Vec::new()]
            } else if token.starts_with('<') {
                vec![vec![token]]
            } else {
                token
                    .split('|')
                    .map(|alternative| vec![alternative])
                    .collect()
            };
            lists = lists
                .into_iter()
                .flat_map(|list| {
                    alternatives.iter().map(move |alternative| {
                        let mut list = list.clone();
                        list.extend(alternative.iter().copied().map(documented_argument));
                        list
                    })
                })
                .collect();
        }
        lists
    }

    /// AGENTS.md requires documented commands to match the current CLI.
    /// Every `vibemuxctl.exe` invocation and every line that starts with a
    /// `vibemuxctl` synopsis in these documents must parse. Parsing is pure,
    /// so nothing runs and no path is opened.
    #[test]
    fn every_documented_command_line_parses() {
        let documents = [
            ("CLAUDE.md", include_str!("../../../CLAUDE.md")),
            ("README.md", include_str!("../../../README.md")),
            (
                "unified_cli_guide.md",
                include_str!("../../../docs/guides/unified_cli_guide.md"),
            ),
            (
                "branch_workflow.md",
                include_str!("../../../docs/workflow/branch_workflow.md"),
            ),
            (
                "dsh_session_protocol.md",
                include_str!("../../../docs/dsh_session_protocol.md"),
            ),
        ];
        for (document, text) in documents {
            let mut command_lines = 0;
            for line in text.lines() {
                let Some(rest) = line
                    .split_once("vibemuxctl.exe ")
                    .map(|(_, rest)| rest)
                    .or_else(|| line.trim_start().strip_prefix("vibemuxctl "))
                else {
                    continue;
                };
                let command_line = rest.split(['#', '`']).next().unwrap_or_default();
                command_lines += 1;
                for arguments in documented_argument_lists(command_line) {
                    assert!(
                        parse(arguments.iter().map(OsString::from)).is_ok(),
                        "{document}: {arguments:?}"
                    );
                }
            }
            assert!(command_lines > 0, "{document}");
        }
    }
}
