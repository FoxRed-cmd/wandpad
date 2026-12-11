//! `wandpad setup`: grant this user access to `/dev/uinput` in one command.
//!
//! The Host never runs a root daemon. Setup is a one-time, explicit operation
//! that uses `pkexec` to create a dedicated `uinput` group, install a udev
//! rule, load the module and add the invoking user. Every step is checked
//! first, so re-running setup is safe. `--dry-run` prints the privileged
//! commands without running them. `--remove` reverses exactly what setup
//! recorded in `/var/lib/wandpad/setup-state.json`; the package hooks run it
//! before the binary is removed.

use std::fmt;
use std::fs;
use std::io::Write;
use std::path::Path;
use std::process::{Command, ExitCode, Stdio};

use serde::{Deserialize, Serialize};

use crate::config::{Config, DEFAULT_PORT};

/// The dedicated group. Never the `input` group, which also grants read
/// access to every keyboard.
pub const GROUP: &str = "uinput";

/// The udev rule installed by setup.
pub const RULE_PATH: &str = "/etc/udev/rules.d/60-wandpad-uinput.rules";

/// The rule body. `static_node` makes udev create the node at boot even
/// before the module is loaded; `TAG+="uaccess"` is deliberately not used so
/// the access is explicit through group membership.
pub const RULE: &str = "# Written by `wandpad setup`; safe to re-run.\n\
KERNEL==\"uinput\", SUBSYSTEM==\"misc\", MODE=\"0660\", GROUP=\"uinput\", OPTIONS+=\"static_node=uinput\"\n";

/// The directory that holds the setup record.
pub const STATE_DIR: &str = "/var/lib/wandpad";

/// The record of what `wandpad setup` created. `--remove` reverses this
/// instead of touching every member of a possibly shared `uinput` group.
pub const STATE_PATH: &str = "/var/lib/wandpad/setup-state.json";

/// What setup created on this machine.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct SetupState {
    pub group: String,
    pub rule_path: String,
    /// True only when this setup created the group; a group that already
    /// existed may belong to another tool and is never deleted.
    pub created_group: bool,
    /// The users setup added. Removal touches only these accounts.
    pub added_users: Vec<String>,
}

impl Default for SetupState {
    fn default() -> Self {
        Self {
            group: GROUP.to_owned(),
            rule_path: RULE_PATH.to_owned(),
            created_group: false,
            added_users: Vec::new(),
        }
    }
}

impl SetupState {
    /// Read the state file. A missing file is `Ok(None)`; malformed JSON is an
    /// error so the caller can fall back to the conservative legacy path.
    pub fn load(path: &Path) -> Result<Option<Self>, String> {
        match fs::read_to_string(path) {
            Ok(text) => Self::from_json(&text).map(Some),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(error) => Err(format!("could not read {}: {error}", path.display())),
        }
    }

    pub fn from_json(text: &str) -> Result<Self, String> {
        serde_json::from_str(text).map_err(|error| format!("invalid setup state: {error}"))
    }

    pub fn to_json(&self) -> String {
        let mut text = serde_json::to_string_pretty(self).expect("setup state serializes");
        text.push('\n');
        text
    }

    /// Fold one successful setup run into the record: the group is recorded
    /// as created only if it was absent, and only the invoking user is added.
    pub fn record(&mut self, user: &str, group_existed: bool, user_in_group: bool) {
        self.group = GROUP.to_owned();
        self.rule_path = RULE_PATH.to_owned();
        if !group_existed {
            self.created_group = true;
        }
        if !user_in_group && !self.added_users.iter().any(|name| name == user) {
            self.added_users.push(user.to_owned());
        }
    }
}

/// One privileged command, optionally with stdin (used to write the rule).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ElevatedCommand {
    pub program: String,
    pub args: Vec<String>,
    pub stdin: Option<String>,
}

impl ElevatedCommand {
    fn new(program: &str, args: &[&str]) -> Self {
        Self {
            program: program.to_owned(),
            args: args.iter().map(|arg| (*arg).to_owned()).collect(),
            stdin: None,
        }
    }

    fn with_stdin(mut self, input: &str) -> Self {
        self.stdin = Some(input.to_owned());
        self
    }

    /// The command as shown to the user in dry-run and error output.
    ///
    /// Arguments are quoted the same way the generated script quotes them, so
    /// a copy-pasted line means exactly what the plan executes.
    pub fn display(&self) -> String {
        let mut line = format!("pkexec {}", command_line(self));
        if let Some(input) = &self.stdin {
            line.push_str(&format!(" <<< {}", shell_quote(input)));
        }
        line
    }
}

/// Quote one argument for a POSIX shell.
///
/// Single quotes make every byte literal; an embedded quote is closed,
/// escaped and reopened. Nothing from the environment is interpolated into a
/// generated script except through this function.
fn shell_quote(value: &str) -> String {
    format!("'{}'", value.replace('\'', "'\\''"))
}

fn command_line(command: &ElevatedCommand) -> String {
    std::iter::once(command.program.as_str())
        .chain(command.args.iter().map(String::as_str))
        .map(shell_quote)
        .collect::<Vec<_>>()
        .join(" ")
}

/// Combine commands into one `sh -c` script so the desktop prompts once.
///
/// Each step prints a marker to stderr before it runs; the runner uses the
/// last marker to attribute a failure to the right plan step. `set -e` keeps
/// the plan's first-failure-stop behaviour.
fn batch_script(commands: &[ElevatedCommand]) -> String {
    let mut script = String::from("set -e\n");
    for (index, command) in commands.iter().enumerate() {
        script.push_str(&format!("echo __wandpad_step_{}__ >&2\n", index + 1));
        if let Some(input) = &command.stdin {
            script.push_str(&format!(
                "printf '%s' {} | {}\n",
                shell_quote(input),
                command_line(command)
            ));
        } else {
            script.push_str(&command_line(command));
            script.push('\n');
        }
    }
    script
}

/// A non-privileged condition that makes a step unnecessary.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Check {
    /// Always run; the operation itself is idempotent.
    Always,
    GroupExists {
        group: String,
    },
    FileContent {
        path: String,
        content: String,
    },
    UserInGroup {
        user: String,
        group: String,
    },
}

/// One planned setup step.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Step {
    pub title: String,
    pub check: Check,
    pub command: ElevatedCommand,
}

/// The non-privileged facts the plan depends on, read once before planning.
#[derive(Debug, Clone, Default)]
pub struct Facts {
    pub group_exists: bool,
    pub user_in_group: bool,
    pub prior: Option<SetupState>,
}

