//! `wandpad setup`: grant this user access to `/dev/uinput` in one command.
//!
//! The Host never runs a root daemon. Setup is a one-time, explicit operation
//! that uses `pkexec` to create a dedicated `uinput` group, install a udev
//! rule, load the module and add the invoking user. Every step is checked
//! first, so re-running setup is safe. `--dry-run` prints the privileged
//! commands without running them.

use std::fmt;
use std::fs;
use std::io::Write;
use std::process::{Command, ExitCode, Stdio};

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
    pub fn display(&self) -> String {
        let mut line = format!("pkexec {} {}", self.program, self.args.join(" "));
        if let Some(input) = &self.stdin {
            line.push_str(&format!(" <<< {}", input.trim_end().replace('\n', "\\n")));
        }
        line
    }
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

/// Build the idempotent setup plan for `user`.
pub fn plan(user: &str) -> Vec<Step> {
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
    ]
}

/// Read-only checks used to skip completed steps.
pub trait Probe {
    fn group_exists(&self, group: &str) -> bool;
    fn file_matches(&self, path: &str, content: &str) -> bool;
    fn user_in_group(&self, user: &str, group: &str) -> bool;
}

/// Run one privileged command through `pkexec`.
pub trait CommandRunner {
    fn run(&self, command: &ElevatedCommand) -> Result<(), String>;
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

/// The real runner: every command goes through the desktop's `pkexec` prompt.
#[derive(Debug, Default)]
pub struct SystemRunner;

impl CommandRunner for SystemRunner {
    fn run(&self, command: &ElevatedCommand) -> Result<(), String> {
        let mut child = Command::new("pkexec")
            .arg(&command.program)
            .args(&command.args)
            .stdin(if command.stdin.is_some() {
                Stdio::piped()
            } else {
                Stdio::null()
            })
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(|error| format!("could not start pkexec: {error}"))?;

        if let Some(input) = &command.stdin {
            let mut stdin = child.stdin.take().expect("piped stdin");
            stdin
                .write_all(input.as_bytes())
                .and_then(|()| stdin.flush())
                .map_err(|error| format!("could not write to pkexec stdin: {error}"))?;
        }

        let output = child
            .wait_with_output()
            .map_err(|error| format!("could not wait for pkexec: {error}"))?;
        if output.status.success() {
            return Ok(());
        }

        let stderr = String::from_utf8_lossy(&output.stderr);
        let detail = stderr.trim();
        if detail.is_empty() {
            Err(format!("pkexec exited with {}", output.status))
        } else {
            Err(format!("{}: {detail}", output.status))
        }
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
    let mut outcome = Outcome::default();
    for step in plan {
        let status = if check_satisfied(&step.check, probe) {
            StepStatus::Skipped
        } else if dry_run {
            StepStatus::WouldRun
        } else {
            match runner.run(&step.command) {
                Ok(()) => StepStatus::Applied,
                Err(reason) => StepStatus::Failed(reason),
            }
        };
        let failed = matches!(status, StepStatus::Failed(_));
        outcome.steps.push(StepResult {
            title: step.title.clone(),
            command: step.command.clone(),
            status,
        });
        if failed {
            break;
        }
    }
    outcome
}

fn current_user() -> Option<String> {
    ["USER", "LOGNAME"]
        .into_iter()
        .find_map(|name| std::env::var(name).ok().filter(|value| !value.is_empty()))
}

/// Run `wandpad setup`.
pub fn run(dry_run: bool) -> ExitCode {
    if !cfg!(target_os = "linux") {
        println!("wandpad setup is only available on Linux.");
        return ExitCode::SUCCESS;
    }

    let Some(user) = current_user() else {
        eprintln!("wandpad: cannot determine the current user; set $USER and retry");
        return ExitCode::FAILURE;
    };

    println!(
        "wandpad setup{}: one-time permission setup for /dev/uinput",
        if dry_run { " (dry run)" } else { "" }
    );
    println!(
        "This uses pkexec, so your desktop asks for administrator approval. \
         No root daemon is installed or left running."
    );
    if dry_run {
        println!("Dry run: nothing below will be changed.");
    }
    println!();

    let plan = plan(&user);
    let outcome = execute(&plan, &SystemProbe, &SystemRunner, dry_run);

    for (index, step) in outcome.steps.iter().enumerate() {
        println!("{:>2}. {:<44} [{}]", index + 1, step.title, step.status);
        if matches!(step.status, StepStatus::WouldRun) {
            println!("    {}", step.command.display());
        }
    }

    if outcome.failed() {
        eprintln!();
        eprintln!(
            "wandpad setup stopped at the failed step. Fix the reason above and run it again; \
             completed steps are skipped."
        );
        return ExitCode::FAILURE;
    }

    if dry_run {
        println!();
        println!("Dry run only. Run `wandpad setup` to apply these changes.");
        return ExitCode::SUCCESS;
    }

    println!();
    println!("Setup complete.");
    println!(
        "Log out and back in (or reboot) so the new `{GROUP}` group membership applies; \
         an existing session does not see the change."
    );
    println!("Verify with:");
    println!("  id -nG | grep -w {GROUP}");
    println!("  ls -l /dev/uinput");
    println!(
        "Then start the Host normally. On Wayland, `--input auto` chooses uinput and \
         `wandpad status` shows the running state."
    );
    println!(
        "The login greeter is not supported, but the lock screen works while your session \
         is alive. See docs/wayland.md."
    );
    ExitCode::SUCCESS
}

#[cfg(test)]
mod tests {
    use std::sync::Mutex;

    use super::*;

    #[derive(Default)]
    struct FakeProbe {
        group_exists: bool,
        rule_matches: bool,
        user_in_group: bool,
    }

    impl Probe for FakeProbe {
        fn group_exists(&self, _group: &str) -> bool {
            self.group_exists
        }

        fn file_matches(&self, _path: &str, _content: &str) -> bool {
            self.rule_matches
        }

        fn user_in_group(&self, _user: &str, _group: &str) -> bool {
            self.user_in_group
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
        let plan = plan("kirill");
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
        let plan = plan("kirill");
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
        };
        let runner = FakeRunner::default();
        let outcome = execute(&plan("kirill"), &probe, &runner, false);

        for step in &outcome.steps {
            if step.command.program == "groupadd"
                || step.command.program == "tee"
                || step.command.program == "usermod"
            {
                assert_eq!(step.status, StepStatus::Skipped, "{}", step.title);
            }
        }
        assert!(
            runner.calls().iter().all(|call| call.program != "groupadd"
                && call.program != "tee"
                && call.program != "usermod"),
            "completed steps must not run a second time"
        );
    }

    #[test]
    fn the_idempotent_operations_still_run_on_a_second_pass() {
        let probe = FakeProbe {
            group_exists: true,
            rule_matches: true,
            user_in_group: true,
        };
        let runner = FakeRunner::default();
        execute(&plan("kirill"), &probe, &runner, false);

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
        let outcome = execute(&plan("kirill"), &probe, &runner, true);

        assert!(runner.calls().is_empty(), "dry-run must not execute");
        assert!(outcome.steps.iter().any(|step| {
            step.status == StepStatus::WouldRun && step.command.display().contains("groupadd")
        }));
    }

    #[test]
    fn a_failure_stops_the_plan_and_is_reported() {
        let runner = FakeRunner {
            fail_program: Some("groupadd".to_owned()),
            ..FakeRunner::default()
        };
        let outcome = execute(&plan("kirill"), &FakeProbe::default(), &runner, false);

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
        let outcome = execute(&plan("kirill"), &FakeProbe::default(), &runner, false);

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
}
