use anyhow::{Result, ensure};
use std::{env, io, ptr::null_mut};
use windows_sys::{
    Win32::{Foundation::*, System::Registry::*},
    core::w,
};

#[derive(Clone, Copy, clap::ValueEnum)]
pub enum Action {
    On,
    Off,
    Status,
}

const KEY: *const u16 = w!("Software\\Microsoft\\Windows\\CurrentVersion\\Run");
const VALUE: *const u16 = w!("ManaMoe");

fn checked(code: u32) -> Result<()> {
    if code != ERROR_SUCCESS {
        return Err(io::Error::from_raw_os_error(code as i32).into());
    }
    Ok(())
}

fn read() -> Result<Option<String>> {
    let mut data = vec![0u16; 32768];
    let mut size = (data.len() * 2) as u32;
    // SAFETY: byte count spans the allocated UTF-16 buffer.
    let code = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            KEY,
            VALUE,
            RRF_RT_REG_SZ,
            null_mut(),
            data.as_mut_ptr().cast(),
            &mut size,
        )
    };
    if code == ERROR_FILE_NOT_FOUND {
        return Ok(None);
    }
    checked(code)?;
    Ok(Some(
        String::from_utf16(&data[..size as usize / 2])?
            .trim_end_matches('\0')
            .into(),
    ))
}

pub fn enabled() -> Result<bool> {
    Ok(read()?.is_some())
}

fn target() -> Result<String> {
    let path = env::current_exe()?;
    let cmd = format!(
        "\"{}\" run",
        path.to_str()
            .ok_or_else(|| anyhow::anyhow!("invalid exe path"))?
    );
    ensure!(
        cmd.encode_utf16().count() <= 260,
        "Run command exceeds 260 characters"
    );
    Ok(cmd)
}

fn write(command: &str) -> Result<()> {
    let data: Vec<_> = command.encode_utf16().chain([0]).collect();
    // SAFETY: the registry copies the terminated string synchronously.
    checked(unsafe {
        RegSetKeyValueW(
            HKEY_CURRENT_USER,
            KEY,
            VALUE,
            REG_SZ,
            data.as_ptr().cast(),
            (data.len() * 2) as u32,
        )
    })
}

pub fn set(on: bool) -> Result<()> {
    if on {
        write(&target()?)
    } else {
        let code = unsafe { RegDeleteKeyValueW(HKEY_CURRENT_USER, KEY, VALUE) };
        if code == ERROR_FILE_NOT_FOUND {
            return Ok(());
        }
        checked(code)
    }
}

fn reconcile(
    current: Option<String>,
    expected: &str,
    save: impl FnOnce(&str) -> Result<()>,
) -> Result<bool> {
    if current.is_some_and(|cmd| !cmd.eq_ignore_ascii_case(expected)) {
        save(expected)?;
        return Ok(true);
    }
    Ok(false)
}

pub fn repair() -> Result<bool> {
    reconcile(read()?, &target()?, write)
}

pub fn cli(action: Action) -> Result<()> {
    match action {
        Action::On => set(true)?,
        Action::Off => set(false)?,
        Action::Status => (),
    }
    println!("{}", if enabled()? { "on" } else { "off" });
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn repairs_only_enabled_stale_entry() {
        let expected = r#""C:\new folder\mana-moe.exe" run"#;
        for (current, changed) in [(None, false), (Some(expected), false), (Some("old"), true)] {
            let mut fake = None;
            assert_eq!(
                reconcile(current.map(str::to_owned), expected, |cmd| {
                    fake = Some(cmd.to_owned());
                    Ok(())
                })
                .unwrap(),
                changed
            );
            assert_eq!(fake.as_deref(), changed.then_some(expected));
        }
    }
}