/// Build the idempotent setup plan for `user`.
pub fn plan(user: &str, facts: &Facts) -> Vec<Step> {
    let mut state = facts.prior.clone().unwrap_or_default();
    state.record(user, facts.group_exists, facts.user_in_group);
    let state_json = state.to_json();

    vec![
        Step {
            title: "Load the uinput kernel module".to_owned(),
            check: Check::Always,
            command: ElevatedCommand::new("modprobe", &["uinput"]),
        },
        Step {
            title: format!("Create the dedicated `{GROUP}` group"),
            check: Check::GroupExists {
                group: GROUP.to_owned(),
            },
            command: ElevatedCommand::new("groupadd", &["--system", GROUP]),
        },
        Step {
            title: format!("Install the udev rule at {RULE_PATH}"),
            check: Check::FileContent {
                path: RULE_PATH.to_owned(),
                content: RULE.to_owned(),
            },
            command: ElevatedCommand::new("tee", &[RULE_PATH]).with_stdin(RULE),
        },
        Step {
            title: "Reload the udev rules".to_owned(),
            check: Check::Always,
            command: ElevatedCommand::new("udevadm", &["control", "--reload-rules"]),
        },
        Step {
            title: "Apply the rule to /dev/uinput".to_owned(),
            check: Check::Always,
            command: ElevatedCommand::new("udevadm", &["trigger", "--name-match=uinput"]),
        },
        Step {
            title: "Set the /dev/uinput group and mode now".to_owned(),
            check: Check::Always,
            command: ElevatedCommand::new(
                "sh",
                &["-c", "chgrp uinput /dev/uinput && chmod 0660 /dev/uinput"],
            ),
        },
        Step {
            title: format!("Add {user} to the `{GROUP}` group"),
            check: Check::UserInGroup {
                user: user.to_owned(),
                group: GROUP.to_owned(),
            },
            command: ElevatedCommand::new("usermod", &["-aG", GROUP, user]),
        },
        Step {
            title: format!("Record what setup created in {STATE_DIR}"),
            check: Check::Always,
            command: ElevatedCommand::new(
                "install",
                &["-d", "-m", "0755", "-o", "0", "-g", "0", STATE_DIR],
            ),
        },
        Step {
            title: "Write the setup state file".to_owned(),
            check: Check::Always,
            // Remove first so a pre-existing symlink is replaced, not followed.
            command: ElevatedCommand::new(
                "sh",
                &[
                    "-c",
                    &format!("rm -f {STATE_PATH}; umask 022; exec tee {STATE_PATH}"),
                ],
            )
            .with_stdin(&state_json),
        },
    ]
}

/// Read-only checks used to skip completed steps and to plan a removal.
pub trait Probe {
    fn group_exists(&self, group: &str) -> bool;
    fn file_matches(&self, path: &str, content: &str) -> bool;
    fn file_exists(&self, path: &str) -> bool;
    fn user_in_group(&self, user: &str, group: &str) -> bool;
    /// Supplementary and primary-group members.
    fn group_members(&self, group: &str) -> Vec<String>;
}

/// Run privileged commands through `pkexec`.
pub trait CommandRunner {
    fn run(&self, command: &ElevatedCommand) -> Result<(), String>;

    /// Run a group of commands, returning the index of the first failure.
    ///
    /// The default keeps per-command reporting for test runners; the real
    /// runner overrides it with one `pkexec` invocation and one prompt.
    fn run_batch(&self, commands: &[ElevatedCommand]) -> Result<(), (usize, String)> {
        for (index, command) in commands.iter().enumerate() {
            self.run(command).map_err(|reason| (index, reason))?;
        }
        Ok(())
    }
}

/// Checks against the real system.
#[derive(Debug, Default)]
pub struct SystemProbe;

fn command_succeeds(program: &str, args: &[&str]) -> bool {
    Command::new(program)
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .is_ok_and(|status| status.success())
}

impl Probe for SystemProbe {
    fn group_exists(&self, group: &str) -> bool {
        command_succeeds("getent", &["group", group])
    }

    fn file_matches(&self, path: &str, content: &str) -> bool {
        fs::read_to_string(path).is_ok_and(|current| current == content)
    }

    fn file_exists(&self, path: &str) -> bool {
        Path::new(path).exists()
    }

    fn group_members(&self, group: &str) -> Vec<String> {
        let Ok(output) = Command::new("getent")
            .args(["group", group])
            .stdin(Stdio::null())
            .output()
        else {
            return Vec::new();
        };
        if !output.status.success() {
            return Vec::new();
        }
        let entry = String::from_utf8_lossy(&output.stdout);
        let fields: Vec<&str> = entry.trim_end().split(':').collect();
        if fields.len() < 4 {
            return Vec::new();
        }
        let gid = fields[2];
        let mut members: Vec<String> = fields[3]
            .split(',')
            .filter(|name| !name.is_empty())
            .map(str::to_owned)
            .collect();
        // A user whose primary group is `group` does not appear in getent
        // group's member list, but `groupdel` would still refuse.
        if let Ok(passwd) = Command::new("getent")
            .arg("passwd")
            .stdin(Stdio::null())
            .output()
        {
            for line in String::from_utf8_lossy(&passwd.stdout).lines() {
                let fields: Vec<&str> = line.split(':').collect();
                if fields.len() >= 4
                    && fields[3] == gid
                    && !members.iter().any(|name| name == fields[0])
                {
                    members.push(fields[0].to_owned());
                }
            }
        }
        members
    }

    fn user_in_group(&self, user: &str, group: &str) -> bool {
        Command::new("id")
            .args(["-nG", user])
            .stdin(Stdio::null())
            .output()
            .is_ok_and(|output| {
                output.status.success()
                    && String::from_utf8_lossy(&output.stdout)
                        .split_whitespace()
                        .any(|name| name == group)
            })
    }
}

/// Spawn one command, optionally through `pkexec`, and capture its output.
fn invoke_command(
    command: &ElevatedCommand,
    elevate: bool,
) -> Result<std::process::Output, String> {
    let mut process = if elevate {
        let mut process = Command::new("pkexec");
        process.arg(&command.program);
        process
    } else {
        Command::new(&command.program)
    };
    let mut child = process
        .args(&command.args)
        .stdin(if command.stdin.is_some() {
            Stdio::piped()
        } else {
            Stdio::null()
        })
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|error| format!("could not start {}: {error}", command.program))?;

    if let Some(input) = &command.stdin {
        let mut stdin = child.stdin.take().expect("piped stdin");
        stdin
            .write_all(input.as_bytes())
            .and_then(|()| stdin.flush())
            .map_err(|error| format!("could not write to {} stdin: {error}", command.program))?;
    }

    child
        .wait_with_output()
        .map_err(|error| format!("could not wait for {}: {error}", command.program))
}

