//! Run agy without a prompt. All console output stays in a discard-only reader.
use std::{
    env,
    ffi::{OsStr, OsString},
    io::{self, Read, Write},
    os::windows::{
        ffi::OsStrExt,
        io::{AsRawHandle, FromRawHandle, OwnedHandle},
    },
    path::Path,
    ptr::{null, null_mut},
    thread,
    time::{Duration, Instant},
};
use windows_sys::Win32::{
    Foundation::WAIT_TIMEOUT,
    System::{
        Console::{COORD, ClosePseudoConsole, CreatePseudoConsole, HPCON},
        JobObjects::*,
        Threading::*,
    },
};

fn wide(text: &OsStr) -> Vec<u16> {
    text.encode_wide().chain([0]).collect()
}

fn environment(vars: impl Iterator<Item = (OsString, OsString)>) -> Vec<u16> {
    let mut entries: Vec<_> = vars
        .filter(|(name, _)| {
            let key = name.to_ascii_uppercase();
            !key.as_encoded_bytes().starts_with(b"ANTIGRAVITY_")
                && !key.as_encoded_bytes().starts_with(b"AGY_")
        })
        .collect();
    if !entries.iter().any(|(k, _)| k.eq_ignore_ascii_case("TERM")) {
        entries.push(("TERM".into(), "xterm-256color".into()));
    }
    entries.sort_by_cached_key(|(k, _)| k.to_ascii_uppercase());
    let mut block = Vec::new();
    for (name, value) in entries {
        block.extend(name.encode_wide());
        block.push(b'=' as u16);
        block.extend(value.encode_wide());
        block.push(0);
    }
    block.push(0);
    block
}

fn drain(mut output: impl Read, mut input: impl Write) {
    const ATTRIBUTES: &[u8] = b"\x1b[?61;1;6;7;14;21;22;28c";
    const REPLIES: &[(&[u8], &[u8])] = &[
        (b"\x1b[6n", b"\x1b[1;1R"),
        (b"\x1b[c", ATTRIBUTES),
        (b"\x1b[0c", ATTRIBUTES),
        (b"\x1b]11;?", b"\x1b]11;rgb:1010/1414/1c1c\x1b\\"),
    ];
    // Across reads retain only a prefix of a known query, never console text.
    let mut pending = Vec::new();
    let mut buf = [0; 8192];
    while let Ok(n) = output.read(&mut buf) {
        if n == 0 {
            break;
        }
        for &byte in &buf[..n] {
            if byte == 0x1b {
                pending.clear();
            } else if pending.is_empty() {
                continue;
            }
            pending.push(byte);
            if let Some((query, reply)) = REPLIES.iter().find(|(q, _)| q.starts_with(&pending)) {
                if pending.len() < query.len() {
                    continue;
                }
                let _ = input.write_all(reply);
            }
            pending.clear();
        }
    }
}

struct Console(HPCON);
impl Drop for Console {
    fn drop(&mut self) {
        // SAFETY: one successful CreatePseudoConsole per Console.
        unsafe {
            ClosePseudoConsole(self.0);
        }
    }
}

// The attribute list must stay aligned and live until CreateProcessW returns.
struct Attributes(Vec<usize>);
impl Drop for Attributes {
    fn drop(&mut self) {
        // SAFETY: constructed only after the second initialization call succeeds.
        unsafe {
            DeleteProcThreadAttributeList(self.0.as_mut_ptr().cast());
        }
    }
}

fn checked(success: i32) -> io::Result<()> {
    if success == 0 {
        Err(io::Error::last_os_error())
    } else {
        Ok(())
    }
}

fn spawn(exe: &Path, cwd: &Path, console: &Console) -> io::Result<(OwnedHandle, OwnedHandle)> {
    let exe = std::path::absolute(exe)?;
    let mut command = OsString::from("\"");
    command.push(&exe);
    command.push("\"");
    let mut command = wide(&command);
    let exe = wide(exe.as_os_str());
    let cwd = wide(cwd.as_os_str());
    let env = environment(env::vars_os());
    // SAFETY: command, environment and cwd are NUL-terminated UTF-16 buffers.
    // All handles and backing buffers outlive the Win32 operations that use them.
    unsafe {
        let raw_job = CreateJobObjectW(null(), null());
        if raw_job.is_null() {
            return Err(io::Error::last_os_error());
        }
        let job = OwnedHandle::from_raw_handle(raw_job);
        let mut limits = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
        limits.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
        checked(SetInformationJobObject(
            raw_job,
            JobObjectExtendedLimitInformation,
            (&raw const limits).cast(),
            size_of_val(&limits) as u32,
        ))?;

        let mut size = 0;
        InitializeProcThreadAttributeList(null_mut(), 1, 0, &mut size);
        if size == 0 {
            return Err(io::Error::last_os_error());
        }
        let mut buf = vec![0usize; size.div_ceil(size_of::<usize>())];
        let list = buf.as_mut_ptr().cast();
        checked(InitializeProcThreadAttributeList(list, 1, 0, &mut size))?;
        let _attributes = Attributes(buf);
        checked(UpdateProcThreadAttribute(
            list,
            0,
            PROC_THREAD_ATTRIBUTE_PSEUDOCONSOLE as usize,
            console.0 as *const _,
            size_of::<HPCON>(),
            null_mut(),
            null(),
        ))?;
        let mut startup = STARTUPINFOEXW::default();
        startup.StartupInfo.cb = size_of::<STARTUPINFOEXW>() as u32;
        startup.StartupInfo.dwFlags = STARTF_USESHOWWINDOW;
        startup.StartupInfo.wShowWindow = 0;
        startup.lpAttributeList = list;
        let flags = EXTENDED_STARTUPINFO_PRESENT
            | CREATE_UNICODE_ENVIRONMENT
            | CREATE_NO_WINDOW
            | CREATE_SUSPENDED;
        let mut info = PROCESS_INFORMATION::default();
        checked(CreateProcessW(
            exe.as_ptr(),
            command.as_mut_ptr(),
            null(),
            null(),
            0,
            flags,
            env.as_ptr().cast(),
            cwd.as_ptr(),
            &startup.StartupInfo,
            &mut info,
        ))?;
        let process = OwnedHandle::from_raw_handle(info.hProcess);
        let _thread = OwnedHandle::from_raw_handle(info.hThread);
        // Fail closed: agy cannot start a hook outside our kill-on-close job.
        if let Err(e) = checked(AssignProcessToJobObject(raw_job, info.hProcess)) {
            TerminateProcess(info.hProcess, 1);
            return Err(e);
        }
        if ResumeThread(info.hThread) == u32::MAX {
            return Err(io::Error::last_os_error());
        }
        Ok((job, process))
    }
}

