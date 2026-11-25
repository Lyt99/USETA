use std::ffi::c_void;
use std::io::{Read, Write};
use std::mem::{size_of, zeroed};
use std::os::windows::ffi::OsStrExt;
use std::os::windows::io::{FromRawHandle, RawHandle};
use std::ptr::{null, null_mut};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};
use crate::MAX_RESPONSE;

type Handle = *mut c_void;
#[repr(C)] struct SecurityAttributes { length: u32, descriptor: *mut c_void, inherit: i32 }
#[repr(C)] struct SecurityCapabilities { sid: *mut c_void, capabilities: *mut c_void, count: u32, reserved: u32 }
#[repr(C)] struct StartupInfo { cb: u32, reserved: *mut u16, desktop: *mut u16, title: *mut u16, x: u32, y: u32, x_size: u32, y_size: u32, x_chars: u32, y_chars: u32, fill: u32, flags: u32, show: u16, reserved2: u16, reserved_ptr: *mut u8, stdin: Handle, stdout: Handle, stderr: Handle }
#[repr(C)] struct StartupInfoEx { startup: StartupInfo, attributes: *mut c_void }
#[repr(C)] struct ProcessInformation { process: Handle, thread: Handle, process_id: u32, thread_id: u32 }
#[repr(C)] struct BasicLimit { process_time: i64, job_time: i64, flags: u32, min_working: usize, max_working: usize, active_processes: u32, affinity: usize, priority: u32, scheduling: u32 }
#[repr(C)] struct IoCounters { read_ops: u64, write_ops: u64, other_ops: u64, read_bytes: u64, write_bytes: u64, other_bytes: u64 }
#[repr(C)] struct ExtendedLimit { basic: BasicLimit, io: IoCounters, process_memory: usize, job_memory: usize, peak_process: usize, peak_job: usize }

#[link(name = "kernel32")]
extern "system" {
    fn CreatePipe(read: *mut Handle, write: *mut Handle, attributes: *const SecurityAttributes, size: u32) -> i32;
    fn SetHandleInformation(handle: Handle, mask: u32, flags: u32) -> i32;
    fn CloseHandle(handle: Handle) -> i32;
    fn LocalFree(memory: *mut c_void) -> *mut c_void;
    fn CreateJobObjectW(attributes: *const c_void, name: *const u16) -> Handle;
    fn SetInformationJobObject(job: Handle, class: u32, info: *const c_void, len: u32) -> i32;
    fn AssignProcessToJobObject(job: Handle, process: Handle) -> i32;
    fn TerminateJobObject(job: Handle, code: u32) -> i32;
    fn InitializeProcThreadAttributeList(list: *mut c_void, count: u32, flags: u32, size: *mut usize) -> i32;
    fn UpdateProcThreadAttribute(list: *mut c_void, flags: u32, attr: usize, value: *mut c_void, size: usize, previous: *mut c_void, returned: *mut usize) -> i32;
    fn DeleteProcThreadAttributeList(list: *mut c_void);
    fn CreateProcessW(app: *const u16, command: *mut u16, process_attrs: *const c_void, thread_attrs: *const c_void, inherit: i32, flags: u32, environment: *const c_void, cwd: *const u16, startup: *mut StartupInfo, info: *mut ProcessInformation) -> i32;
    fn ResumeThread(thread: Handle) -> u32;
    fn WaitForSingleObject(handle: Handle, millis: u32) -> u32;
    fn GetExitCodeProcess(process: Handle, code: *mut u32) -> i32;
    fn TerminateProcess(process: Handle, code: u32) -> i32;
}
#[link(name = "userenv")]
extern "system" {
    fn CreateAppContainerProfile(name: *const u16, display: *const u16, description: *const u16, capabilities: *const c_void, count: u32, sid: *mut *mut c_void) -> i32;
    fn DeleteAppContainerProfile(name: *const u16) -> i32;
}
#[link(name = "advapi32")]
extern "system" {
    fn FreeSid(sid: *mut c_void) -> *mut c_void;
    fn ConvertSidToStringSidW(sid: *mut c_void, text: *mut *mut u16) -> i32;
}