/// The real runner: every command goes through the desktop's `pkexec` prompt.
#[derive(Debug, Default)]
pub struct SystemRunner;

impl SystemRunner {
    fn invoke(&self, command: &ElevatedCommand) -> Result<std::process::Output, String> {
        invoke_command(command, true)
    }
}

/// Runs privileged commands directly. Used by `--remove` when setup is
/// already running as root, including from the package manager's pre-remove
/// hook, where no desktop polkit agent exists.
#[derive(Debug, Default)]
pub struct DirectRunner;

impl CommandRunner for DirectRunner {
    fn run(&self, command: &ElevatedCommand) -> Result<(), String> {
        let output = invoke_command(command, false)?;
        if output.status.success() {
            return Ok(());
        }
        Err(failure_detail(
            output.status,
            &String::from_utf8_lossy(&output.stderr),
        ))
    }
}

fn failure_detail(status: std::process::ExitStatus, stderr: &str) -> String {
    let detail = stderr.trim();
    if detail.is_empty() {
        format!("pkexec exited with {status}")
    } else {
        format!("{status}: {detail}")
    }
}

/// The last step marker in a batch script's stderr, 1-based.
fn last_step_marker(stderr: &str) -> Option<usize> {
    stderr
        .lines()
        .filter_map(|line| {
            line.strip_prefix("__wandpad_step_")?
                .strip_suffix("__")?
                .parse()
                .ok()
        })
        .next_back()
}

fn without_step_markers(stderr: &str) -> String {
    stderr
        .lines()
        .filter(|line| !line.starts_with("__wandpad_step_"))
        .collect::<Vec<_>>()
        .join("\n")
        .trim()
        .to_owned()
}

impl CommandRunner for SystemRunner {
    fn run(&self, command: &ElevatedCommand) -> Result<(), String> {
        let output = self.invoke(command)?;
        if output.status.success() {
            return Ok(());
        }
        Err(failure_detail(
            output.status,
            &String::from_utf8_lossy(&output.stderr),
        ))
    }

    fn run_batch(&self, commands: &[ElevatedCommand]) -> Result<(), (usize, String)> {
        if commands.is_empty() {
            return Ok(());
        }
        // One `pkexec sh -c` process means one polkit prompt for the whole
        // plan. The script is built only from quoted plan commands.
        let batch = ElevatedCommand {
            program: "sh".to_owned(),
            args: vec!["-c".to_owned(), batch_script(commands)],
            stdin: None,
        };
        let output = self.invoke(&batch).map_err(|error| (0, error))?;
        if output.status.success() {
            return Ok(());
        }

        let stderr = String::from_utf8_lossy(&output.stderr);
        let failed = last_step_marker(&stderr)
            .map(|step| step - 1)
            .unwrap_or(0)
            .min(commands.len() - 1);
        Err((
            failed,
            failure_detail(output.status, &without_step_markers(&stderr)),
        ))
    }
}

fn check_satisfied(check: &Check, probe: &dyn Probe) -> bool {
    match check {
        Check::Always => false,
        Check::GroupExists { group } => probe.group_exists(group),
        Check::FileContent { path, content } => probe.file_matches(path, content),
        Check::UserInGroup { user, group } => probe.user_in_group(user, group),
    }
}

/// What happened to one step.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StepStatus {
    Skipped,
    Applied,
    WouldRun,
    Failed(String),
}

impl fmt::Display for StepStatus {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Skipped => formatter.write_str("already done"),
            Self::Applied => formatter.write_str("done"),
            Self::WouldRun => formatter.write_str("would run"),
            Self::Failed(reason) => write!(formatter, "failed: {reason}"),
        }
    }
}

/// One step's title and outcome, in plan order.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StepResult {
    pub title: String,
    pub command: ElevatedCommand,
    pub status: StepStatus,
}

/// The result of a whole plan.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct Outcome {
    pub steps: Vec<StepResult>,
}

impl Outcome {
    pub fn failed(&self) -> bool {
        self.steps
            .iter()
            .any(|step| matches!(step.status, StepStatus::Failed(_)))
    }
}

/// Execute a plan. Stops at the first failure; nothing after it runs.
pub fn execute(
    plan: &[Step],
    probe: &dyn Probe,
    runner: &dyn CommandRunner,
    dry_run: bool,
) -> Outcome {
    let mut statuses: Vec<Option<StepStatus>> = plan
        .iter()
        .map(|step| check_satisfied(&step.check, probe).then_some(StepStatus::Skipped))
        .collect();
    let runnable: Vec<usize> = statuses
        .iter()
        .enumerate()
        .filter_map(|(index, status)| status.is_none().then_some(index))
        .collect();

    if dry_run {
        for &index in &runnable {
            statuses[index] = Some(StepStatus::WouldRun);
        }
    } else if !runnable.is_empty() {
        let commands: Vec<ElevatedCommand> = runnable
            .iter()
            .map(|&index| plan[index].command.clone())
            .collect();
        match runner.run_batch(&commands) {
            Ok(()) => {
                for &index in &runnable {
                    statuses[index] = Some(StepStatus::Applied);
                }
            }
            Err((failed, reason)) => {
                let failed = failed.min(runnable.len() - 1);
                for &index in &runnable[..failed] {
                    statuses[index] = Some(StepStatus::Applied);
                }
                statuses[runnable[failed]] = Some(StepStatus::Failed(reason));
            }
        }
    }

    Outcome {
        steps: plan
            .iter()
            .zip(statuses)
            .filter_map(|(step, status)| {
                status.map(|status| StepResult {
                    title: step.title.clone(),
                    command: step.command.clone(),
                    status,
                })
            })
            .collect(),
    }
}

/// A `groupdel` guarded so it only ever deletes an empty group.
fn groupdel_command(group: &str) -> ElevatedCommand {
    let script = format!(
        "if gid=$(getent group {group} | cut -d: -f3); then \
         if [ -z \"$(getent group {group} | cut -d: -f4)\" ] \
         && ! getent passwd | cut -d: -f4 | grep -qx \"$gid\"; then \
         groupdel {group}; fi; fi"
    );
    ElevatedCommand::new("sh", &["-c", &script])
}

