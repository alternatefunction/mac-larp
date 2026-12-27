// Copyright (c) 2026 alternatefunction. All rights reserved. See LICENSE.
//! Starting with Windows. A task starts right when somebody signs in, while Windows holds back what is in its list of
//! startup apps, for half a minute and more. That list is what is left where no task can be made. Never both: a second
//! start opens the settings.
use crate::{config, win};
use std::time::{Duration, Instant};
use windows::Win32::System::Com::{CLSCTX_INPROC_SERVER, CoCreateInstance};
use windows::Win32::System::TaskScheduler::*;
use windows::Win32::System::Variant::VARIANT;
use windows::core::{BSTR, Result};

/// Tells that it was the task that started us.
pub const ARG: &str = "--login";

fn user() -> String {
    let v = |n| std::env::var(n).unwrap_or_default();
    format!("{}\\{}", v("USERDOMAIN"), v("USERNAME"))
}
/// Tasks belong to the PC, so everybody has one of their own. The installer knows this name too.
fn name() -> String {
    format!("mac larp ({})", std::env::var("USERNAME").unwrap_or_default())
}
fn escaped(s: &str) -> String {
    s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;")
}
fn task(exe: &str, user: &str) -> String {
    let (exe, user) = (escaped(exe), escaped(user));
    // 1 is the most without administrator rights, for the time in which everything starts at once.
    format!(
        r#"<Task version="1.2" xmlns="http://schemas.microsoft.com/windows/2004/02/mit/task">
<Triggers><LogonTrigger><UserId>{user}</UserId></LogonTrigger></Triggers>
<Principals><Principal id="me"><UserId>{user}</UserId><LogonType>InteractiveToken</LogonType><RunLevel>LeastPrivilege</RunLevel></Principal></Principals>
<Settings><MultipleInstancesPolicy>IgnoreNew</MultipleInstancesPolicy><DisallowStartIfOnBatteries>false</DisallowStartIfOnBatteries><StopIfGoingOnBatteries>false</StopIfGoingOnBatteries><ExecutionTimeLimit>PT0S</ExecutionTimeLimit><Priority>1</Priority></Settings>
<Actions Context="me"><Exec><Command>{exe}</Command><Arguments>{ARG}</Arguments></Exec></Actions>
</Task>"#
    )
}
fn folder() -> Result<ITaskFolder> {
    win::com_init();
    let none = VARIANT::default();
    unsafe {
        let s: ITaskService = CoCreateInstance(&TaskScheduler, None, CLSCTX_INPROC_SERVER)?;
        s.Connect(&none, &none, &none, &none)?;
        s.GetFolder(&BSTR::from("\\"))
    }
}
fn has_task() -> bool {
    folder().is_ok_and(|f| unsafe { f.GetTask(&BSTR::from(name())) }.is_ok())
}
fn make_task() -> Result<()> {
    let exe = std::env::current_exe().unwrap_or_default();
    let xml = BSTR::from(task(&exe.to_string_lossy(), &user()));
    let none = VARIANT::default();
    unsafe {
        folder()?.RegisterTask(
            &BSTR::from(name()),
            &xml,
            TASK_CREATE_OR_UPDATE.0,
            &none,
            &none,
            TASK_LOGON_INTERACTIVE_TOKEN,
            &none,
        )?;
    }
    Ok(())
}

pub fn on() -> bool {
    win::in_startup_list().is_some() || win::AWAY == 0 && has_task()
}
pub fn set(on: bool) {
    if win::AWAY != 0 {
        return println!("would open at login: {on}");
    }
    if !on {
        if let Ok(f) = folder() {
            let _ = unsafe { f.DeleteTask(&BSTR::from(name()), 0) };
        }
        return win::list_at_startup(false);
    }
    match make_task() {
        Ok(()) => win::list_at_startup(false),
        Err(e) => {
            config::log(&format!(
                "no task for starting with Windows, so the usual list has to do: {e}"
            ));
            win::list_at_startup(true);
        }
    }
}
/// The installer only knows the list, and so did we until 0.7. A copy that somebody tries out leaves it alone.
pub fn from_the_list() {
    let me = std::env::current_exe().unwrap_or_default();
    let listed =
        win::in_startup_list().is_some_and(|v| v.trim_matches('"').eq_ignore_ascii_case(&me.to_string_lossy()));
    if listed {
        std::thread::spawn(|| set(true));
    }
}
/// So early Explorer may not be there yet, and what we ask of it would get lost.
pub fn wait_for_the_desktop() {
    let start = Instant::now();
    while (win::taskbar().is_none() || win::desktop().is_none()) && start.elapsed() < Duration::from_secs(30) {
        std::thread::sleep(Duration::from_millis(50));
    }
    config::log(&format!(
        "started at login; the desktop came after {} ms",
        start.elapsed().as_millis()
    ));
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn the_task_names_the_program_and_the_user() {
        let t = task(r"C:\Tom & Co\maclarp.exe", r"PC\tom");
        assert!(t.contains(r"<Command>C:\Tom &amp; Co\maclarp.exe</Command><Arguments>--login</Arguments>"));
        assert_eq!(t.matches(r"<UserId>PC\tom</UserId>").count(), 2);
    }
}
