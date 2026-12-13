//! 官方安装器的受控进程树；只接受调用方提供的受信任可执行文件和参数。
use crate::adapters::modpack::{Result, error};
use std::{
    path::Path,
    sync::atomic::{AtomicBool, Ordering},
    time::{Duration, Instant},
};
pub struct ProcessRequest<'a> {
    pub executable: &'a Path,
    pub arguments: &'a [String],
    pub directory: &'a Path,
    pub log: &'a Path,
    pub timeout: Duration,
}
#[cfg(windows)]
pub fn run(request: ProcessRequest<'_>, cancel: &AtomicBool) -> Result<()> {
    use std::{
        fs::OpenOptions,
        os::windows::{ffi::OsStrExt, io::AsRawHandle},
    };
    use windows_sys::Win32::{
        Foundation::{
            CloseHandle, HANDLE, HANDLE_FLAG_INHERIT, SetHandleInformation, WAIT_FAILED,
            WAIT_OBJECT_0,
        },
        System::{
            JobObjects::{
                AssignProcessToJobObject, CreateJobObjectW, JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
                JOBOBJECT_BASIC_ACCOUNTING_INFORMATION, JOBOBJECT_EXTENDED_LIMIT_INFORMATION,
                JobObjectBasicAccountingInformation, JobObjectExtendedLimitInformation,
                QueryInformationJobObject, SetInformationJobObject, TerminateJobObject,
            },
            Threading::{
                CREATE_NO_WINDOW, CREATE_SUSPENDED, CREATE_UNICODE_ENVIRONMENT, CreateProcessW,
                GetExitCodeProcess, PROCESS_INFORMATION, ResumeThread, STARTF_USESTDHANDLES,
                STARTUPINFOW, TerminateProcess, WaitForSingleObject,
            },
        },
    };
    struct Handle(HANDLE);
    impl Drop for Handle {
        fn drop(&mut self) {
            unsafe {
                CloseHandle(self.0);
            }
        }
    }
    let wide = |v: &std::ffi::OsStr| -> Result<Vec<u16>> {
        let mut s: Vec<_> = v.encode_wide().collect();
        if s.contains(&0) {
            return Err(error(
                "invalidPath",
                ui_text!("errors.nullCharacterInProcessArguments"),
            ));
        }
        s.push(0);
        Ok(s)
    };
    let executable = std::fs::canonicalize(request.executable)?;
    let application = wide(executable.as_os_str())?;
    let command = std::iter::once(executable.to_string_lossy().to_string())
        .chain(request.arguments.iter().cloned())
        .map(|a| quote(&a))
        .collect::<Vec<_>>()
        .join(" ");
    let mut command = wide(std::ffi::OsStr::new(&command))?;
    let cwd = wide(request.directory.as_os_str())?;
    let output = OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(true)
        .open(request.log)?;
    let raw = output.as_raw_handle();
    let job = Handle(unsafe { CreateJobObjectW(std::ptr::null(), std::ptr::null()) });
    if job.0.is_null() {
        return Err(error(
            "process",
            ui_text!("errors.cannotCreateInstallerProcessGroup"),
        ));
    }
    let mut limits: JOBOBJECT_EXTENDED_LIMIT_INFORMATION = unsafe { std::mem::zeroed() };
    limits.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
    if unsafe {
        SetInformationJobObject(
            job.0,
            JobObjectExtendedLimitInformation,
            (&limits as *const JOBOBJECT_EXTENDED_LIMIT_INFORMATION).cast(),
            std::mem::size_of_val(&limits) as u32,
        )
    } == 0
    {
        return Err(error(
            "process",
            ui_text!("errors.cannotApplyInstallerProcessProtection"),
        ));
    }
    let mut startup: STARTUPINFOW = unsafe { std::mem::zeroed() };
    startup.cb = std::mem::size_of_val(&startup) as u32;
    startup.dwFlags = STARTF_USESTDHANDLES;
    startup.hStdOutput = raw;
    startup.hStdError = raw;
    let mut info: PROCESS_INFORMATION = unsafe { std::mem::zeroed() };
    // 只继承运行系统所需的环境，避免 Java 注入选项及用户令牌进入安装器。
    let mut environment: Vec<u16> = vec![];
    for key in ["SystemRoot", "WINDIR", "TEMP", "TMP", "PATH"] {
        if let Some(value) = std::env::var_os(key) {
            let mut line = std::ffi::OsString::from(key);
            line.push("=");
            line.push(value);
            environment.extend(line.encode_wide());
            environment.push(0);
        }
    }
    environment.push(0);
    if unsafe { SetHandleInformation(raw, HANDLE_FLAG_INHERIT, HANDLE_FLAG_INHERIT) } == 0 {
        return Err(error(
            "process",
            ui_text!("errors.cannotConfigureInstallerLog"),
        ));
    }
    let created = unsafe {
        CreateProcessW(
            application.as_ptr(),
            command.as_mut_ptr(),
            std::ptr::null(),
            std::ptr::null(),
            1,
            CREATE_NO_WINDOW | CREATE_SUSPENDED | CREATE_UNICODE_ENVIRONMENT,
            environment.as_ptr().cast(),
            cwd.as_ptr(),
            &startup,
            &mut info,
        )
    };
    unsafe {
        SetHandleInformation(raw, HANDLE_FLAG_INHERIT, 0);
    }
    if created == 0 {
        return Err(error(
            "process",
            format!(
                ui_text!("errors.cannotLaunchJavaOrInstaller"),
                reason = std::io::Error::last_os_error()
            ),
        ));
    }
    let process = Handle(info.hProcess);
    let thread = Handle(info.hThread);
    // 挂起创建后先加入 Job，再恢复线程，不给子进程逃离取消控制的窗口。
    if unsafe { AssignProcessToJobObject(job.0, process.0) } == 0 {
        unsafe {
            TerminateProcess(process.0, 1);
            WaitForSingleObject(process.0, 5000);
        }
        return Err(error(
            "process",
            ui_text!("errors.cannotManageInstallerProcessTree"),
        ));
    }
    if unsafe { ResumeThread(thread.0) } == u32::MAX {
        return Err(error("process", ui_text!("errors.cannotResumeInstaller")));
    }
    let started = Instant::now();
    let mut failure = None;
    loop {
        if cancel.load(Ordering::SeqCst) || started.elapsed() > request.timeout {
            failure = Some(if cancel.load(Ordering::SeqCst) {
                error("cancelled", ui_text!("errors.installerCancelled"))
            } else {
                error("processTimeout", ui_text!("errors.installerTimedOut"))
            });
            unsafe {
                TerminateJobObject(job.0, 1);
            }
            break;
        }
        if output.metadata()?.len() > 16 * 1024 * 1024 {
            failure = Some(error(
                "processLogBudget",
                ui_text!("errors.installerLogExceeds16MiB"),
            ));
            unsafe {
                TerminateJobObject(job.0, 1);
            }
            break;
        }
        match unsafe { WaitForSingleObject(process.0, 100) } {
            WAIT_OBJECT_0 => break,
            WAIT_FAILED => {
                failure = Some(error(
                    "process",
                    ui_text!("errors.cannotQueryInstallerStatus"),
                ));
                unsafe {
                    TerminateJobObject(job.0, 1);
                }
                break;
            }
            _ => {}
        }
    }
    let mut exit = 1u32;
    unsafe {
        GetExitCodeProcess(process.0, &mut exit);
    }
    let end = Instant::now() + Duration::from_secs(10);
    loop {
        let mut accounting: JOBOBJECT_BASIC_ACCOUNTING_INFORMATION = unsafe { std::mem::zeroed() };
        let ok = unsafe {
            QueryInformationJobObject(
                job.0,
                JobObjectBasicAccountingInformation,
                (&mut accounting as *mut JOBOBJECT_BASIC_ACCOUNTING_INFORMATION).cast(),
                std::mem::size_of_val(&accounting) as u32,
                std::ptr::null_mut(),
            )
        };
        if ok != 0 && accounting.ActiveProcesses == 0 {
            break;
        }
        unsafe {
            TerminateJobObject(job.0, 1);
        }
        if Instant::now() > end {
            return Err(error(
                "processResidual",
                ui_text!("errors.installerProcessesStillRunningStagingFilesRetained"),
            ));
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    output.sync_all()?;
    if let Some(e) = failure {
        return Err(e);
    }
    if exit != 0 {
        let mut failure = error(
            "installerFailed",
            format!(
                ui_text!("errors.installerExitedWithCodeRetryOrCancel"),
                exit = exit,
                path = request.log.display()
            ),
        );
        failure.retryable = true;
        return Err(failure);
    }
    Ok(())
}
#[cfg(not(windows))]
pub fn run(_: ProcessRequest<'_>, _: &AtomicBool) -> Result<()> {
    Err(error(
        "unsupportedEnvironment",
        ui_text!("errors.modpackInstallationRequiresWindowsX64Detail"),
    ))
}
// 按 Windows argv 规则转义，不经 cmd/PowerShell 拼接执行。
fn quote(value: &str) -> String {
    let mut s = String::from("\"");
    let mut slashes = 0;
    for c in value.chars() {
        if c == '\\' {
            slashes += 1;
            continue;
        }
        if c == '"' {
            s.extend(std::iter::repeat_n('\\', slashes * 2 + 1));
            s.push('"')
        } else {
            s.extend(std::iter::repeat_n('\\', slashes));
            s.push(c)
        }
        slashes = 0;
    }
    s.extend(std::iter::repeat_n('\\', slashes * 2));
    s.push('"');
    s
}