/// Build the plan that reverses exactly what setup recorded.
///
/// With a state file, only the recorded users are removed from the recorded
/// group and the group is deleted only if setup created it and it is empty.
/// Without a state file (a setup run from an older version), the fallback is
/// deliberately conservative: delete the rule only if its bytes are still
/// setup's, remove only the invoking user, and leave the group in place when
/// it still has any member.
pub fn removal_plan(state: Option<&SetupState>, user: &str, probe: &dyn Probe) -> Vec<Step> {
    let mut steps = Vec::new();

    let recorded_rule = state.map(|state| state.rule_path.clone());
    let rule = match &recorded_rule {
        Some(path) if probe.file_exists(path) => Some(path.clone()),
        Some(_) => None,
        None if probe.file_matches(RULE_PATH, RULE) => Some(RULE_PATH.to_owned()),
        None => None,
    };
    if let Some(path) = rule {
        steps.push(Step {
            title: format!("Remove the udev rule at {path}"),
            check: Check::Always,
            command: ElevatedCommand::new("rm", &["-f", &path]),
        });
        steps.push(Step {
            title: "Reload the udev rules".to_owned(),
            check: Check::Always,
            command: ElevatedCommand::new("udevadm", &["control", "--reload-rules"]),
        });
        steps.push(Step {
            title: "Re-apply the kernel default to /dev/uinput".to_owned(),
            check: Check::Always,
            command: ElevatedCommand::new("udevadm", &["trigger", "--name-match=uinput"]),
        });
    }

    let group = state.map_or(GROUP, |state| state.group.as_str());
    let recorded_users = state.map(|state| state.added_users.clone());
    let users: Vec<String> = match recorded_users {
        Some(recorded) => recorded
            .into_iter()
            .filter(|name| probe.user_in_group(name, group))
            .collect(),
        None if probe.user_in_group(user, group) => vec![user.to_owned()],
        None => Vec::new(),
    };
    for name in &users {
        steps.push(Step {
            title: format!("Remove {name} from the `{group}` group"),
            check: Check::Always,
            command: ElevatedCommand::new("gpasswd", &["-d", name, group]),
        });
    }

    // A group setup created is deleted only when nothing else is in it. A
    // group that already existed belongs to someone else and is never
    // deleted, even when it happens to be empty.
    let created_group = state.is_none_or(|state| state.created_group);
    let remaining: Vec<String> = probe
        .group_members(group)
        .into_iter()
        .filter(|name| !users.contains(name))
        .collect();
    if created_group && probe.group_exists(group) && remaining.is_empty() {
        steps.push(Step {
            title: format!("Delete the empty `{group}` group"),
            check: Check::Always,
            command: groupdel_command(group),
        });
    }

    if state.is_some() {
        steps.push(Step {
            title: format!("Remove the setup state in {STATE_DIR}"),
            check: Check::Always,
            command: ElevatedCommand::new(
                "sh",
                &[
                    "-c",
                    &format!("rm -f {STATE_PATH}; rmdir {STATE_DIR} 2>/dev/null || true"),
                ],
            ),
        });
    }

    steps
}

/// A login name safe to pass to `usermod` and embed in a generated script.
pub(crate) fn validate_user(name: &str) -> bool {
    !name.is_empty()
        && !name.starts_with('-')
        && !name.chars().any(char::is_control)
        && name.chars().all(|character| {
            character.is_ascii_alphanumeric() || matches!(character, '_' | '-' | '.')
        })
        && name
            .chars()
            .next()
            .is_some_and(|first| first.is_ascii_alphanumeric() || first == '_')
}

/// Resolve the invoking user from the passwd entry of the current uid.
///
/// `$USER`/`$LOGNAME` are inherited strings and can be stale or hostile;
/// `id -un` asks the system for the name behind the real uid instead.
fn current_user() -> Option<String> {
    let output = Command::new("id")
        .arg("-un")
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output()
        .ok()?;
    if !output.status.success() {
        return None;
    }
    let name = String::from_utf8(output.stdout).ok()?;
    let name = name.trim();
    validate_user(name).then(|| name.to_owned())
}

/// Run `wandpad setup`, or `wandpad setup --remove`.
pub fn run(dry_run: bool, remove: bool) -> ExitCode {
    if !cfg!(target_os = "linux") {
        return unsupported_platform();
    }

    let Some(user) = current_user() else {
        eprintln!(
            "wandpad: cannot determine a safe current user from the passwd entry of your uid"
        );
        return ExitCode::FAILURE;
    };

    if remove {
        run_remove(&user, dry_run)
    } else {
        run_apply(&user, dry_run)
    }
}

fn load_state() -> Option<SetupState> {
    match SetupState::load(Path::new(STATE_PATH)) {
        Ok(state) => state,
        Err(reason) => {
            eprintln!(
                "wandpad: warning: {reason}; falling back to removing only the invoking \
                 user and a udev rule that still matches setup's."
            );
            None
        }
    }
}

fn run_apply(user: &str, dry_run: bool) -> ExitCode {
    let probe = SystemProbe;
    let facts = Facts {
        group_exists: probe.group_exists(GROUP),
        user_in_group: probe.user_in_group(user, GROUP),
        prior: load_state(),
    };
    print_intro(dry_run);
    let plan = plan(user, &facts);
    let outcome = execute(&plan, &probe, &SystemRunner, dry_run);
    print_outcome(&outcome);
    finish(dry_run, &outcome)
}

fn run_remove(user: &str, dry_run: bool) -> ExitCode {
    let probe = SystemProbe;
    let state = load_state();
    let plan = removal_plan(state.as_ref(), user, &probe);
    if plan.is_empty() {
        println!("Nothing to remove: no setup-created udev rule or group membership was found.");
        return ExitCode::SUCCESS;
    }

    print_remove_intro(dry_run);
    let direct = DirectRunner;
    let system = SystemRunner;
    let runner: &dyn CommandRunner = if effective_root() { &direct } else { &system };
    let outcome = execute(&plan, &probe, runner, dry_run);
    print_outcome(&outcome);
    finish_remove(dry_run, &outcome, &probe)
}

/// Whether the process already has root; package hooks run as root and must
/// not go through `pkexec`.
#[cfg(unix)]
fn effective_root() -> bool {
    // SAFETY: geteuid has no preconditions and does not dereference pointers.
    unsafe { libc::geteuid() == 0 }
}

#[cfg(not(unix))]
fn effective_root() -> bool {
    false
}

