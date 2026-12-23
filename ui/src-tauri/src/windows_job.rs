//! Own the engine and all its proxy workers, including if the GUI crashes.
use std::{io, os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle}, process::Child};
use windows_sys::Win32::System::JobObjects::*;

pub fn attach(child: &Child) -> io::Result<OwnedHandle> {
    // SAFETY: the unnamed job is owned exactly once. Both handles outlive the calls.
    unsafe {
        let handle = CreateJobObjectW(std::ptr::null(), std::ptr::null());
        if handle.is_null() {
            return Err(io::Error::last_os_error());
        }
        let job = OwnedHandle::from_raw_handle(handle);
        let mut info: JOBOBJECT_EXTENDED_LIMIT_INFORMATION = std::mem::zeroed();
        info.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
        if SetInformationJobObject(handle, JobObjectExtendedLimitInformation,
            (&info as *const JOBOBJECT_EXTENDED_LIMIT_INFORMATION).cast(),
            std::mem::size_of_val(&info) as u32) == 0
            || AssignProcessToJobObject(handle, child.as_raw_handle()) == 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(job)
    }
}