fn wide(s: &std::ffi::OsStr) -> Vec<u16> { s.encode_wide().chain(Some(0)).collect() }
fn environment_entry(output: &mut Vec<u16>, name: &str, value: &std::ffi::OsStr) {
    output.extend(name.encode_utf16());
    output.push(b'=' as u16);
    output.extend(value.encode_wide());
    output.push(0);
}
fn error(name: &str) -> String { format!("{name}: {}", std::io::Error::last_os_error()) }
fn check(ok: i32, name: &str) -> Result<(), String> { if ok == 0 { Err(error(name)) } else { Ok(()) } }
struct Owned(Handle);
impl Drop for Owned { fn drop(&mut self) { if !self.0.is_null() { unsafe { CloseHandle(self.0); } } } }
impl Owned { fn into_file(mut self) -> std::fs::File { let h = self.0; self.0 = null_mut(); unsafe { std::fs::File::from_raw_handle(h as RawHandle) } } }
struct Profile { name: Vec<u16>, sid: *mut c_void }
impl Drop for Profile { fn drop(&mut self) { unsafe { FreeSid(self.sid); DeleteAppContainerProfile(self.name.as_ptr()); } } }
struct Attributes(*mut c_void);
impl Drop for Attributes { fn drop(&mut self) { unsafe { DeleteProcThreadAttributeList(self.0); } } }
struct ProcessGuard(Handle);
impl Drop for ProcessGuard { fn drop(&mut self) { unsafe { TerminateProcess(self.0, 125); } } }
static NEXT: AtomicU64 = AtomicU64::new(0);

fn pipe() -> Result<(Owned, Owned), String> {
    let mut r = null_mut(); let mut w = null_mut();
    let attrs = SecurityAttributes { length: size_of::<SecurityAttributes>() as u32, descriptor: null_mut(), inherit: 1 };
    unsafe { check(CreatePipe(&mut r, &mut w, &attrs, 0), "CreatePipe")?; }
    Ok((Owned(r), Owned(w)))
}

fn grant_worker_read(directory: &std::path::Path, sid: *mut c_void, system_root: &std::ffi::OsStr) -> Result<(), String> {
    let mut text = null_mut();
    unsafe { check(ConvertSidToStringSidW(sid, &mut text), "ConvertSidToStringSidW")?; }
    let mut len = 0;
    unsafe { while *text.add(len) != 0 { len += 1; } }
    let sid_string = String::from_utf16_lossy(unsafe { std::slice::from_raw_parts(text, len) });
    unsafe { LocalFree(text.cast()); }
    let status = std::process::Command::new(std::path::Path::new(system_root).join("System32").join("icacls.exe"))
        .arg(directory)
        .arg("/grant")
        .arg(format!("*{sid_string}:(OI)(CI)RX"))
        .arg("/T")
        .arg("/C")
        .env_clear()
        .env("SystemRoot", system_root)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status().map_err(|e| format!("grant sandbox worker access: {e}"))?;
    if !status.success() { return Err(format!("grant sandbox worker access failed: {status}")); }
    Ok(())
}