fn print_remove_intro(dry_run: bool) {
    println!(
        "wandpad setup --remove{}: undo the /dev/uinput permission setup",
        if dry_run { " (dry run)" } else { "" }
    );
    println!(
        "This removes the udev rule and the group memberships setup recorded in {STATE_PATH}. \
         It never removes accounts it did not add, and deletes the group only when empty."
    );
    if dry_run {
        println!("Dry run: nothing below will be changed.");
    }
    println!();
}

fn finish_remove(dry_run: bool, outcome: &Outcome, probe: &dyn Probe) -> ExitCode {
    if outcome.failed() {
        eprintln!();
        eprintln!(
            "wandpad setup --remove stopped at the failed step. Fix the reason above and run \
             it again; completed steps are skipped."
        );
        return ExitCode::FAILURE;
    }

    if dry_run {
        println!();
        println!("Dry run only. Run `wandpad setup --remove` to apply these changes.");
        return ExitCode::SUCCESS;
    }

    println!();
    println!("Permission setup removed.");
    if probe.group_exists(GROUP) && !probe.group_members(GROUP).is_empty() {
        println!(
            "The `{GROUP}` group was left in place because it still has other members; \
             only the memberships setup added were removed."
        );
    }
    println!(
        "Log out and back in so the removed `{GROUP}` membership stops applying to this session."
    );
    ExitCode::SUCCESS
}

fn unsupported_platform() -> ExitCode {
    eprintln!(
        "wandpad setup is only available on Linux; this build targets another platform. \
         Nothing was changed."
    );
    ExitCode::FAILURE
}

fn print_intro(dry_run: bool) {
    println!(
        "wandpad setup{}: one-time permission setup for /dev/uinput",
        if dry_run { " (dry run)" } else { "" }
    );
    println!(
        "This uses one pkexec call for the whole plan, so your desktop asks once for \
         administrator approval. No root daemon is installed or left running."
    );
    if dry_run {
        println!("Dry run: nothing below will be changed.");
    }
    println!();
}

fn print_outcome(outcome: &Outcome) {
    for (index, step) in outcome.steps.iter().enumerate() {
        println!("{:>2}. {:<44} [{}]", index + 1, step.title, step.status);
        if matches!(step.status, StepStatus::WouldRun) {
            println!("    {}", step.command.display());
        }
    }
}

/// A host firewall that would silently drop the Client's first connection.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Firewall {
    Ufw,
    Firewalld,
}

/// Detect an active host firewall without asking for privileges.
///
/// Setup cannot inspect the rule list as a normal user, so it reports the
/// exact command instead of guessing that the port is already open.
fn active_firewall() -> Option<Firewall> {
    if command_exists("ufw") && ufw_enabled() {
        return Some(Firewall::Ufw);
    }
    if command_exists("firewall-cmd")
        && command_succeeds("systemctl", &["is-active", "--quiet", "firewalld"])
    {
        return Some(Firewall::Firewalld);
    }
    None
}

fn command_exists(program: &str) -> bool {
    Command::new(program)
        .arg("--version")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .is_ok()
}

fn ufw_enabled() -> bool {
    fs::read_to_string("/etc/ufw/ufw.conf")
        .is_ok_and(|text| text.lines().any(|line| line.trim() == "ENABLED=yes"))
}

fn configured_port() -> u16 {
    Config::load()
        .map(|config| config.port)
        .unwrap_or(DEFAULT_PORT)
}

fn firewall_instruction(firewall: Firewall, port: u16) -> String {
    match firewall {
        Firewall::Ufw => format!(
            "Firewall: ufw is enabled. If the Client cannot connect and no pairing prompt \
             appears, allow the Host port once:\n  sudo ufw allow {port}/tcp"
        ),
        Firewall::Firewalld => format!(
            "Firewall: firewalld is active. If the Client cannot connect and no pairing \
             prompt appears, allow the Host port once:\n  sudo firewall-cmd --permanent \
             --add-port={port}/tcp && sudo firewall-cmd --reload"
        ),
    }
}

fn print_firewall_advice() {
    if let Some(firewall) = active_firewall() {
        println!();
        println!("{}", firewall_instruction(firewall, configured_port()));
    }
}

fn finish(dry_run: bool, outcome: &Outcome) -> ExitCode {
    if outcome.failed() {
        eprintln!();
        eprintln!(
            "wandpad setup stopped at the failed step. Fix the reason above and run it again; \
             completed steps are skipped."
        );
        return ExitCode::FAILURE;
    }

    if dry_run {
        print_firewall_advice();
        println!();
        println!("Dry run only. Run `wandpad setup` to apply these changes.");
        return ExitCode::SUCCESS;
    }

    println!();
    println!("Setup complete.");
    let changed = membership_changed(outcome);
    if let Some(notice) = relogin_notice(changed) {
        println!("{notice}");
    } else {
        println!(
            "The `{GROUP}` group membership was already in place; no re-login is needed for it."
        );
    }
    let access = probe_after_setup();
    println!("Post-setup check: {}", access_report(&access, changed));
    print_firewall_advice();
    println!("Verify with:");
    println!("  id -nG | grep -w {GROUP}");
    println!("  ls -l /dev/uinput");
    println!(
        "Then start the Host normally. On Wayland, `--input auto` chooses uinput and \
         `wandpad status` shows the running state."
    );
    println!("The login greeter is not supported. See docs/wayland.md for verified desktops.");
    ExitCode::SUCCESS
}

/// Whether this run actually added the user to the group.
fn membership_changed(outcome: &Outcome) -> bool {
    outcome
        .steps
        .iter()
        .any(|step| step.command.program == "usermod" && step.status == StepStatus::Applied)
}

fn relogin_notice(membership_changed: bool) -> Option<&'static str> {
    membership_changed.then_some(
        "Log out and back in (or reboot) so the new `uinput` group membership applies; \
         an existing session does not see the change.",
    )
}

fn access_report(access: &crate::input::wayland::UinputAccess, membership_changed: bool) -> String {
    use crate::input::wayland::UinputAccess;
    match access {
        UinputAccess::Usable => {
            "`/dev/uinput` is writable in this process; the Host can create its virtual \
             devices now."
                .to_owned()
        }
        UinputAccess::Missing => {
            "`/dev/uinput` is still missing; load the module with `sudo modprobe uinput` \
             and re-run setup."
                .to_owned()
        }
        UinputAccess::PermissionDenied if membership_changed => {
            "`/dev/uinput` exists but this process still cannot open it; log out and back \
             in so the new group membership applies."
                .to_owned()
        }
        UinputAccess::PermissionDenied => {
            "`/dev/uinput` exists but this process cannot open it; check the permissions \
             above and run `wandpad setup` again."
                .to_owned()
        }
        UinputAccess::Unavailable(message) => {
            format!("`/dev/uinput` could not be checked: {message}")
        }
    }
}

