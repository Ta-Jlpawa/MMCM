use crate::storage::GameDirectory;
use serde::Deserialize;
use std::{
    io::Read,
    process::{Command, Stdio},
    time::{Duration, Instant},
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ActivityStatus {
    Idle,
    Running,
    Unknown,
}

#[derive(Deserialize)]
struct JavaProcess {
    #[serde(rename = "CommandLine")]
    command_line: Option<String>,
}

// 只在内存检查 Java 命令行，不向日志、数据库或前端输出可能包含账号参数的原文。
pub fn inspect(root: &GameDirectory) -> ActivityStatus {
    #[cfg(not(windows))]
    {
        let _ = root;
        return ActivityStatus::Unknown;
    }
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        let Some(windows_root) = std::env::var_os("WINDIR") else {
            return ActivityStatus::Unknown;
        };
        let executable = std::path::PathBuf::from(windows_root)
            .join("System32/WindowsPowerShell/v1.0/powershell.exe");
        let mut child = match Command::new(executable).creation_flags(0x08000000).args(["-NoProfile", "-NonInteractive", "-Command", "$ErrorActionPreference='Stop'; [Console]::OutputEncoding=[System.Text.UTF8Encoding]::new(); Get-CimInstance Win32_Process -Filter \"Name='java.exe' OR Name='javaw.exe'\" | Select-Object CommandLine | ConvertTo-Json -Compress"]).stdout(Stdio::piped()).stderr(Stdio::null()).spawn() {
            Ok(child) => child, Err(_) => return ActivityStatus::Unknown,
        };
        let stdout = child.stdout.take().expect("已配置输出管道");
        let reader = std::thread::spawn(move || {
            let mut bytes = Vec::new();
            stdout
                .take(1024 * 1024 + 1)
                .read_to_end(&mut bytes)
                .map(|_| bytes)
        });
        let start = Instant::now();
        let success = loop {
            match child.try_wait() {
                Ok(Some(status)) => break status.success(),
                Ok(None) if start.elapsed() < Duration::from_secs(4) => {
                    std::thread::sleep(Duration::from_millis(20))
                }
                _ => {
                    let _ = child.kill();
                    let _ = child.wait();
                    break false;
                }
            }
        };
        let Ok(Ok(bytes)) = reader.join() else {
            return ActivityStatus::Unknown;
        };
        if !success || bytes.len() > 1024 * 1024 {
            return ActivityStatus::Unknown;
        }
        let Ok(text) = std::str::from_utf8(&bytes) else {
            return ActivityStatus::Unknown;
        };
        if text.trim().is_empty() {
            return ActivityStatus::Idle;
        }
        let processes = serde_json::from_str::<Vec<JavaProcess>>(text)
            .or_else(|_| serde_json::from_str::<JavaProcess>(text).map(|p| vec![p]));
        let Ok(processes) = processes else {
            return ActivityStatus::Unknown;
        };
        if processes.is_empty() {
            return ActivityStatus::Idle;
        }
        let root_text = root
            .path()
            .to_string_lossy()
            .trim_start_matches("\\\\?\\")
            .replace('\\', "/")
            .to_lowercase();
        for process in processes {
            let Some(command) = process.command_line else {
                continue;
            };
            let command = command.replace('\\', "/").to_lowercase();
            // 明确 gameDir 或指向根目录子路径的启动参数作为关联证据。
            if command.contains(&format!("{root_text}/"))
                || (command.contains("--gamedir")
                    && (command.contains(&format!("{root_text}\""))
                        || command.ends_with(&root_text)
                        || command.contains(&format!("{root_text} "))))
            {
                return ActivityStatus::Running;
            }
        }
        ActivityStatus::Unknown
    }
}