pub(super) fn refresh(
    exe: &Path,
    cwd: &Path,
    timeout_seconds: f64,
    observed: impl Fn() -> i64,
    stopped: impl Fn() -> bool,
) -> io::Result<bool> {
    let before = observed();
    let (in_read, mut input) = io::pipe()?;
    let (output, out_write) = io::pipe()?;
    let replies = input.try_clone()?;
    let mut hpc = 0;
    // SAFETY: both pipe handles are valid for the duration of console creation.
    let hr = unsafe {
        CreatePseudoConsole(
            COORD { X: 120, Y: 30 },
            in_read.as_raw_handle(),
            out_write.as_raw_handle(),
            0,
            &mut hpc,
        )
    };
    if hr != 0 {
        return Err(io::Error::other("ConPTY unavailable"));
    }
    let console = Console(hpc);
    drop((in_read, out_write));
    // Keep draining during ClosePseudoConsole, including launch failures. EOF ends the reader.
    thread::Builder::new()
        .name("agy-console".into())
        .spawn(move || drain(output, replies))?;
    let (job, process) = spawn(exe, cwd, &console)?;
    let start = Instant::now();
    let timeout = timeout_seconds.max(5.0);
    let mut usage_sent = false;
    let mut refreshed = false;
    while start.elapsed().as_secs_f64() < timeout && !stopped() {
        if observed() > before {
            thread::sleep(Duration::from_millis(1200));
            refreshed = true;
            break;
        }
        if !usage_sent && start.elapsed().as_secs_f64() > timeout - timeout_seconds * 0.5 {
            let _ = input.write_all(b"/usage\r");
            usage_sent = true;
        }
        // SAFETY: process remains open through all waits.
        if unsafe { WaitForSingleObject(process.as_raw_handle(), 350) } != WAIT_TIMEOUT {
            return Ok(observed() > before);
        }
    }
    let _ = input.write_all(b"\x04");
    thread::sleep(Duration::from_millis(250));
    let _ = input.write_all(b"\x04");
    // SAFETY: process is owned. Closing the job terminates lingering descendants.
    unsafe {
        WaitForSingleObject(process.as_raw_handle(), 2500);
        drop(job);
        WaitForSingleObject(process.as_raw_handle(), 1000);
    }
    Ok(refreshed)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn strips_desktop_environment_and_replies_only_to_terminal_queries() {
        let vars = [
            ("A", "1"),
            ("agy_test", "ignore"),
            ("Antigravity_ABC", "ignore"),
        ];
        let block = environment(vars.into_iter().map(|(k, v)| (k.into(), v.into())));
        assert_eq!(
            String::from_utf16(&block).unwrap(),
            "A=1\0TERM=xterm-256color\0\0"
        );
        let mut result = Vec::new();
        drain(&b"arbitrary text\x1b[6n\x1b[c\x1b]11;?"[..], &mut result);
        assert_eq!(
            result,
            b"\x1b[1;1R\x1b[?61;1;6;7;14;21;22;28c\x1b]11;rgb:1010/1414/1c1c\x1b\\"
        );
    }

    #[test]
    fn replies_in_order_at_every_query_split_and_resyncs_on_escape() {
        let queries = b"\x1b]11;?\x07\x1b[c\x1b[6n\x1b[6n\x1b[6\x1b[0c\x1b[66n\x1b[";
        let expected = b"\x1b]11;rgb:1010/1414/1c1c\x1b\\\x1b[?61;1;6;7;14;21;22;28c\
                         \x1b[1;1R\x1b[1;1R\x1b[?61;1;6;7;14;21;22;28c";
        for split in 0..=queries.len() {
            let mut result = Vec::new();
            drain(queries[..split].chain(&queries[split..]), &mut result);
            assert_eq!(result, expected, "split at byte {split}");
        }
    }

    #[test]
    fn hidden_child_exit_does_not_report_a_sample() -> io::Result<()> {
        // Exercise the full suspended launch and job lifecycle without touching agy settings.
        let system = std::path::PathBuf::from(env::var_os("SystemRoot").unwrap()).join("System32");
        assert!(!refresh(
            &system.join("findstr.exe"),
            &system,
            5.0,
            || 0,
            || false
        )?);
        Ok(())
    }
}