#[cfg(target_os = "linux")]
fn probe_after_setup() -> crate::input::wayland::UinputAccess {
    crate::input::wayland::probe_uinput()
}

#[cfg(not(target_os = "linux"))]
fn probe_after_setup() -> crate::input::wayland::UinputAccess {
    crate::input::wayland::UinputAccess::Missing
}

#[cfg(test)]
mod tests {
    use std::sync::Mutex;

    use super::*;

    #[derive(Default)]
    struct FakeProbe {
        group_exists: bool,
        file_exists: bool,
        rule_matches: bool,
        user_in_group: bool,
        members: Vec<String>,
        in_group: Vec<String>,
    }

    impl Probe for FakeProbe {
        fn group_exists(&self, _group: &str) -> bool {
            self.group_exists
        }

        fn file_matches(&self, _path: &str, _content: &str) -> bool {
            self.rule_matches
        }

        fn file_exists(&self, _path: &str) -> bool {
            self.file_exists
        }

        fn user_in_group(&self, user: &str, _group: &str) -> bool {
            self.user_in_group || self.in_group.iter().any(|name| name == user)
        }

        fn group_members(&self, _group: &str) -> Vec<String> {
            self.members.clone()
        }
    }

    fn planned(probe: &FakeProbe) -> Facts {
        Facts {
            group_exists: probe.group_exists,
            user_in_group: probe.user_in_group,
            prior: None,
        }
    }

    #[derive(Default)]
    struct FakeRunner {
        calls: Mutex<Vec<ElevatedCommand>>,
        fail_program: Option<String>,
    }

    impl FakeRunner {
        fn calls(&self) -> Vec<ElevatedCommand> {
            self.calls.lock().unwrap().clone()
        }
    }

    impl CommandRunner for FakeRunner {
        fn run(&self, command: &ElevatedCommand) -> Result<(), String> {
            self.calls.lock().unwrap().push(command.clone());
            if self.fail_program.as_deref() == Some(command.program.as_str()) {
                Err("simulated failure".to_owned())
            } else {
                Ok(())
            }
        }
    }

    fn titles(outcome: &Outcome) -> Vec<&str> {
        outcome
            .steps
            .iter()
            .map(|step| step.title.as_str())
            .collect()
    }

    #[test]
    fn the_rule_is_the_dedicated_group_rule_from_the_spec() {
        assert!(RULE.contains("KERNEL==\"uinput\""));
        assert!(RULE.contains("SUBSYSTEM==\"misc\""));
        assert!(RULE.contains("MODE=\"0660\""));
        assert!(RULE.contains("GROUP=\"uinput\""));
        assert!(RULE.contains("static_node=uinput"));
        assert!(!RULE.contains("TAG+=\"uaccess\""));
    }

    #[test]
    fn the_plan_covers_the_module_group_rule_and_membership() {
        let facts = Facts::default();
        let plan = plan("kirill", &facts);
        let programs: Vec<&str> = plan
            .iter()
            .map(|step| step.command.program.as_str())
            .collect();
        assert!(programs.contains(&"modprobe"));
        assert!(programs.contains(&"groupadd"));
        assert!(programs.contains(&"tee"));
        assert!(programs.contains(&"udevadm"));
        assert!(programs.contains(&"usermod"));

        let usermod = plan
            .iter()
            .find(|step| step.command.program == "usermod")
            .expect("a membership step");
        assert_eq!(usermod.command.args, vec!["-aG", "uinput", "kirill"]);
    }

    #[test]
    fn every_privileged_step_goes_through_pkexec() {
        let facts = Facts::default();
        let plan = plan("kirill", &facts);
        for step in &plan {
            assert!(step.command.display().starts_with("pkexec "));
        }
    }

    #[test]
    fn a_second_run_skips_completed_group_rule_and_membership_steps() {
        let probe = FakeProbe {
            group_exists: true,
            rule_matches: true,
            user_in_group: true,
            ..FakeProbe::default()
        };
        let runner = FakeRunner::default();
        let outcome = execute(&plan("kirill", &planned(&probe)), &probe, &runner, false);

        for step in &outcome.steps {
            let rule_write = step.command.program == "tee"
                && step
                    .command
                    .args
                    .first()
                    .is_some_and(|path| path == RULE_PATH);
            if step.command.program == "groupadd" || rule_write || step.command.program == "usermod"
            {
                assert_eq!(step.status, StepStatus::Skipped, "{}", step.title);
            }
        }
        assert!(
            runner.calls().iter().all(|call| {
                let rule_write = call.program == "tee"
                    && call.args.first().is_some_and(|path| path == RULE_PATH);
                call.program != "groupadd" && !rule_write && call.program != "usermod"
            }),
            "completed steps must not run a second time"
        );
    }

    #[test]
    fn the_idempotent_operations_still_run_on_a_second_pass() {
        let probe = FakeProbe {
            group_exists: true,
            rule_matches: true,
            user_in_group: true,
            ..FakeProbe::default()
        };
        let runner = FakeRunner::default();
        execute(&plan("kirill", &planned(&probe)), &probe, &runner, false);

        let programs: Vec<String> = runner
            .calls()
            .into_iter()
            .map(|call| call.program)
            .collect();
        assert!(programs.iter().any(|program| program == "modprobe"));
        assert!(programs.iter().any(|program| program == "udevadm"));
        assert!(programs.iter().any(|program| program == "sh"));
    }

    #[test]
    fn a_dry_run_changes_nothing_and_shows_the_commands() {
        let probe = FakeProbe::default();
        let runner = FakeRunner::default();
        let outcome = execute(&plan("kirill", &planned(&probe)), &probe, &runner, true);

        assert!(runner.calls().is_empty(), "dry-run must not execute");
        assert!(outcome.steps.iter().any(|step| {
            step.status == StepStatus::WouldRun && step.command.display().contains("groupadd")
        }));
    }

