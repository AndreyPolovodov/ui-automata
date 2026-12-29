//! PowerShell for the `PowerShell` action.
//!
//! Starting PowerShell takes longer than most scripts run, so the next process is started
//! together with the current script and waits for its own script on stdin. Every script still
//! has a process to itself: variables and `exit` of one never reach another.

use std::io::{self, Write};
use std::process::{Child, Command, Output, Stdio};

/// Runs what comes on stdin. Loads first the modules that nearly every script needs.
const RUN_STDIN: &str = "$ErrorActionPreference = 'Stop'; \
    Import-Module Microsoft.PowerShell.Management, Microsoft.PowerShell.Utility; \
    . ([ScriptBlock]::Create([IO.StreamReader]::new([Console]::OpenStandardInput()).ReadToEnd())); \
    exit 0";

/// An idle process ends by itself when this is dropped: its stdin closes, and the script is empty.
#[derive(Default)]
pub(crate) struct PowerShell {
    /// By whether stdout is captured: it is chosen when a process starts.
    idle: [Option<Child>; 2],
}

impl PowerShell {
    pub(crate) fn run(&mut self, script: &str, capture: bool) -> io::Result<Output> {
        let idle = &mut self.idle[usize::from(capture)];
        // Somebody may have stopped the idle process, e.g. a script that cleans up.
        let ready = idle.take_if(|shell| matches!(shell.try_wait(), Ok(None)));
        let mut shell = match ready {
            Some(shell) => shell,
            None => start(capture)?,
        };
        *idle = start(capture).ok();
        let mut stdin = shell.stdin.take().expect("stdin is piped");
        stdin.write_all(script.as_bytes())?;
        drop(stdin);
        shell.wait_with_output()
    }
}

fn start(capture: bool) -> io::Result<Child> {
    let mut cmd = Command::new("powershell");
    cmd.args(["-NoProfile", "-NonInteractive", "-Command", RUN_STDIN]);
    cmd.stdin(Stdio::piped());
    if capture {
        cmd.stdout(Stdio::piped());
    }
    hide_console(&mut cmd);
    cmd.spawn()
}

/// Without a console to inherit (pipe mode calls FreeConsole) every child
/// gets a fresh visible console window; with Windows Terminal as the default
/// host its window creation/teardown stalls the next UIA desktop walk ~60 s.
pub(crate) fn hide_console(cmd: &mut Command) {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    #[cfg(not(windows))]
    let _ = cmd;
}

#[cfg(all(test, windows))]
mod tests {
    use super::*;

    fn run(shell: &mut PowerShell, script: &str) -> (Option<i32>, String) {
        let out = shell.run(script, true).unwrap();
        let text = String::from_utf8_lossy(&out.stdout).trim().to_string();
        (out.status.code(), text)
    }

    /// The exit code tells an error and `exit` from success, also after `return` and a tolerated error.
    #[test]
    fn exit_code_of_a_script() {
        let shell = &mut PowerShell::default();
        let ok = |text: &str| (Some(0), text.to_string());
        assert_eq!(run(shell, "$x = 1; Write-Output \"x=$x\""), ok("x=1"));
        assert_eq!(run(shell, "Write-Output a; return; Write-Output b"), ok("a"));
        assert_eq!(run(shell, "Get-Item Q:\\none -ErrorAction SilentlyContinue"), ok(""));
        assert_eq!(run(shell, "Get-Item Q:\\none; Write-Output b"), (Some(1), String::new()));
        assert_eq!(run(shell, "throw 'no'").0, Some(1));
        assert_eq!(run(shell, "Write-Output a; exit 7"), (Some(7), "a".into()));
    }

    /// A script sees nothing of the one before it, and a stopped idle process is replaced.
    #[test]
    fn scripts_do_not_share_a_process() {
        let shell = &mut PowerShell::default();
        let (_, first) = run(shell, "$x = 1; Write-Output $PID");
        let (_, second) = run(shell, "Write-Output \"$PID$x\"");
        assert_ne!(first, second);
        assert!(second.parse::<u32>().is_ok());

        let idle = shell.idle[1].as_mut().unwrap();
        idle.kill().unwrap();
        idle.wait().unwrap();
        assert_eq!(run(shell, "Write-Output ok"), (Some(0), "ok".into()));
    }
}