pub fn execute(request: Vec<u8>) -> Result<Vec<u8>, String> {
    let exe = std::env::current_exe().map_err(|e| format!("host executable path: {e}"))?;
    let dir = exe.parent().ok_or("host executable has no parent directory")?;
    let worker = dir.join("plugin-sandbox-worker.exe");
    if !worker.is_file() { return Err(format!("sandbox worker missing: {}", worker.display())); }
    let temp = tempfile::Builder::new().prefix("evolving-todo-sandbox-").tempdir().map_err(|e| format!("sandbox temporary directory: {e}"))?;
    let isolated_worker = temp.path().join("plugin-sandbox-worker.exe");
    std::fs::copy(&worker, &isolated_worker).map_err(|e| format!("copy sandbox worker: {e}"))?;
    let system_root = std::env::var_os("SystemRoot").or_else(|| std::env::var_os("WINDIR")).ok_or("SystemRoot is unavailable")?;
    let system_drive = std::env::var_os("SystemDrive").ok_or("SystemDrive is unavailable")?;
    let app = wide(isolated_worker.as_os_str());
    let cwd = wide(temp.path().as_os_str());
    let mut command = Vec::with_capacity(app.len() + 2);
    command.push(b'"' as u16);
    command.extend_from_slice(&app[..app.len() - 1]);
    command.extend_from_slice(&[b'"' as u16, 0]);
    let name = format!("TodoSandbox-{}-{}-{}", std::process::id(), SystemTime::now().duration_since(UNIX_EPOCH).map_err(|e| e.to_string())?.as_nanos(), NEXT.fetch_add(1, Ordering::Relaxed));
    let name = wide(std::ffi::OsStr::new(&name));
    let mut sid = null_mut();
    let hr = unsafe { CreateAppContainerProfile(name.as_ptr(), name.as_ptr(), name.as_ptr(), null(), 0, &mut sid) };
    if hr != 0 || sid.is_null() { return Err(format!("CreateAppContainerProfile failed: HRESULT 0x{:08X}", hr as u32)); }
    let profile = Profile { name, sid };
    grant_worker_read(temp.path(), profile.sid, &system_root)?;
    let job = Owned(unsafe { CreateJobObjectW(null(), null()) });
    if job.0.is_null() { return Err(error("CreateJobObject")); }
    let mut limits: ExtendedLimit = unsafe { zeroed() };
    // Kill-on-close, one process, 256 MiB per process, two seconds CPU.
    limits.basic.flags = 0x2000 | 0x100 | 0x8 | 0x2;
    limits.basic.active_processes = 1;
    limits.basic.process_time = 20_000_000;
    limits.process_memory = 256 * 1024 * 1024;
    unsafe { check(SetInformationJobObject(job.0, 9, &limits as *const _ as *const c_void, size_of::<ExtendedLimit>() as u32), "SetInformationJobObject")?; }
    let (child_in, parent_in) = pipe()?;
    let (parent_out, child_out) = pipe()?;
    unsafe {
        check(SetHandleInformation(parent_in.0, 1, 0), "protect input handle")?;
        check(SetHandleInformation(parent_out.0, 1, 0), "protect output handle")?;
    }
    let mut size = 0usize;
    unsafe { InitializeProcThreadAttributeList(null_mut(), 3, 0, &mut size); }
    if size == 0 { return Err(error("attribute list size")); }
    let mut storage = vec![0usize; (size + size_of::<usize>() - 1) / size_of::<usize>()];
    let list = storage.as_mut_ptr() as *mut c_void;
    unsafe { check(InitializeProcThreadAttributeList(list, 3, 0, &mut size), "InitializeProcThreadAttributeList")?; }
    let _attributes = Attributes(list);
    let mut caps = SecurityCapabilities { sid: profile.sid, capabilities: null_mut(), count: 0, reserved: 0 };
    let mut policy: u32 = 1;
    let mut handles = [child_in.0, child_out.0];
    unsafe {
        check(UpdateProcThreadAttribute(list, 0, 0x20009, &mut caps as *mut _ as *mut c_void, size_of::<SecurityCapabilities>(), null_mut(), null_mut()), "AppContainer attribute")?;
        check(UpdateProcThreadAttribute(list, 0, 0x2000e, &mut policy as *mut _ as *mut c_void, size_of::<u32>(), null_mut(), null_mut()), "child process policy")?;
        check(UpdateProcThreadAttribute(list, 0, 0x20002, handles.as_mut_ptr() as *mut c_void, size_of::<[Handle; 2]>(), null_mut(), null_mut()), "handle allowlist")?;
    }
    let mut startup: StartupInfoEx = unsafe { zeroed() };
    startup.startup.cb = size_of::<StartupInfoEx>() as u32;
    startup.startup.flags = 0x100;
    startup.startup.stdin = child_in.0; startup.startup.stdout = child_out.0; startup.startup.stderr = child_out.0;
    startup.attributes = list;
    let mut info: ProcessInformation = unsafe { zeroed() };
    // Windows needs profile-related variables to create an AppContainer. Pass
    // only explicit OS paths and a disposable profile, never the host environment.
    let synthetic = temp.path().join("profile");
    let roaming = synthetic.join("AppData").join("Roaming");
    let local = synthetic.join("AppData").join("Local");
    std::fs::create_dir_all(&roaming).map_err(|e| format!("sandbox profile: {e}"))?;
    std::fs::create_dir_all(&local).map_err(|e| format!("sandbox profile: {e}"))?;
    let mut environment = Vec::new();
    for (key, value) in [
        ("APPDATA", roaming.as_os_str()),
        ("LOCALAPPDATA", local.as_os_str()),
        ("SystemDrive", system_drive.as_os_str()),
        ("SystemRoot", system_root.as_os_str()),
        ("TEMP", temp.path().as_os_str()),
        ("TMP", temp.path().as_os_str()),
        ("USERDOMAIN", std::ffi::OsStr::new("sandbox")),
        ("USERNAME", std::ffi::OsStr::new("sandbox")),
        ("USERPROFILE", synthetic.as_os_str()),
        ("WINDIR", system_root.as_os_str()),
    ] {
        environment_entry(&mut environment, key, value);
    }
    environment.push(0);
    unsafe { check(CreateProcessW(app.as_ptr(), command.as_mut_ptr(), null(), null(), 1, 0x4 | 0x80000 | 0x400, environment.as_ptr() as *const c_void, cwd.as_ptr(), &mut startup.startup, &mut info), "CreateProcess AppContainer")?; }
    let process = Owned(info.process); let thread = Owned(info.thread);
    let _guard = ProcessGuard(process.0);
    unsafe {
        check(AssignProcessToJobObject(job.0, process.0), "AssignProcessToJobObject")?;
        if ResumeThread(thread.0) == u32::MAX { return Err(error("ResumeThread")); }
    }
    drop(child_in); drop(child_out);
    let mut input = parent_in.into_file();
    let output = parent_out.into_file();
    let writer = std::thread::spawn(move || input.write_all(&request));
    let reader = std::thread::spawn(move || { let mut bytes = Vec::new(); output.take((MAX_RESPONSE + 1) as u64).read_to_end(&mut bytes).map(|_| bytes) });
    let wait = unsafe { WaitForSingleObject(process.0, 5000) };
    if wait != 0 {
        let reason = if wait == 258 { "sandbox timeout".to_owned() } else { error("WaitForSingleObject") };
        if unsafe { TerminateJobObject(job.0, 124) } == 0 {
            return Err(format!("{reason}; {}", error("TerminateJobObject")));
        }
        if unsafe { WaitForSingleObject(process.0, 5000) } != 0 {
            return Err(format!("{reason}; worker did not terminate"));
        }
        let _ = writer.join(); let _ = reader.join();
        return Err(reason);
    }
    let mut exit = 0;
    unsafe { check(GetExitCodeProcess(process.0, &mut exit), "GetExitCodeProcess")?; }
    let write_result = writer.join().map_err(|_| "request writer panicked")?;
    let output = reader.join().map_err(|_| "response reader panicked")?.map_err(|e| format!("reading worker response: {e}"))?;
    if output.len() > MAX_RESPONSE { return Err("worker response exceeds limit".into()); }
    if exit != 0 { return Err(format!("sandbox worker exited with status 0x{exit:08X} (resource limit or process failure)")); }
    write_result.map_err(|e| format!("writing worker request: {e}"))?;
    Ok(output)
}