    #[test]
    fn a_mixed_dry_run_skips_done_steps_and_plans_the_rest() {
        let probe = FakeProbe {
            group_exists: true,
            rule_matches: true,
            user_in_group: false,
            ..FakeProbe::default()
        };
        let runner = FakeRunner::default();
        let outcome = execute(&plan("kirill", &planned(&probe)), &probe, &runner, true);

        assert!(runner.calls().is_empty(), "dry-run must not execute");
        let usermod = outcome
            .steps
            .iter()
            .find(|step| step.command.program == "usermod")
            .expect("membership step");
        assert_eq!(usermod.status, StepStatus::WouldRun);
        let groupadd = outcome
            .steps
            .iter()
            .find(|step| step.command.program == "groupadd")
            .expect("group step");
        assert_eq!(groupadd.status, StepStatus::Skipped);
        let tee = outcome
            .steps
            .iter()
            .find(|step| step.command.program == "tee")
            .expect("rule step");
        assert_eq!(tee.status, StepStatus::Skipped);
    }

    #[test]
    fn the_generated_script_quotes_every_argument() {
        let commands = vec![
            ElevatedCommand::new("usermod", &["-aG", "uinput", "o'brien;rm -rf /"]),
            ElevatedCommand::new("tee", &["/tmp/rule"]).with_stdin("line one\nline 'two'\n"),
        ];
        let script = batch_script(&commands);

        assert!(script.starts_with("set -e\n"));
        assert!(script.contains(r#"'o'\''brien;rm -rf /'"#), "{script}");
        assert!(
            script.contains("printf '%s' 'line one\nline '\\''two'\\''\n'"),
            "{script}"
        );
        assert!(
            !script.contains("o'brien;rm -rf / "),
            "raw unquoted input must never reach the script: {script}"
        );
    }

    #[test]
    fn only_safe_login_names_are_accepted() {
        for valid in ["kirill", "_svc", "john.doe", "user-1"] {
            assert!(validate_user(valid), "{valid} should be valid");
        }
        for invalid in ["", "-oops", "two words", "line\nbreak", "evil;rm", "root\n"] {
            assert!(!validate_user(invalid), "{invalid:?} should be rejected");
        }
    }

    #[test]
    fn a_non_linux_build_reports_failure_instead_of_success() {
        assert_eq!(unsupported_platform(), ExitCode::FAILURE);
    }

    #[test]
    fn the_relogin_notice_only_follows_a_real_membership_change() {
        let probe = FakeProbe::default();
        let changed = execute(
            &plan("kirill", &planned(&probe)),
            &FakeProbe::default(),
            &FakeRunner::default(),
            false,
        );
        assert!(membership_changed(&changed));
        assert!(relogin_notice(true).is_some());

        let already_member = execute(
            &plan("kirill", &planned(&probe)),
            &FakeProbe {
                group_exists: true,
                rule_matches: true,
                user_in_group: true,
                ..FakeProbe::default()
            },
            &FakeRunner::default(),
            false,
        );
        assert!(!membership_changed(&already_member));
        assert!(relogin_notice(false).is_none());
    }

    #[test]
    fn the_post_setup_probe_is_reported_truthfully() {
        use crate::input::wayland::UinputAccess;

        assert!(access_report(&UinputAccess::Usable, false).contains("writable"));
        assert!(access_report(&UinputAccess::Missing, false).contains("modprobe"));
        assert!(
            access_report(&UinputAccess::PermissionDenied, true).contains("log out"),
            "a real membership change explains the re-login"
        );
        assert!(
            !access_report(&UinputAccess::PermissionDenied, false).contains("log out"),
            "an unchanged membership has no new re-login notice"
        );
        assert!(
            access_report(&UinputAccess::Unavailable("EBUSY".to_owned()), false).contains("EBUSY")
        );
    }

    #[test]
    fn a_failure_stops_the_plan_and_is_reported() {
        let runner = FakeRunner {
            fail_program: Some("groupadd".to_owned()),
            ..FakeRunner::default()
        };
        let outcome = execute(
            &plan("kirill", &Facts::default()),
            &FakeProbe::default(),
            &runner,
            false,
        );

        assert!(outcome.failed());
        let failed = outcome
            .steps
            .iter()
            .find(|step| matches!(step.status, StepStatus::Failed(_)))
            .expect("a failed step");
        assert_eq!(failed.command.program, "groupadd");
        assert!(
            !runner.calls().iter().any(|call| call.program == "usermod"),
            "steps after the failure must not run"
        );
        assert_eq!(
            titles(&outcome).last(),
            Some(&"Create the dedicated `uinput` group"),
            "execution stops at the failure"
        );
    }

    #[test]
    fn a_complete_run_applies_every_missing_step() {
        let runner = FakeRunner::default();
        let outcome = execute(
            &plan("kirill", &Facts::default()),
            &FakeProbe::default(),
            &runner,
            false,
        );

        assert!(!outcome.failed());
        assert!(
            outcome
                .steps
                .iter()
                .all(|step| matches!(step.status, StepStatus::Applied | StepStatus::Skipped))
        );
        assert!(
            outcome
                .steps
                .iter()
                .any(|step| step.status == StepStatus::Applied)
        );
    }

    fn written_state(plan: &[Step]) -> SetupState {
        let step = plan
            .iter()
            .find(|step| {
                step.command.stdin.is_some()
                    && step.command.args.iter().any(|arg| arg.contains(STATE_PATH))
            })
            .expect("the plan writes the setup state");
        SetupState::from_json(step.command.stdin.as_deref().expect("state content"))
            .expect("the written state is valid JSON")
    }

    #[test]
    fn the_state_file_round_trips_and_fills_legacy_defaults() {
        let state = SetupState {
            group: "uinput".to_owned(),
            rule_path: RULE_PATH.to_owned(),
            created_group: true,
            added_users: vec!["alice".to_owned()],
        };
        assert_eq!(
            SetupState::from_json(&state.to_json()).expect("round trip"),
            state
        );

        // A state file from a version before a field existed still loads.
        let legacy = SetupState::from_json(r#"{"created_group": true}"#).expect("legacy state");
        assert_eq!(legacy.group, GROUP);
        assert_eq!(legacy.rule_path, RULE_PATH);
        assert!(legacy.created_group);
        assert!(legacy.added_users.is_empty());
    }

    #[test]
    fn a_malformed_state_file_is_an_error_not_a_panic() {
        assert!(SetupState::from_json("{not json").is_err());
    }

    #[test]
    fn setup_records_only_the_group_rule_and_user_it_added() {
        let facts = Facts {
            group_exists: false,
            user_in_group: false,
            prior: None,
        };
        let state = written_state(&plan("alice", &facts));
        assert!(state.created_group, "setup created the group");
        assert_eq!(state.added_users, vec!["alice"]);

        // A group that already existed is not recorded as setup's.
        let shared = written_state(&plan(
            "bob",
            &Facts {
                group_exists: true,
                user_in_group: false,
                ..Facts::default()
            },
        ));
        assert!(!shared.created_group);
        assert_eq!(shared.added_users, vec!["bob"]);

        // Re-running setup neither duplicates the user nor forgets the group.
        let prior = SetupState {
            created_group: true,
            added_users: vec!["alice".to_owned()],
            ..SetupState::default()
        };
        let rerun = written_state(&plan(
            "alice",
            &Facts {
                group_exists: true,
                user_in_group: true,
                prior: Some(prior),
            },
        ));
        assert!(rerun.created_group);
        assert_eq!(rerun.added_users, vec!["alice"]);
    }

    fn removal_commands(plan: &[Step]) -> Vec<Vec<String>> {
        plan.iter().map(|step| step.command.args.clone()).collect()
    }

    #[test]
    fn removal_reverses_exactly_the_recorded_changes() {
        let state = SetupState {
            created_group: true,
            added_users: vec!["alice".to_owned()],
            ..SetupState::default()
        };
        let probe = FakeProbe {
            group_exists: true,
            file_exists: true,
            in_group: vec!["alice".to_owned()],
            members: vec!["alice".to_owned()],
            ..FakeProbe::default()
        };
        let plan = removal_plan(Some(&state), "alice", &probe);
        let commands = removal_commands(&plan);

        assert!(commands.contains(&vec!["-f".to_owned(), RULE_PATH.to_owned()]));
        assert!(commands.iter().any(|args| {
            args.len() == 3 && args[0] == "-d" && args[1] == "alice" && args[2] == GROUP
        }));
        assert!(
            plan.iter()
                .any(|step| step.command.args.iter().any(|arg| arg.contains("groupdel"))),
            "the empty created group is deleted"
        );
        assert!(
            plan.iter().any(|step| step
                .command
                .args
                .iter()
                .any(|arg| arg.contains(&format!("rm -f {STATE_PATH}")))),
            "the state file is cleaned up"
        );
        assert!(
            commands
                .iter()
                .all(|args| !args.contains(&"bob".to_owned())),
            "users setup did not add are untouched"
        );
    }

    #[test]
    fn a_shared_group_with_other_members_is_left_in_place() {
        let state = SetupState {
            created_group: true,
            added_users: vec!["alice".to_owned()],
            ..SetupState::default()
        };
        let probe = FakeProbe {
            group_exists: true,
            file_exists: true,
            in_group: vec!["alice".to_owned()],
            members: vec!["alice".to_owned(), "bob".to_owned()],
            ..FakeProbe::default()
        };
        let plan = removal_plan(Some(&state), "alice", &probe);
        assert!(
            !plan
                .iter()
                .any(|step| step.command.args.iter().any(|arg| arg.contains("groupdel"))),
            "a group with another member must survive"
        );
        assert!(
            plan.iter().any(|step| step.command.program == "gpasswd"),
            "the recorded member is still removed"
        );
    }

    #[test]
    fn a_group_setup_did_not_create_is_never_deleted() {
        let state = SetupState {
            created_group: false,
            added_users: vec!["alice".to_owned()],
            ..SetupState::default()
        };
        let probe = FakeProbe {
            group_exists: true,
            file_exists: true,
            in_group: vec!["alice".to_owned()],
            members: Vec::new(),
            ..FakeProbe::default()
        };
        let plan = removal_plan(Some(&state), "alice", &probe);
        assert!(
            !plan
                .iter()
                .any(|step| step.command.args.iter().any(|arg| arg.contains("groupdel"))),
            "a pre-existing group belongs to someone else"
        );
    }

    #[test]
    fn a_second_removal_is_idempotent() {
        let state = SetupState {
            created_group: true,
            added_users: vec!["alice".to_owned()],
            ..SetupState::default()
        };
        let probe = FakeProbe::default();
        let plan = removal_plan(Some(&state), "alice", &probe);
        assert!(
            !plan.iter().any(|step| step.command.program == "gpasswd"),
            "an absent membership is not removed twice"
        );
        assert!(
            !plan.iter().any(|step| step.command.program == "rm"),
            "an absent rule is not removed twice"
        );

        let runner = FakeRunner::default();
        let outcome = execute(&plan, &probe, &runner, false);
        assert!(!outcome.failed());

        assert!(removal_plan(None, "alice", &probe).is_empty());
    }

    #[test]
    fn a_legacy_state_falls_back_to_the_matching_rule_and_invoking_user() {
        let probe = FakeProbe {
            group_exists: true,
            rule_matches: true,
            user_in_group: true,
            members: vec!["alice".to_owned(), "bob".to_owned()],
            ..FakeProbe::default()
        };
        let plan = removal_plan(None, "alice", &probe);
        let commands = removal_commands(&plan);

        assert!(commands.contains(&vec!["-f".to_owned(), RULE_PATH.to_owned()]));
        assert!(commands.iter().any(|args| {
            args.len() == 3 && args[0] == "-d" && args[1] == "alice" && args[2] == GROUP
        }));
        assert!(
            !plan
                .iter()
                .any(|step| step.command.args.iter().any(|arg| arg.contains("groupdel"))),
            "a non-empty shared group is not deleted"
        );

        // A rule this tool did not write (different bytes) is not touched.
        let foreign = FakeProbe {
            rule_matches: false,
            ..FakeProbe::default()
        };
        assert!(removal_plan(None, "alice", &foreign).is_empty());
    }

    #[test]
    fn apply_records_the_state_only_after_the_membership_step() {
        let facts = Facts::default();
        let plan = plan("alice", &facts);
        let usermod = plan
            .iter()
            .position(|step| step.command.program == "usermod")
            .expect("a membership step");
        let state = plan
            .iter()
            .position(|step| {
                step.command.stdin.is_some()
                    && step.command.args.iter().any(|arg| arg.contains(STATE_PATH))
            })
            .expect("a state step");
        assert!(state > usermod, "a failed usermod must not claim the user");
    }

    #[test]
    fn firewall_advice_names_the_configured_port_and_the_real_command() {
        let ufw = firewall_instruction(Firewall::Ufw, 17322);
        assert!(ufw.contains("sudo ufw allow 17322/tcp"));

        let firewalld = firewall_instruction(Firewall::Firewalld, 18000);
        assert!(firewalld.contains("firewall-cmd --permanent --add-port=18000/tcp"));
        assert!(firewalld.contains("firewall-cmd --reload"));
    }
}
