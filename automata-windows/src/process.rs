use crate::Result;
use anyhow::bail;

/// Look up a process name (without .exe) by PID.
///
/// Asks the process itself. The list of all processes is read only when the process cannot be
/// opened: it takes milliseconds, and a window search needs a name for every top-level window.
#[cfg(target_os = "windows")]
pub fn get_process_name(pid: i32) -> Result<String> {
    let pid = pid as u32;
    if let Some(name) = image_name(pid) {
        return Ok(name);
    }
    match list_processes().into_iter().find(|(p, _)| *p == pid) {
        Some((_, name)) => Ok(name),
        None => bail!("PID {pid} not found"),
    }
}

/// Name of the process executable without .exe; `None` if the process cannot be opened.
#[cfg(target_os = "windows")]
fn image_name(pid: u32) -> Option<String> {
    use windows::Win32::Foundation::CloseHandle;
    use windows::Win32::System::Threading::{
        OpenProcess, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION,
        QueryFullProcessImageNameW,
    };

    let mut buf = [0u16; 260];
    let mut len = buf.len() as u32;
    unsafe {
        let handle = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()?;
        let result = QueryFullProcessImageNameW(
            handle,
            PROCESS_NAME_WIN32,
            windows::core::PWSTR(buf.as_mut_ptr()),
            &mut len,
        );
        let _ = CloseHandle(handle);
        result.ok()?;
    }
    let path = String::from_utf16_lossy(&buf[..len as usize]);
    let name = path.rsplit('\\').next().filter(|n| !n.is_empty())?;
    Some(strip_exe(name).to_string())
}

#[cfg(target_os = "windows")]
fn strip_exe(name: &str) -> &str {
    name.strip_suffix(".exe")
        .or_else(|| name.strip_suffix(".EXE"))
        .unwrap_or(name)
}

#[cfg(not(target_os = "windows"))]
pub fn get_process_name(_pid: i32) -> Result<String> {
    bail!("Windows only")
}

/// Return all running (pid, name-without-.exe) pairs.
#[cfg(target_os = "windows")]
pub fn list_processes() -> Vec<(u32, String)> {
    use windows::Win32::Foundation::CloseHandle;
    use windows::Win32::System::Diagnostics::ToolHelp::{
        CreateToolhelp32Snapshot, PROCESSENTRY32W, Process32FirstW, Process32NextW,
        TH32CS_SNAPPROCESS,
    };

    let mut out = Vec::new();
    unsafe {
        let Ok(snapshot) = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) else {
            return out;
        };
        let mut entry = PROCESSENTRY32W {
            dwSize: std::mem::size_of::<PROCESSENTRY32W>() as u32,
            ..Default::default()
        };
        if Process32FirstW(snapshot, &mut entry).is_err() {
            let _ = CloseHandle(snapshot);
            return out;
        }
        loop {
            let name_slice = &entry.szExeFile;
            let len = name_slice
                .iter()
                .position(|&c| c == 0)
                .unwrap_or(name_slice.len());
            let name = String::from_utf16_lossy(&name_slice[..len]);
            out.push((entry.th32ProcessID, strip_exe(&name).to_string()));
            if Process32NextW(snapshot, &mut entry).is_err() {
                break;
            }
        }
        let _ = CloseHandle(snapshot);
    }
    out
}

#[cfg(not(target_os = "windows"))]
pub fn list_processes() -> Vec<(u32, String)> {
    vec![]
}

/// Force-terminate a process by PID.
#[cfg(target_os = "windows")]
pub fn kill_process_by_pid(pid: u32) -> Result<()> {
    use windows::Win32::Foundation::CloseHandle;
    use windows::Win32::System::Threading::{OpenProcess, PROCESS_TERMINATE, TerminateProcess};
    unsafe {
        let handle = OpenProcess(PROCESS_TERMINATE, false, pid)
            .map_err(|e| anyhow::anyhow!("OpenProcess({pid}) failed: {e}"))?;
        let result = TerminateProcess(handle, 1);
        let _ = CloseHandle(handle);
        result.map_err(|e| anyhow::anyhow!("TerminateProcess({pid}) failed: {e}"))
    }
}

#[cfg(not(target_os = "windows"))]
pub fn kill_process_by_pid(_pid: u32) -> Result<()> {
    bail!("Windows only")
}

#[cfg(all(test, target_os = "windows"))]
mod tests {
    use super::{get_process_name, image_name, list_processes};

    #[test]
    fn name_is_the_same_as_in_the_process_list() {
        let pid = std::process::id();
        let (_, listed) = list_processes().into_iter().find(|(p, _)| *p == pid).unwrap();
        assert_eq!(image_name(pid), Some(listed));
    }

    /// The System process cannot be opened: its name comes from the list.
    #[test]
    fn protected_process_has_a_name() {
        assert_eq!(image_name(4), None);
        assert_eq!(get_process_name(4).unwrap(), "System");
    }
}
