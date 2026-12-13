use std::{fs::File, io, path::Path};

#[cfg(windows)]
mod windows {
    use std::{
        collections::HashSet,
        fs::{File, OpenOptions},
        io,
        marker::PhantomData,
        os::windows::{ffi::OsStrExt, fs::OpenOptionsExt, io::AsRawHandle},
        path::Path,
        rc::Rc,
        sync::{Mutex, OnceLock},
    };
    use windows_sys::Win32::{
        Foundation::{CloseHandle, HANDLE, WAIT_ABANDONED, WAIT_OBJECT_0, WAIT_TIMEOUT},
        Storage::FileSystem::{
            BY_HANDLE_FILE_INFORMATION, FILE_ATTRIBUTE_REPARSE_POINT, FILE_BASIC_INFO,
            FILE_FLAG_BACKUP_SEMANTICS, FILE_FLAG_OPEN_REPARSE_POINT, FILE_SHARE_READ,
            FILE_SHARE_WRITE, FileBasicInfo, GetDiskFreeSpaceExW, GetFileInformationByHandle,
            GetFileInformationByHandleEx, MoveFileW, ReplaceFileW,
        },
        System::Threading::{CreateMutexW, ReleaseMutex, WaitForSingleObject},
    };

    pub(crate) fn wide(path: &Path) -> io::Result<Vec<u16>> {
        let value: Vec<_> = path.as_os_str().encode_wide().collect();
        if value.contains(&0) {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                ui_text!("errors.nullCharacterInPath"),
            ));
        }
        Ok(value.into_iter().chain([0]).collect())
    }

    pub(crate) fn information(file: &File) -> io::Result<BY_HANDLE_FILE_INFORMATION> {
        let mut info = BY_HANDLE_FILE_INFORMATION::default();
        // 文件句柄在调用期间有效，系统只写入已分配的结构体。
        if unsafe { GetFileInformationByHandle(file.as_raw_handle(), &mut info) } == 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(info)
    }

    pub(crate) fn identity(file: &File) -> io::Result<String> {
        let info = information(file)?;
        Ok(format!(
            "{:08x}-{:08x}{:08x}",
            info.dwVolumeSerialNumber, info.nFileIndexHigh, info.nFileIndexLow
        ))
    }

    pub(crate) fn file_change_time(file: &File) -> Option<i64> {
        let mut info = FILE_BASIC_INFO::default();
        // 同时核对内容修改和文件元数据变化，避免复用已过期的发布检查。
        let ok = unsafe {
            GetFileInformationByHandleEx(
                file.as_raw_handle(),
                FileBasicInfo,
                (&mut info as *mut FILE_BASIC_INFO).cast(),
                std::mem::size_of::<FILE_BASIC_INFO>() as u32,
            )
        };
        (ok != 0 && info.ChangeTime != 0).then_some(info.ChangeTime)
    }

    pub(crate) fn directory_guard(path: &Path) -> io::Result<File> {
        // 不共享 DELETE，写入期间目录不能被改名或替换成指向其他位置的入口。
        let file = OpenOptions::new()
            .read(true)
            .share_mode(FILE_SHARE_READ | FILE_SHARE_WRITE)
            .custom_flags(FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT)
            .open(path)?;
        let info = information(&file)?;
        if info.dwFileAttributes & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                ui_text!("errors.folderContainsReparsePoints"),
            ));
        }
        Ok(file)
    }

    pub(crate) fn regular_file(file: &File) -> io::Result<bool> {
        let info = information(file)?;
        Ok(info.dwFileAttributes & FILE_ATTRIBUTE_REPARSE_POINT == 0 && info.nNumberOfLinks == 1)
    }

    pub(crate) fn rename_new(source: &Path, target: &Path) -> io::Result<()> {
        let source = wide(source)?;
        let target = wide(target)?;
        // 同一卷内改名，目标已存在时由系统拒绝覆盖。
        if unsafe { MoveFileW(source.as_ptr(), target.as_ptr()) } == 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(())
    }

    // 所有便携副本使用物理目录身份创建同一个系统互斥对象。
    pub(crate) struct DirectoryMutex {
        handle: HANDLE,
        _thread_owner: PhantomData<Rc<()>>,
        _local: LocalLease,
    }

    static LOCAL_OWNERS: OnceLock<Mutex<HashSet<String>>> = OnceLock::new();
    struct LocalLease {
        name: String,
    }
    impl Drop for LocalLease {
        fn drop(&mut self) {
            LOCAL_OWNERS
                .get_or_init(Mutex::default)
                .lock()
                .unwrap_or_else(|error| error.into_inner())
                .remove(&self.name);
        }
    }

    impl DirectoryMutex {
        pub(crate) fn acquire(namespace: &str, identity: &str) -> io::Result<Self> {
            let key = format!("Global\\MMCM.{namespace}.{identity}");
            if !LOCAL_OWNERS
                .get_or_init(Mutex::default)
                .lock()
                .unwrap_or_else(|error| error.into_inner())
                .insert(key.clone())
            {
                return Err(io::Error::new(
                    io::ErrorKind::WouldBlock,
                    ui_text!("errors.taskAlreadyActiveInThisFolder"),
                ));
            }
            let local = LocalLease { name: key.clone() };
            let name: Vec<u16> = format!("{key}\0").encode_utf16().collect();
            // 不继承句柄，不设置初始所有权，统一通过等待结果确认取得互斥。
            let handle = unsafe { CreateMutexW(std::ptr::null(), 0, name.as_ptr()) };
            if handle.is_null() {
                return Err(io::Error::last_os_error());
            }
            let result = unsafe { WaitForSingleObject(handle, 0) };
            if result == WAIT_OBJECT_0 || result == WAIT_ABANDONED {
                return Ok(Self {
                    handle,
                    _thread_owner: PhantomData,
                    _local: local,
                });
            }
            let error = if result == WAIT_TIMEOUT {
                io::Error::new(
                    io::ErrorKind::WouldBlock,
                    ui_text!("errors.anotherTaskIsUsingThisFolder"),
                )
            } else {
                io::Error::last_os_error()
            };
            unsafe {
                CloseHandle(handle);
            }
            Err(error)
        }
    }

    impl Drop for DirectoryMutex {
        fn drop(&mut self) {
            // 互斥仅在创建它的线程内持有和释放；类型禁止跨线程移动。
            unsafe {
                ReleaseMutex(self.handle);
                CloseHandle(self.handle);
            }
        }
    }

    pub(crate) fn available_space(directory: &Path) -> io::Result<u64> {
        let path = wide(directory)?;
        let mut available = 0;
        if unsafe {
            GetDiskFreeSpaceExW(
                path.as_ptr(),
                &mut available,
                std::ptr::null_mut(),
                std::ptr::null_mut(),
            )
        } == 0
        {
            return Err(io::Error::last_os_error());
        }
        Ok(available)
    }

    pub(crate) fn replace(target: &Path, staged: &Path) -> io::Result<()> {
        let target = wide(target)?;
        let staged = wide(staged)?;
        // 不忽略 ACL/流合并错误；失败后由操作日志与实际哈希判断恢复状态。
        if unsafe {
            ReplaceFileW(
                target.as_ptr(),
                staged.as_ptr(),
                std::ptr::null(),
                0,
                std::ptr::null(),
                std::ptr::null(),
            )
        } == 0
        {
            return Err(io::Error::last_os_error());
        }
        Ok(())
    }

    pub(crate) fn install_new(target: &Path, staged: &Path) -> io::Result<()> {
        use windows_sys::Win32::Storage::FileSystem::{MOVEFILE_WRITE_THROUGH, MoveFileExW};
        let target = wide(target)?;
        let staged = wide(staged)?;
        // 不设置覆盖标志，目标在预检后被外部创建时保持其原件。
        if unsafe { MoveFileExW(staged.as_ptr(), target.as_ptr(), MOVEFILE_WRITE_THROUGH) } == 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(())
    }

    pub(crate) fn delete_open(file: &File) -> io::Result<()> {
        use windows_sys::Win32::Storage::FileSystem::{
            FILE_DISPOSITION_INFO, FileDispositionInfo, SetFileInformationByHandle,
        };
        let info = FILE_DISPOSITION_INFO { DeleteFile: true };
        if unsafe {
            SetFileInformationByHandle(
                file.as_raw_handle(),
                FileDispositionInfo,
                (&info as *const FILE_DISPOSITION_INFO).cast(),
                std::mem::size_of::<FILE_DISPOSITION_INFO>() as u32,
            )
        } == 0
        {
            return Err(io::Error::last_os_error());
        }
        Ok(())
    }
}

