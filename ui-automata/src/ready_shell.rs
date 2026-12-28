//! PowerShell started before a script needs it.
//!
//! Workflows run hundreds of short scripts, and starting PowerShell takes longer than most of
//! them. After each script the next process is started at once and waits for its script on stdin.
//! Every script still gets a process of its own, so variables, `exit` and the exit code work as usual.
//! The top-level workflow owns its idle processes and reaps them even on errors or cancellation.

use std::collections::{BTreeMap, HashMap};
use std::ffi::OsString;
use std::io::{self, Write};
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};

type Kind = (String, Vec<String>, bool);

#[derive(Clone, PartialEq, Eq)]
struct Context {
    cwd: PathBuf,
    env: BTreeMap<OsString, OsString>,
}

impl Context {
    fn current() -> io::Result<Self> {
        Ok(Self {
            cwd: std::env::current_dir()?,
            env: std::env::vars_os().collect(),
        })
    }
}

/// Shared only by the phases and subflows of a single run.
#[derive(Default)]
pub(crate) struct Shells {
    context: Option<Context>,
    idle: HashMap<Kind, Child>,
}

fn discard(mut child: Child) {
    // No script has been submitted. Do not wait for a blocked startup or a full pipe.
    let _ = child.kill();
    let _ = child.wait();
}

impl Drop for Shells {
    fn drop(&mut self) {
        for (_, child) in self.idle.drain() {
            discard(child);
        }
    }
}

/// Runs the script read from stdin as `-Command` would, in the global scope.
/// The modules are the ones that nearly every script loads first.
const READ_SCRIPT: &str = "Import-Module Microsoft.PowerShell.Management, Microsoft.PowerShell.Utility; \
    . ([ScriptBlock]::Create([IO.StreamReader]::new([Console]::OpenStandardInput()).ReadToEnd()))";

/// `-Command` exits with 1 if the last statement failed.
const LAST_STATUS: &str = "\nif (!$?) { exit 1 }";

/// Switches and script of `powershell [switches] -Command script`; other calls are not ours.
fn parse<'a>(command: &str, args: &'a [String]) -> Option<(&'a [String], &'a str)> {
    let name = command.to_ascii_lowercase();
    let [switches @ .., flag, script] = args else {
        return None;
    };
    let ours = matches!(name.as_str(), "powershell" | "powershell.exe")
        && flag.eq_ignore_ascii_case("-Command")
        && script != "-"
        // A return can skip LAST_STATUS. Let -Command handle even ambiguous
        // occurrences (including mixed case, comments and quoted script text).
        && !script.to_ascii_lowercase().contains("return")
        // A speculative startup must never run the user's profile twice.
        && switches.iter().any(|s| s.eq_ignore_ascii_case("-NoProfile"))
        && switches.iter().all(|s| {
            ["-NoProfile", "-NonInteractive"]
                .iter()
                .any(|known| s.eq_ignore_ascii_case(known))
        });
    ours.then_some((switches, script.as_str()))
}

/// Execute normally on a cache miss, outside a workflow or for unsupported commands.
pub(crate) fn launch(
    shells: Option<&mut Shells>,
    command: &str,
    args: &[String],
    capture: bool,
    spawn: impl Fn(&mut Command) -> io::Result<Child>,
) -> io::Result<Child> {
    if let Some(shells) = shells {
        if let Some(child) = shells.start(command, args, capture, &spawn) {
            return Ok(child);
        }
    }
    let mut cmd = Command::new(command);
    cmd.args(args);
    if capture {
        cmd.stdout(Stdio::piped());
    }
    spawn(&mut cmd)
}

impl Shells {
    fn refresh(&mut self, context: Context) {
        if self.context.as_ref() != Some(&context) {
            // Different switches and stdout modes all inherit the same context.
            *self = Self::default();
            self.context = Some(context);
        }
    }

    fn start(
        &mut self,
        command: &str,
        args: &[String],
        capture: bool,
        spawn: impl Fn(&mut Command) -> io::Result<Child>,
    ) -> Option<Child> {
        let (switches, script) = parse(command, args)?;
        let context = Context::current().ok()?;
        self.refresh(context);
        let mut next = Command::new(command);
        next.args(switches).args(["-Command", READ_SCRIPT]);
        next.stdin(Stdio::piped());
        if capture {
            next.stdout(Stdio::piped());
        }
        let kind = (command.to_ascii_lowercase(), switches.to_vec(), capture);
        let child = match spawn(&mut next) {
            Ok(next) => self.idle.insert(kind, next),
            Err(_) => self.idle.remove(&kind),
        };
        let mut child = child?;
        // Never close the pipe on a partial script before stopping the reader.
        let mut stdin = child.stdin.take()?;
        let sent = stdin.write_all(format!("{script}{LAST_STATUS}").as_bytes());
        if sent.is_err() {
            discard(child);
            return None;
        }
        drop(stdin);
        Some(child)
    }
}