#[cfg(windows)]
pub(crate) use windows::{
    DirectoryMutex, available_space, delete_open, directory_guard, file_change_time, identity,
    install_new, regular_file, rename_new, replace,
};

// 本阶段只开放 Windows 写入，其他平台后续实现对应的文件语义。
#[cfg(not(windows))]
mod unsupported {
    use super::*;
    fn error() -> io::Error {
        io::Error::new(
            io::ErrorKind::Unsupported,
            ui_text!("errors.transactionsRequireWindows"),
        )
    }
    pub(crate) struct DirectoryMutex;
    impl DirectoryMutex {
        pub(crate) fn acquire(_: &str, _: &str) -> io::Result<Self> {
            Err(error())
        }
    }
    pub(crate) fn directory_guard(_: &Path) -> io::Result<File> {
        Err(error())
    }
    pub(crate) fn identity(_: &File) -> io::Result<String> {
        Err(error())
    }
    pub(crate) fn file_change_time(_: &File) -> Option<i64> {
        None
    }
    pub(crate) fn regular_file(_: &File) -> io::Result<bool> {
        Err(error())
    }
    pub(crate) fn available_space(_: &Path) -> io::Result<u64> {
        Err(error())
    }
    pub(crate) fn replace(_: &Path, _: &Path) -> io::Result<()> {
        Err(error())
    }
    pub(crate) fn install_new(_: &Path, _: &Path) -> io::Result<()> {
        Err(error())
    }
    pub(crate) fn rename_new(_: &Path, _: &Path) -> io::Result<()> {
        Err(io::Error::new(
            io::ErrorKind::Unsupported,
            ui_text!("errors.windowsOnly"),
        ))
    }
    pub(crate) fn delete_open(_: &File) -> io::Result<()> {
        Err(error())
    }
}
#[cfg(not(windows))]
pub(crate) use unsupported::*;

pub(crate) fn data_mutex(directory: &Path) -> io::Result<(File, DirectoryMutex)> {
    let guard = directory_guard(directory)?;
    let identity = identity(&guard)?;
    Ok((guard, DirectoryMutex::acquire("Data", &identity)?))
}
