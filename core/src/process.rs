//! GameProcess: detect whether Among Us is running and spawn a built launch
//! spec. The per-runtime launch invocation is built in `compat` (Among Us is a
//! Windows build, so off Windows it runs under Proton/Wine/CrossOver); this
//! module stays a thin OS-bound layer.
//!
//! All file mutations must be gated on the game NOT running (file locks), so
//! callers check `is_running()` before installing/launching.

use std::ffi::{OsStr, OsString};
use std::io;
#[cfg(unix)]
use std::os::unix::process::CommandExt;
#[cfg(windows)]
use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle, RawHandle};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
#[cfg(any(not(windows), test))]
use std::time::{Duration, Instant};

pub const GAME_EXE: &str = "Among Us.exe";

/// Construct a background child process without allocating a console window on
/// Windows. Use `interactive_command` for helpers that require user input.
pub fn command<S: AsRef<OsStr>>(program: S) -> Command {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        let mut command = Command::new(program);
        command.creation_flags(CREATE_NO_WINDOW);
        command
    }
    #[cfg(not(windows))]
    {
        Command::new(program)
    }
}

/// Construct an interactive child process with inherited standard streams.
/// Windows gets a dedicated visible console so GUI parents cannot hide prompts.
pub fn interactive_command<S: AsRef<OsStr>>(program: S) -> Command {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NEW_CONSOLE: u32 = 0x0000_0010;
        let mut command = Command::new(program);
        command.creation_flags(CREATE_NEW_CONSOLE);
        command
    }
    #[cfg(not(windows))]
    {
        Command::new(program)
    }
}

#[cfg(windows)]
fn win32_conventional_path(path: &std::path::Path) -> PathBuf {
    use std::os::windows::ffi::{OsStrExt, OsStringExt};

    let wide: Vec<u16> = path.as_os_str().encode_wide().collect();
    let verbatim = [
        u16::from(b'\\'),
        u16::from(b'\\'),
        u16::from(b'?'),
        u16::from(b'\\'),
    ];
    if !wide.starts_with(&verbatim) {
        return path.to_path_buf();
    }
    let unc = wide.len() >= 8
        && matches!(wide[4], value if value == u16::from(b'U') || value == u16::from(b'u'))
        && matches!(wide[5], value if value == u16::from(b'N') || value == u16::from(b'n'))
        && matches!(wide[6], value if value == u16::from(b'C') || value == u16::from(b'c'))
        && wide[7] == u16::from(b'\\');
    let conventional = if unc {
        let mut conventional = vec![u16::from(b'\\'), u16::from(b'\\')];
        conventional.extend_from_slice(&wide[8..]);
        conventional
    } else {
        wide[verbatim.len()..].to_vec()
    };
    PathBuf::from(OsString::from_wide(&conventional))
}

#[cfg(windows)]
fn win32_current_directory(path: &std::path::Path) -> Vec<u16> {
    use std::os::windows::ffi::OsStrExt;

    win32_conventional_path(path)
        .as_os_str()
        .encode_wide()
        .chain(Some(0))
        .collect()
}

#[cfg(not(windows))]
pub type ConsoleProcess = Child;

#[cfg(windows)]
pub struct ConsoleProcess {
    pid: u32,
    handle: OwnedHandle,
}

#[cfg(windows)]
#[link(name = "kernel32")]
extern "system" {
    fn WaitForSingleObject(handle: RawHandle, milliseconds: u32) -> u32;
    fn TerminateProcess(handle: RawHandle, exit_code: u32) -> i32;
    fn GetExitCodeProcess(handle: RawHandle, exit_code: *mut u32) -> i32;
    fn GetProcessId(process: RawHandle) -> u32;
    fn OpenProcess(access: u32, inherit_handle: i32, process_id: u32) -> RawHandle;
}

#[cfg(windows)]
const EXIT_CONFIRMATION_MS: u32 = 250;

#[cfg(windows)]
fn has_exited(handle: &OwnedHandle, milliseconds: u32) -> io::Result<bool> {
    match unsafe { WaitForSingleObject(handle.as_raw_handle(), milliseconds) } {
        0 => Ok(true),
        0x102 => Ok(false),
        _ => Err(io::Error::last_os_error()),
    }
}

#[cfg(windows)]
fn terminate_process(handle: &OwnedHandle) -> io::Result<()> {
    if unsafe { TerminateProcess(handle.as_raw_handle(), 1) } == 0 {
        let error = io::Error::last_os_error();
        if !has_exited(handle, EXIT_CONFIRMATION_MS)? {
            return Err(error);
        }
    }
    Ok(())
}

#[cfg(windows)]
impl AsRawHandle for ConsoleProcess {
    fn as_raw_handle(&self) -> RawHandle {
        self.handle.as_raw_handle()
    }
}

#[cfg(windows)]
impl ConsoleProcess {
    pub fn id(&self) -> u32 {
        self.pid
    }

    pub fn kill(&mut self) -> io::Result<()> {
        terminate_process(&self.handle)
    }

    pub fn try_wait(&mut self) -> io::Result<Option<std::process::ExitStatus>> {
        if has_exited(&self.handle, 0)? {
            self.exit_status().map(Some)
        } else {
            Ok(None)
        }
    }

    pub fn wait(&mut self) -> io::Result<std::process::ExitStatus> {
        has_exited(&self.handle, u32::MAX)?;
        self.exit_status()
    }

    fn exit_status(&self) -> io::Result<std::process::ExitStatus> {
        use std::os::windows::process::ExitStatusExt;

        let mut status = 0;
        if unsafe { GetExitCodeProcess(self.as_raw_handle(), &mut status) } == 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(std::process::ExitStatus::from_raw(status))
    }
}

/// Launch a console helper with usable standard handles. Windows must bypass
/// `std::process::Command`: inheriting a GUI parent's empty standard handles
/// produces a visible but blank console that cannot accept input.
pub fn launch_console_interactive(
    program: &std::path::Path,
    cwd: &std::path::Path,
) -> io::Result<ConsoleProcess> {
    #[cfg(windows)]
    {
        use std::os::windows::ffi::OsStrExt;

        #[repr(C)]
        #[allow(non_snake_case)]
        struct StartupInfoW {
            cb: u32,
            lpReserved: *mut u16,
            lpDesktop: *mut u16,
            lpTitle: *mut u16,
            dwX: u32,
            dwY: u32,
            dwXSize: u32,
            dwYSize: u32,
            dwXCountChars: u32,
            dwYCountChars: u32,
            dwFillAttribute: u32,
            dwFlags: u32,
            wShowWindow: u16,
            cbReserved2: u16,
            lpReserved2: *mut u8,
            hStdInput: *mut std::ffi::c_void,
            hStdOutput: *mut std::ffi::c_void,
            hStdError: *mut std::ffi::c_void,
        }

        #[repr(C)]
        #[allow(non_snake_case)]
        struct ProcessInformation {
            hProcess: *mut std::ffi::c_void,
            hThread: *mut std::ffi::c_void,
            dwProcessId: u32,
            dwThreadId: u32,
        }

        #[link(name = "kernel32")]
        extern "system" {
            fn CreateProcessW(
                application_name: *const u16,
                command_line: *mut u16,
                process_attributes: *const std::ffi::c_void,
                thread_attributes: *const std::ffi::c_void,
                inherit_handles: i32,
                creation_flags: u32,
                environment: *const std::ffi::c_void,
                current_directory: *const u16,
                startup_info: *const StartupInfoW,
                process_information: *mut ProcessInformation,
            ) -> i32;
            fn CloseHandle(object: *mut std::ffi::c_void) -> i32;
        }

        const CREATE_NEW_CONSOLE: u32 = 0x0000_0010;
        let program = win32_conventional_path(program);
        let application_name: Vec<u16> = program.as_os_str().encode_wide().chain(Some(0)).collect();
        let mut command_line = Vec::with_capacity(application_name.len() + 2);
        command_line.push(u16::from(b'"'));
        command_line.extend(
            application_name
                .iter()
                .copied()
                .take(application_name.len() - 1),
        );
        command_line.push(u16::from(b'"'));
        command_line.push(0);
        // BepInEx and .NET preserve a verbatim prefix from either the helper
        // image or its current directory. Older Cpp2IL builds then reject valid
        // game files below that path, so both process paths cross the Win32
        // boundary in equivalent conventional syntax.
        let current_directory = win32_current_directory(cwd);
        let mut startup_info: StartupInfoW = unsafe { std::mem::zeroed() };
        startup_info.cb = std::mem::size_of::<StartupInfoW>() as u32;
        let mut process_information: ProcessInformation = unsafe { std::mem::zeroed() };

        // SAFETY: all strings are NUL-terminated and live for the duration of
        // the call. STARTF_USESTDHANDLES is intentionally absent, allowing the
        // new console to initialize keyboard and screen-buffer handles.
        let created = unsafe {
            CreateProcessW(
                application_name.as_ptr(),
                command_line.as_mut_ptr(),
                std::ptr::null(),
                std::ptr::null(),
                0,
                CREATE_NEW_CONSOLE,
                std::ptr::null(),
                current_directory.as_ptr(),
                &startup_info,
                &mut process_information,
            )
        };
        if created == 0 {
            return Err(io::Error::last_os_error());
        }
        unsafe { CloseHandle(process_information.hThread) };
        Ok(ConsoleProcess {
            pid: process_information.dwProcessId,
            handle: unsafe { OwnedHandle::from_raw_handle(process_information.hProcess) },
        })
    }
    #[cfg(not(windows))]
    {
        interactive_command(program).current_dir(cwd).spawn()
    }
}

/// A fully-resolved, structured launch. Arguments and environment entries stay
/// as native OS strings so paths are never lossy or interpreted by a shell.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LaunchSpec {
    pub program: PathBuf,
    pub args: Vec<OsString>,
    pub cwd: PathBuf,
    pub env: Vec<(OsString, OsString)>,
    /// A resolution failure which must be returned before any process is spawned.
    pub error: Option<String>,
}

#[cfg(windows)]
fn same_windows_executable(expected: &Path, image: &Path) -> io::Result<bool> {
    if win32_conventional_path(expected) == win32_conventional_path(image) {
        return Ok(true);
    }
    match expected.canonicalize() {
        Ok(path) => Ok(path == image.canonicalize()?),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(false),
        Err(error) => Err(error),
    }
}

#[cfg(windows)]
const SYNCHRONIZE: u32 = 0x0010_0000;

#[cfg(windows)]
fn windows_matching_pids(executable_name: &OsStr) -> io::Result<Vec<u32>> {
    use std::os::windows::ffi::OsStringExt;

    type Handle = *mut std::ffi::c_void;

    #[repr(C)]
    #[allow(non_snake_case)]
    struct ProcessEntry32W {
        dwSize: u32,
        cntUsage: u32,
        th32ProcessID: u32,
        th32DefaultHeapID: usize,
        th32ModuleID: u32,
        cntThreads: u32,
        th32ParentProcessID: u32,
        pcPriClassBase: i32,
        dwFlags: u32,
        szExeFile: [u16; 260],
    }

    #[link(name = "kernel32")]
    extern "system" {
        fn CreateToolhelp32Snapshot(flags: u32, process_id: u32) -> Handle;
        fn Process32FirstW(snapshot: Handle, entry: *mut ProcessEntry32W) -> i32;
        fn Process32NextW(snapshot: Handle, entry: *mut ProcessEntry32W) -> i32;
    }

    const TH32CS_SNAPPROCESS: u32 = 0x0000_0002;
    const ERROR_NO_MORE_FILES: i32 = 18;
    let invalid_handle = -1_isize as Handle;
    // SAFETY: the snapshot call has no borrowed pointer arguments.
    let snapshot = unsafe { CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) };
    if snapshot == invalid_handle {
        return Err(io::Error::last_os_error());
    }
    let snapshot = unsafe { OwnedHandle::from_raw_handle(snapshot) };
    let mut entry: ProcessEntry32W = unsafe { std::mem::zeroed() };
    entry.dwSize = std::mem::size_of::<ProcessEntry32W>() as u32;
    let mut present = unsafe { Process32FirstW(snapshot.as_raw_handle(), &mut entry) };
    let mut matches = Vec::new();
    loop {
        if present == 0 {
            let error = io::Error::last_os_error();
            return if error.raw_os_error() == Some(ERROR_NO_MORE_FILES) {
                Ok(matches)
            } else {
                Err(error)
            };
        }
        let name_end = entry
            .szExeFile
            .iter()
            .position(|character| *character == 0)
            .unwrap_or(entry.szExeFile.len());
        let process_name = OsString::from_wide(&entry.szExeFile[..name_end]);
        if process_name.eq_ignore_ascii_case(executable_name) {
            matches.push(entry.th32ProcessID);
        }
        present = unsafe { Process32NextW(snapshot.as_raw_handle(), &mut entry) };
    }
}

#[cfg(windows)]
fn running_game_processes(executable: Option<&Path>) -> io::Result<Vec<OwnedHandle>> {
    use std::os::windows::ffi::OsStringExt;

    #[link(name = "kernel32")]
    extern "system" {
        fn QueryFullProcessImageNameW(
            process: RawHandle,
            flags: u32,
            executable_name: *mut u16,
            size: *mut u32,
        ) -> i32;
    }
    const PROCESS_QUERY_LIMITED_INFORMATION: u32 = 0x0000_1000;
    const ERROR_INVALID_PARAMETER: i32 = 87;
    if let Some(path) = executable {
        crate::profile::reject_reparse(path).map_err(|error| {
            io::Error::new(
                error.kind(),
                format!("Cannot check the selected executable: {error}"),
            )
        })?;
    }
    let executable_name = executable
        .unwrap_or_else(|| Path::new(GAME_EXE))
        .file_name()
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "Missing executable name"))?;
    let mut matches = Vec::new();
    let mut buffer = Vec::new();
    for pid in windows_matching_pids(executable_name)? {
        let access = PROCESS_QUERY_LIMITED_INFORMATION | SYNCHRONIZE;
        let process = unsafe { OpenProcess(access, 0, pid) };
        if process.is_null() {
            let error = io::Error::last_os_error();
            if error.raw_os_error() == Some(ERROR_INVALID_PARAMETER)
                || (error.kind() == io::ErrorKind::PermissionDenied
                    && !windows_matching_pids(executable_name)?.contains(&pid))
            {
                continue;
            }
            return Err(io::Error::new(
                error.kind(),
                format!("Cannot inspect a matching process: {error}"),
            ));
        }
        let process = unsafe { OwnedHandle::from_raw_handle(process) };
        buffer.resize(32_768, 0_u16);
        let mut size = buffer.len() as u32;
        let queried = unsafe {
            QueryFullProcessImageNameW(process.as_raw_handle(), 0, buffer.as_mut_ptr(), &mut size)
        };
        if queried == 0 {
            let error = io::Error::last_os_error();
            if has_exited(&process, EXIT_CONFIRMATION_MS)? {
                continue;
            }
            return Err(io::Error::new(
                error.kind(),
                format!("Cannot determine the running executable: {error}"),
            ));
        }
        if has_exited(&process, 0)? {
            continue;
        }
        let image = PathBuf::from(OsString::from_wide(&buffer[..size as usize]));
        let selected = match executable {
            Some(path) => match same_windows_executable(path, &image) {
                Ok(selected) => selected,
                Err(_) if has_exited(&process, EXIT_CONFIRMATION_MS)? => continue,
                Err(error) => {
                    return Err(io::Error::new(
                        error.kind(),
                        format!(
                            "Cannot compare the running game with the selected workspace: {error}"
                        ),
                    ))
                }
            },
            None => image
                .file_name()
                .is_some_and(|name| name.eq_ignore_ascii_case(GAME_EXE)),
        };
        if selected {
            matches.push(process);
        }
    }
    Ok(matches)
}

fn single_game_process<T>(mut processes: Vec<T>) -> io::Result<Option<T>> {
    if processes.len() > 1 {
        return Err(io::Error::other(
            "Multiple Among Us processes are using this workspace",
        ));
    }
    Ok(processes.pop())
}

#[cfg(windows)]
pub fn running_game_handle(game_dir: &Path) -> io::Result<Option<OwnedHandle>> {
    single_game_process(running_game_processes(Some(&game_dir.join(GAME_EXE)))?)
}

#[cfg(windows)]
fn terminate_matched_game(query: &OwnedHandle) -> io::Result<()> {
    const PROCESS_TERMINATE: u32 = 1;
    let pid = unsafe { GetProcessId(query.as_raw_handle()) };
    if pid == 0 {
        return Err(io::Error::last_os_error());
    }
    let target = unsafe { OpenProcess(PROCESS_TERMINATE | SYNCHRONIZE, 0, pid) };
    if target.is_null() {
        let error = io::Error::last_os_error();
        return if has_exited(query, EXIT_CONFIRMATION_MS)? {
            Ok(())
        } else {
            Err(error)
        };
    }
    let target = unsafe { OwnedHandle::from_raw_handle(target) };
    if has_exited(query, 0)? {
        return Ok(());
    }
    terminate_process(&target)
}

/// Query whether one exact executable path is running.
pub fn try_is_executable_running(executable: &Path) -> io::Result<bool> {
    #[cfg(windows)]
    {
        Ok(!running_game_processes(Some(executable))?.is_empty())
    }
    #[cfg(not(windows))]
    {
        Ok(!unix_game_pids_from_system(executable)?.is_empty())
    }
}

#[cfg(any(target_os = "macos", test))]
struct WindowMetadata {
    owner_pid: u32,
    layer: i32,
    alpha: f64,
    width: f64,
    height: f64,
}

#[cfg(any(target_os = "macos", test))]
fn has_usable_geometry(window: &WindowMetadata) -> bool {
    window.owner_pid > 1
        && window.layer == 0
        && window.alpha.is_finite()
        && window.alpha > 0.0
        && window.width.is_finite()
        && window.width > 0.0
        && window.height.is_finite()
        && window.height > 0.0
}

#[cfg(any(target_os = "macos", test))]
fn is_usable_window(
    managed_pids: &[u32],
    exact_file_owner_pids: &[u32],
    window: &WindowMetadata,
) -> bool {
    !managed_pids.is_empty()
        && has_usable_geometry(window)
        && (managed_pids.contains(&window.owner_pid) || exact_file_owner_pids == [window.owner_pid])
}

#[cfg(target_os = "macos")]
fn macos_dictionary_value(
    dictionary: &core_foundation::dictionary::CFDictionary,
    key: core_foundation::string::CFStringRef,
) -> Option<core_foundation::base::CFType> {
    use core_foundation::base::TCFType;

    let value = dictionary.find(key.cast::<std::ffi::c_void>())?;
    Some(unsafe { core_foundation::base::CFType::wrap_under_get_rule((*value).cast()) })
}

#[cfg(target_os = "macos")]
fn macos_window_metadata(
    dictionary: &core_foundation::dictionary::CFDictionary,
) -> Option<WindowMetadata> {
    use core_foundation::dictionary::CFDictionary;
    use core_foundation::number::CFNumber;
    use core_graphics::geometry::CGRect;
    use core_graphics::window::{
        kCGWindowAlpha, kCGWindowBounds, kCGWindowLayer, kCGWindowOwnerPID,
    };

    let owner_pid = macos_dictionary_value(dictionary, unsafe { kCGWindowOwnerPID })?
        .downcast_into::<CFNumber>()?
        .to_i64()
        .and_then(|pid| u32::try_from(pid).ok())?;
    let layer = macos_dictionary_value(dictionary, unsafe { kCGWindowLayer })?
        .downcast_into::<CFNumber>()?
        .to_i32()?;
    let alpha = macos_dictionary_value(dictionary, unsafe { kCGWindowAlpha })?
        .downcast_into::<CFNumber>()?
        .to_f64()?;
    let bounds = macos_dictionary_value(dictionary, unsafe { kCGWindowBounds })?
        .downcast_into::<CFDictionary>()?;
    let bounds = CGRect::from_dict_representation(&bounds)?;

    Some(WindowMetadata {
        owner_pid,
        layer,
        alpha,
        width: bounds.size.width,
        height: bounds.size.height,
    })
}

#[cfg(target_os = "macos")]
pub fn try_usable_window_owner(executable: &Path) -> io::Result<Option<u32>> {
    use core_foundation::base::{CFType, TCFType};
    use core_foundation::dictionary::CFDictionary;
    use core_graphics::window::{
        copy_window_info, kCGNullWindowID, kCGWindowListExcludeDesktopElements,
        kCGWindowListOptionOnScreenOnly,
    };

    let managed_pids = unix_game_pids_from_system(executable)?;
    if managed_pids.is_empty() {
        return Ok(None);
    }
    let windows = copy_window_info(
        kCGWindowListOptionOnScreenOnly | kCGWindowListExcludeDesktopElements,
        kCGNullWindowID,
    )
    .ok_or_else(|| io::Error::other("unable to enumerate on-screen windows"))?;
    let mut qualifying_windows = Vec::new();
    for window in &windows {
        let window = unsafe { CFType::wrap_under_get_rule((*window).cast()) };
        let Some(dictionary) = window.downcast_into::<CFDictionary>() else {
            continue;
        };
        let Some(metadata) = macos_window_metadata(&dictionary) else {
            continue;
        };
        if !has_usable_geometry(&metadata) {
            continue;
        }
        if is_usable_window(&managed_pids, &[], &metadata) {
            return Ok(Some(metadata.owner_pid));
        }
        qualifying_windows.push(metadata);
    }
    let mut owner_candidates = Vec::new();
    for window in &qualifying_windows {
        if !managed_pids.contains(&window.owner_pid)
            && !owner_candidates.contains(&window.owner_pid)
        {
            owner_candidates.push(window.owner_pid);
        }
    }
    if owner_candidates.is_empty() {
        return Ok(None);
    }
    let exact_file_owner_pids = macos_processes_with_exact_file(executable, &owner_candidates)?;
    Ok(qualifying_windows
        .iter()
        .find(|window| is_usable_window(&managed_pids, &exact_file_owner_pids, window))
        .map(|window| window.owner_pid))
}

pub fn try_has_usable_window(executable: &Path) -> io::Result<bool> {
    #[cfg(target_os = "macos")]
    {
        Ok(try_usable_window_owner(executable)?.is_some())
    }
    #[cfg(not(target_os = "macos"))]
    {
        try_is_executable_running(executable)
    }
}

/// Query whether the Among Us executable inside one concrete game directory is
/// running. Unlike the global query, another profile or source does not match.
pub fn try_is_game_dir_running(game_dir: &Path) -> io::Result<bool> {
    try_is_executable_running(&game_dir.join(GAME_EXE))
}

#[cfg(any(not(windows), test))]
fn is_crossover_dispatcher(command_line: &str) -> bool {
    let normalized = command_line.replace('\\', "/").to_ascii_lowercase();
    normalized.contains("/wine --bottle") || normalized.contains("winewrapper.exe")
}

#[cfg(any(not(windows), test))]
fn unix_process(line: &str) -> Option<(u32, &str)> {
    let line = line.trim_start();
    let (pid, rest) = line.split_once(char::is_whitespace)?;
    let (state, command_line) = rest.trim_start().split_once(char::is_whitespace)?;
    if state.starts_with('Z') {
        return None;
    }
    let pid = pid.parse::<u32>().ok()?;
    (2..=i32::MAX as u32)
        .contains(&pid)
        .then_some((pid, command_line.trim_start()))
}

#[cfg(any(not(windows), test))]
fn is_argument_boundary(byte: u8) -> bool {
    byte.is_ascii_whitespace() || matches!(byte, b'\'' | b'"')
}

#[cfg(any(not(windows), test))]
fn command_line_has_executable_name(command_line: &str, executable: &Path) -> bool {
    let Some(executable_name) = executable.file_name() else {
        return false;
    };
    let command_line = command_line.replace('\\', "/").to_ascii_lowercase();
    let executable_name = executable_name.to_string_lossy().to_ascii_lowercase();
    command_line
        .match_indices(&executable_name)
        .any(|(start, _)| {
            (start == 0
                || command_line.as_bytes()[start - 1] == b'/'
                || is_argument_boundary(command_line.as_bytes()[start - 1]))
                && (start + executable_name.len() == command_line.len()
                    || is_argument_boundary(command_line.as_bytes()[start + executable_name.len()]))
        })
}

#[cfg(any(not(windows), test))]
fn unix_game_candidates(output: &[u8], executable: &Path) -> Vec<u32> {
    String::from_utf8_lossy(output)
        .lines()
        .filter_map(unix_process)
        .filter(|(_, command_line)| {
            command_line_has_executable_name(command_line, executable)
                && !is_crossover_dispatcher(command_line)
        })
        .map(|(pid, _)| pid)
        .collect()
}

#[cfg(any(target_os = "macos", test))]
fn lsof_process_ids(
    status: Option<i32>,
    output: &[u8],
    candidates: &[u32],
) -> io::Result<Vec<u32>> {
    if !matches!(status, Some(0 | 1)) {
        return Err(io::Error::other("lsof failed to query file owners"));
    }
    let invalid = |reason| io::Error::new(io::ErrorKind::InvalidData, reason);
    let mut fields = std::str::from_utf8(output)
        .map_err(|_| invalid("lsof returned invalid text"))?
        .lines()
        .peekable();
    if fields.peek().is_none() && status != Some(1) {
        return Err(invalid("lsof returned an incomplete owner list"));
    }
    let mut process_ids = Vec::new();
    while let Some(line) = fields.next() {
        let pid = line
            .strip_prefix('p')
            .and_then(|value| value.parse::<u32>().ok())
            .ok_or_else(|| invalid("lsof returned an invalid process record"))?;
        if !candidates.contains(&pid) {
            return Err(invalid("lsof returned an unrelated process"));
        }
        let mut mapped = false;
        let mut seen_file = false;
        while let Some(field) = fields.next_if(|line| line.starts_with('f')) {
            seen_file = true;
            match &field[1..] {
                "txt" | "mem" => mapped = true,
                "fp." => {}
                fd if !fd.is_empty() && fd.bytes().all(|byte| byte.is_ascii_digit()) => {}
                fd if fd.len() == 4
                    && fd.starts_with('*')
                    && fd[1..].bytes().all(|byte| byte.is_ascii_digit()) => {}
                _ => return Err(invalid("lsof returned an unknown file descriptor")),
            }
        }
        if !seen_file {
            return Err(invalid("lsof returned a process without a file descriptor"));
        }
        if mapped && !process_ids.contains(&pid) {
            process_ids.push(pid);
        }
    }
    Ok(process_ids)
}

#[cfg(target_os = "macos")]
fn macos_processes_with_exact_file(executable: &Path, candidates: &[u32]) -> io::Result<Vec<u32>> {
    const PID_BATCH_SIZE: usize = 64;
    let mut process_ids = Vec::new();
    for batch in candidates.chunks(PID_BATCH_SIZE) {
        let selected = batch
            .iter()
            .map(u32::to_string)
            .collect::<Vec<_>>()
            .join(",");
        let mut lsof = command("/usr/sbin/lsof");
        lsof.args(["-a", "-nP", "-Fpf", "-p", &selected, "--"])
            .arg(executable);
        let (status, output) = unix_query_output(lsof, Duration::from_secs(3))?;
        process_ids.extend(lsof_process_ids(status.code(), &output, batch)?);
    }
    Ok(process_ids)
}

#[cfg(any(target_os = "linux", test))]
fn maps_executable(maps: &[u8], executable: &[u8]) -> bool {
    maps.split(|byte| *byte == b'\n').any(|line| {
        let Some(start) = line.iter().position(|byte| *byte == b'/') else {
            return false;
        };
        line[..start]
            .split(|b| *b == b' ')
            .nth(1)
            .and_then(|mode| mode.get(2))
            == Some(&b'x')
            && (&line[start..] == executable
                || line[start..].strip_suffix(b" (deleted)") == Some(executable))
    })
}

#[cfg(target_os = "linux")]
fn linux_process_maps_executable(pid: u32, executable: &Path) -> io::Result<bool> {
    use std::os::unix::ffi::OsStrExt;

    match std::fs::read(format!("/proc/{pid}/maps")) {
        Ok(maps) => Ok(maps_executable(&maps, executable.as_os_str().as_bytes())),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(false),
        Err(error) => Err(error),
    }
}

#[cfg(not(windows))]
fn unix_executable_path(executable: &Path) -> io::Result<PathBuf> {
    #[cfg(target_os = "linux")]
    for parent in executable.ancestors().skip(1) {
        let dir = if parent.as_os_str().is_empty() {
            Path::new(".")
        } else {
            parent
        };
        match dir.canonicalize() {
            Ok(mut path) => {
                let suffix = executable.strip_prefix(parent).map_err(io::Error::other)?;
                if suffix
                    .components()
                    .any(|part| part == std::path::Component::ParentDir)
                {
                    return Err(io::Error::other(
                        "Cannot resolve a missing parent directory",
                    ));
                }
                path.push(suffix);
                return Ok(path);
            }
            Err(error) if error.kind() == io::ErrorKind::NotFound => continue,
            Err(error) => return Err(error),
        }
    }
    executable.canonicalize()
}

#[cfg(not(windows))]
fn unix_game_pids_from_system(executable: &Path) -> io::Result<Vec<u32>> {
    crate::profile::reject_reparse(executable)?;
    let candidates =
        unix_game_candidates(&unix_process_output("pid=,state=,command=")?, executable);
    if candidates.is_empty() {
        return Ok(candidates);
    }
    #[cfg(target_os = "macos")]
    {
        use std::os::unix::fs::MetadataExt;
        let executable = match unix_executable_path(executable) {
            Ok(path) => path,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
            Err(error) => return Err(error),
        };
        if executable.metadata()?.nlink() != 1 {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "The game executable has multiple links. Cannot verify its process owner.",
            ));
        }
        macos_processes_with_exact_file(&executable, &candidates)
    }
    #[cfg(target_os = "linux")]
    {
        use std::os::unix::ffi::OsStrExt;
        let executable = unix_executable_path(executable)?;
        let bytes = executable.as_os_str().as_bytes();
        if bytes.contains(&b'\n') || bytes.windows(4).any(|part| part == b"\\012") {
            return Err(io::Error::other(
                "Ambiguous executable path in Linux process maps",
            ));
        }
        let mut matches = Vec::new();
        for pid in candidates {
            if linux_process_maps_executable(pid, &executable)? {
                matches.push(pid);
            }
        }
        Ok(matches)
    }
    #[cfg(not(any(target_os = "macos", target_os = "linux")))]
    {
        Err(io::Error::new(
            io::ErrorKind::Unsupported,
            "Cannot verify process ownership",
        ))
    }
}

#[cfg(unix)]
fn unix_query_output(
    mut query: Command,
    timeout: Duration,
) -> io::Result<(std::process::ExitStatus, Vec<u8>)> {
    use std::io::Read;
    use std::os::fd::OwnedFd;
    use std::os::unix::net::UnixStream;

    let (mut reader, writer) = UnixStream::pair()?;
    reader.set_nonblocking(true)?;
    let mut child = query
        .stdin(Stdio::null())
        .stdout(OwnedFd::from(writer.try_clone()?))
        .stderr(OwnedFd::from(writer))
        .spawn()?;
    drop(query);
    let deadline = Instant::now() + timeout;
    let timed_out = || io::Error::new(io::ErrorKind::TimedOut, "Process query timed out");
    let result = (|| {
        let mut output = Vec::new();
        let mut buffer = [0_u8; 8192];
        loop {
            let remaining = deadline.saturating_duration_since(Instant::now());
            if remaining.is_zero() {
                return Err(timed_out());
            }
            match reader.read(&mut buffer) {
                Ok(0) => break,
                Ok(n) => output.extend_from_slice(&buffer[..n]),
                Err(error) if error.kind() == io::ErrorKind::WouldBlock => {
                    std::thread::sleep(remaining.min(Duration::from_millis(2)));
                }
                Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
                Err(error) => return Err(error),
            }
        }
        while Instant::now() < deadline {
            if let Some(status) = child.try_wait()? {
                return Ok((status, output));
            }
            std::thread::sleep(Duration::from_millis(2));
        }
        Err(timed_out())
    })();
    if result.is_err() {
        child.kill()?;
        child.wait()?;
    }
    result
}

#[cfg(not(windows))]
fn unix_process_output(columns: &str) -> io::Result<Vec<u8>> {
    let mut ps = command("/bin/ps");
    ps.args(["-axww", "-o", columns]);
    let (status, output) = unix_query_output(ps, Duration::from_secs(3))?;
    if !status.success() {
        return Err(io::Error::other("ps could not enumerate processes"));
    }
    if !valid_process_snapshot(&output) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "ps returned an incomplete process list",
        ));
    }
    Ok(output)
}

#[cfg(unix)]
fn launcher_group_alive(launcher_pid: u32) -> io::Result<bool> {
    let output = unix_process_output("pid=,state=,pgid=")?;
    for (_, group) in String::from_utf8_lossy(&output)
        .lines()
        .filter_map(unix_process)
    {
        let group = group.trim_end().parse::<u32>().map_err(io::Error::other)?;
        if group == launcher_pid {
            return Ok(true);
        }
    }
    Ok(false)
}

#[cfg(any(not(windows), test))]
fn valid_process_snapshot(output: &[u8]) -> bool {
    let mut seen = false;
    for line in output
        .split(|byte| *byte == b'\n')
        .filter(|line| !line.is_empty())
    {
        let mut fields = line
            .split(|byte| byte.is_ascii_whitespace())
            .filter(|field| !field.is_empty());
        let pid = fields
            .next()
            .and_then(|field| std::str::from_utf8(field).ok())
            .and_then(|pid| pid.parse::<u32>().ok());
        if pid.is_none() || fields.next().is_none() || fields.next().is_none() {
            return false;
        }
        seen = true;
    }
    seen
}

#[cfg(not(any(
    windows,
    target_os = "macos",
    all(
        target_os = "linux",
        any(target_arch = "x86_64", target_arch = "aarch64")
    )
)))]
fn signal_game(_pid: u32, _executable: &Path, _signal: i32) -> io::Result<()> {
    Err(io::Error::new(
        io::ErrorKind::Unsupported,
        "Cannot signal this process safely",
    ))
}

#[cfg(any(
    target_os = "macos",
    all(
        target_os = "linux",
        any(target_arch = "x86_64", target_arch = "aarch64")
    )
))]
fn signal_game(pid: u32, executable: &Path, signal: i32) -> io::Result<()> {
    #[cfg(all(
        target_os = "linux",
        any(target_arch = "x86_64", target_arch = "aarch64")
    ))]
    let status = {
        use std::os::fd::AsRawFd;
        extern "C" {
            fn syscall(number: std::ffi::c_long, ...) -> std::ffi::c_long;
        }
        const SYS_PIDFD_SEND_SIGNAL: std::ffi::c_long = 424;
        let process = match std::fs::File::open(format!("/proc/{pid}")) {
            Ok(process) => process,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(()),
            Err(error) => return Err(error),
        };
        if !linux_process_maps_executable(pid, executable)? {
            return Ok(());
        }
        unsafe {
            syscall(
                SYS_PIDFD_SEND_SIGNAL,
                process.as_raw_fd(),
                signal,
                std::ptr::null::<std::ffi::c_void>(),
                0_u32,
            )
        }
    };
    #[cfg(target_os = "macos")]
    let status = {
        extern "C" {
            fn kill(pid: i32, signal: i32) -> i32;
        }
        if macos_processes_with_exact_file(executable, &[pid])?.is_empty() {
            return Ok(());
        }
        unsafe { kill(pid as i32, signal) }
    };
    if status != 0 {
        let error = io::Error::last_os_error();
        if error.raw_os_error() != Some(3) {
            return Err(error);
        }
    }
    Ok(())
}

pub fn terminate_game_dir(game_dir: &Path) -> io::Result<bool> {
    crate::profile::reject_reparse(game_dir)?;
    #[cfg(windows)]
    {
        let Some(process) = running_game_handle(game_dir)? else {
            return Ok(false);
        };
        terminate_matched_game(&process)?;
        if !has_exited(&process, 2_000)? {
            return Err(io::Error::new(
                io::ErrorKind::TimedOut,
                "Windows is still closing Among Us",
            ));
        }
        if try_is_game_dir_running(game_dir)? {
            return Err(io::Error::other(
                "Another Among Us process is still running here",
            ));
        }
        Ok(true)
    }
    #[cfg(not(windows))]
    {
        let executable = game_dir.join(GAME_EXE);
        let Some(pid) = single_game_process(unix_game_pids_from_system(&executable)?)? else {
            return Ok(false);
        };
        let executable = unix_executable_path(&executable)?;
        signal_game(pid, &executable, 15)?;
        let deadline = Instant::now() + Duration::from_secs(2);
        loop {
            let Some(remaining) = single_game_process(unix_game_pids_from_system(&executable)?)?
            else {
                return Ok(true);
            };
            if remaining != pid {
                return Err(io::Error::other(
                    "Another Among Us process is running in this workspace",
                ));
            }
            if Instant::now() >= deadline {
                signal_game(pid, &executable, 9)?;
                break;
            }
            std::thread::sleep(Duration::from_millis(100));
        }
        if !unix_game_pids_from_system(&executable)?.is_empty() {
            return Err(io::Error::other(
                "Among Us is still running in this workspace",
            ));
        }
        Ok(true)
    }
}

/// Query whether Among Us is running. A helper failure is distinct from a
/// successful query which found no matching process.
pub fn try_is_running() -> io::Result<bool> {
    #[cfg(windows)]
    {
        Ok(!running_game_processes(None)?.is_empty())
    }
    #[cfg(not(windows))]
    {
        Ok(!unix_game_candidates(
            &unix_process_output("pid=,state=,command=")?,
            Path::new(GAME_EXE),
        )
        .is_empty())
    }
}

/// Compatibility wrapper for existing boolean callsites. Query failures are
/// conservatively treated as running so mutations remain fail closed.
pub fn is_running() -> bool {
    try_is_running().unwrap_or(true)
}

#[derive(Debug)]
pub struct GameLauncher {
    pub child: Child,
    #[cfg(unix)]
    pub handoff: LauncherHandoff,
}

#[cfg(unix)]
#[derive(Debug)]
pub struct LauncherHandoff {
    group: u32,
    descendants: std::os::unix::net::UnixStream,
}

#[cfg(unix)]
impl LauncherHandoff {
    pub fn is_active(&self) -> io::Result<bool> {
        use std::io::Read;
        match (&self.descendants).read(&mut [0]) {
            Ok(0) => launcher_group_alive(self.group),
            Ok(_) => Ok(true),
            Err(error) if error.kind() == io::ErrorKind::WouldBlock => Ok(true),
            Err(error) => Err(error),
        }
    }
}

pub fn spawn_launcher(mut command: Command) -> io::Result<GameLauncher> {
    #[cfg(unix)]
    let descendants = {
        use std::os::fd::AsRawFd;
        use std::os::unix::net::UnixStream;
        unsafe extern "C" {
            fn dup(fd: i32) -> i32;
        }
        let (monitor, inherited) = UnixStream::pair()?;
        monitor.set_nonblocking(true)?;
        command.process_group(0);
        unsafe {
            command.pre_exec(move || {
                if dup(inherited.as_raw_fd()) == -1 {
                    return Err(io::Error::last_os_error());
                }
                Ok(())
            });
        }
        monitor
    };
    let child = command.spawn()?;
    Ok(GameLauncher {
        #[cfg(unix)]
        handoff: LauncherHandoff {
            group: child.id(),
            descendants,
        },
        child,
    })
}

/// Spawn the game from a launch spec. Caller must ensure it is not already running.
pub fn launch(spec: &LaunchSpec) -> io::Result<GameLauncher> {
    if let Some(message) = &spec.error {
        return Err(io::Error::new(io::ErrorKind::InvalidInput, message.clone()));
    }
    #[cfg(windows)]
    let mut cmd = command(win32_conventional_path(&spec.program));
    #[cfg(not(windows))]
    let mut cmd = command(&spec.program);
    #[cfg(windows)]
    cmd.current_dir(win32_conventional_path(&spec.cwd));
    #[cfg(not(windows))]
    cmd.current_dir(&spec.cwd);
    // The Tauri Windows executable has no console and can retain stale standard
    // handle values. Never ask CreateProcess to inherit those handles for a
    // background game; doing so fails before startup with ERROR_INVALID_HANDLE.
    cmd.stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    apply_launch_spec(&mut cmd, spec);
    spawn_launcher(cmd)
}

/// Spawn an interactive helper from a launch spec. Standard streams stay
/// inherited on every host; Windows also receives a dedicated console window.
pub fn launch_interactive(spec: &LaunchSpec) -> io::Result<GameLauncher> {
    if let Some(message) = &spec.error {
        return Err(io::Error::new(io::ErrorKind::InvalidInput, message.clone()));
    }
    #[cfg(windows)]
    let mut cmd = interactive_command(win32_conventional_path(&spec.program));
    #[cfg(not(windows))]
    let mut cmd = interactive_command(&spec.program);
    #[cfg(windows)]
    cmd.current_dir(win32_conventional_path(&spec.cwd));
    #[cfg(not(windows))]
    cmd.current_dir(&spec.cwd);
    apply_launch_spec(&mut cmd, spec);
    spawn_launcher(cmd)
}

fn apply_launch_spec(cmd: &mut Command, spec: &LaunchSpec) {
    #[cfg(target_os = "linux")]
    cmd.env_remove("WINEPREFIX");
    cmd.args(&spec.args);
    for (key, value) in &spec.env {
        cmd.env(key, value);
    }
}

#[cfg(test)]
mod query_tests {
    use super::*;

    #[test]
    fn usable_window_accepts_exact_managed_pid() {
        let window = WindowMetadata {
            owner_pid: 401,
            layer: 0,
            alpha: 1.0,
            width: 1280.0,
            height: 720.0,
        };

        assert!(is_usable_window(&[401], &[], &window));
    }

    #[test]
    fn usable_window_rejects_unmanaged_steam_pid() {
        let steam_window = WindowMetadata {
            owner_pid: 402,
            layer: 0,
            alpha: 1.0,
            width: 1280.0,
            height: 720.0,
        };

        assert!(!is_usable_window(&[401], &[], &steam_window));
    }

    #[test]
    fn usable_window_rejects_invalid_layer_alpha_and_geometry() {
        let metadata = |layer, alpha, width, height| WindowMetadata {
            owner_pid: 401,
            layer,
            alpha,
            width,
            height,
        };
        let invalid = [
            metadata(1, 1.0, 1280.0, 720.0),
            metadata(0, 0.0, 1280.0, 720.0),
            metadata(0, -1.0, 1280.0, 720.0),
            metadata(0, f64::INFINITY, 1280.0, 720.0),
            metadata(0, 1.0, 0.0, 720.0),
            metadata(0, 1.0, 1280.0, 0.0),
            metadata(0, 1.0, f64::NAN, 720.0),
            metadata(0, 1.0, 1280.0, f64::INFINITY),
        ];

        assert!(invalid
            .iter()
            .all(|window| !is_usable_window(&[401], &[], window)));
    }

    #[test]
    fn usable_window_accepts_any_exact_managed_pid() {
        let window = WindowMetadata {
            owner_pid: 403,
            layer: 0,
            alpha: 1.0,
            width: 1280.0,
            height: 720.0,
        };

        assert!(is_usable_window(&[401, 403], &[], &window));
    }

    #[test]
    fn usable_window_accepts_opaque_owner_with_exact_file_evidence() {
        let window = WindowMetadata {
            owner_pid: 404,
            layer: 0,
            alpha: 1.0,
            width: 1280.0,
            height: 720.0,
        };

        assert!(!is_usable_window(&[401], &[], &window));
        assert!(is_usable_window(&[401], &[404], &window));
        assert!(!is_usable_window(&[], &[404], &window));
        assert!(!is_usable_window(&[401], &[404, 405], &window));
    }

    #[test]
    fn usable_window_rejects_unrelated_visible_owner() {
        let unrelated_window = WindowMetadata {
            owner_pid: 405,
            layer: 0,
            alpha: 1.0,
            width: 1280.0,
            height: 720.0,
        };

        assert!(!is_usable_window(&[401], &[404], &unrelated_window));
    }
    #[test]
    fn incomplete_process_snapshots_are_not_absence() {
        assert!(valid_process_snapshot(b"1 S /sbin/init\n42 Z [wine]\n"));
        assert!(!valid_process_snapshot(b""));
        assert!(!valid_process_snapshot(b"123 S /usr/bin/wine\n124 S\n"));
        assert!(!valid_process_snapshot(
            b"123 S /usr/bin/wine\nps: access denied\n"
        ));
    }

    #[test]
    fn unix_process_matching_rejects_zombies() {
        assert_eq!(
            unix_process("  101 Z+ /usr/bin/wine Z:\\Games\\Among Us.exe"),
            None
        );
        assert_eq!(
            unix_process("  102 S+ /usr/bin/wine Z:\\Games\\Among Us.exe"),
            Some((102, "/usr/bin/wine Z:\\Games\\Among Us.exe"))
        );
    }

    #[test]
    fn metalsharp_dispatch_and_other_prefixes_do_not_own_the_managed_game() {
        let game = Path::new("/Users/player/Perfect Sync/current/Among Us.exe");
        let output = concat!(
            "51 S /bin/sh /Users/player/.metalsharp/runtime/wine/bin/wine /Users/player/Perfect Sync/current/Among Us.exe\n",
            "52 S /Applications/MetalSharp-Wine.app/Contents/MacOS/wine Z:\\Users\\player\\Perfect Sync\\current\\Among Us.exe\n",
            "53 S /Applications/MetalSharp-Wine-x86_64.app/Contents/MacOS/wine Z:\\Other\\Among Us.exe\n",
            "54 S /Applications/MetalSharp-Wine.app/Contents/MacOS/wine Among Us.exe.backup\n",
        );
        let candidates = unix_game_candidates(output.as_bytes(), game);
        assert_eq!(candidates, [51, 52, 53]);
        assert_eq!(
            lsof_process_ids(Some(0), b"p51\nf1\np52\nfmem\n", &candidates).unwrap(),
            [52]
        );
    }

    #[test]
    fn unix_process_matching_accepts_exact_crossover_path_forms() {
        let game = Path::new("/Users/u/Perfect Sync/Main/current/Among Us.exe");
        let output = concat!(
            "  201 S  /Applications/CrossOver.app/Contents/SharedSupport/CrossOver/lib/wine/x86_64-unix/wineloader y:\\Users\\u\\Perfect Sync\\Main\\current\\Among Us.exe\n",
            "  202 S  /Applications/CrossOver.app/Contents/SharedSupport/CrossOver/lib/wine/x86_64-unix/wineloader z:\\users\\u\\perfect sync\\main\\current\\among us.exe\n",
            "  203 S  /Applications/CrossOver.app/Contents/SharedSupport/CrossOver/lib/wine/x86_64-unix/wineloader \\\\?\\unix\\Users\\u\\Perfect Sync\\Main\\current\\Among Us.exe\n",
            "  204 S  /Applications/CrossOver.app/Contents/SharedSupport/CrossOver/lib/wine/x86_64-unix/wineloader \\??\\unix\\Users\\u\\Perfect Sync\\Main\\current\\Among Us.exe\n",
            "  205 S  /Applications/CrossOver.app/Contents/SharedSupport/CrossOver/lib/wine/x86_64-unix/wineloader \\\\?\\Y:\\Users\\u\\Perfect Sync\\Main\\current\\Among Us.exe\n",
            "  206 S  /Applications/CrossOver.app/Contents/SharedSupport/CrossOver/lib/wine/x86_64-unix/wineloader Z:\\Users\\u\\Perfect Sync\\Other\\current\\Among Us.exe\n",
            "  207 S  /Applications/CrossOver.app/Contents/SharedSupport/CrossOver/lib/wine/x86_64-unix/wineloader Z:\\Users\\u\\Perfect Sync\\Main\\current\\Among Us.exe.backup\n",
            "  208 S  /Applications/CrossOver.app/Contents/SharedSupport/CrossOver/lib/wine/x86_64-unix/wineloader Y:\\Perfect Sync\\Main\\current\\Among Us.exe\n",
            "  209 S  /Applications/CrossOver.app/Contents/SharedSupport/CrossOver/lib/wine/x86_64-unix/wineloader Y:\\Perfect Sync\\Other\\current\\Among Us.exe\n",
        );

        let candidates = unix_game_candidates(output.as_bytes(), game);
        assert!(!candidates.contains(&207));
        assert_eq!(
            lsof_process_ids(
                Some(0),
                b"p201\nftxt\np203\nfmem\np204\nftxt\np205\nftxt\n",
                &candidates
            )
            .unwrap(),
            vec![201, 203, 204, 205]
        );
        assert_eq!(
            lsof_process_ids(
                Some(0),
                b"p201\nftxt\np202\nftxt\np203\nfmem\np204\nftxt\np205\nftxt\np208\nftxt\n",
                &candidates
            )
            .unwrap(),
            vec![201, 202, 203, 204, 205, 208]
        );
        assert!(lsof_process_ids(Some(1), b"", &candidates)
            .unwrap()
            .is_empty());
    }

    #[test]
    fn unix_process_matching_requires_exact_file_evidence_for_descriptive_link() {
        let game = Path::new("/Users/u/Perfect Sync/Main/current/Among Us.exe");
        let output = concat!(
            "  301 S  /var/folders/a/winetemp-123/Among Us.exe Among Us.exe\n",
            "  302 S  /var/folders/a/winetemp-123/Among Us.exe Among Us.exe\n",
            "  303 Z  /var/folders/a/winetemp-123/Among Us.exe Among Us.exe\n",
            "  304 S  /opt/cxoffice/bin/wine --bottle AU --wait-children -- Among Us.exe\n",
        );

        let candidates = unix_game_candidates(output.as_bytes(), game);
        assert_eq!(candidates, vec![301, 302]);
        assert_eq!(
            lsof_process_ids(Some(0), b"p301\nftxt\np302\nf4\n", &candidates).unwrap(),
            vec![301]
        );
        assert!(lsof_process_ids(Some(0), b"p304\nftxt\n", &candidates).is_err());
    }

    #[test]
    fn lsof_process_id_fields_are_bounded_to_valid_unique_pids() {
        let pids = &[301, 302];
        assert_eq!(
            lsof_process_ids(Some(0), b"p301\nftxt\np301\nftxt\np302\nfmem\n", pids).unwrap(),
            vec![301, 302]
        );
        assert!(lsof_process_ids(Some(1), b"lsof: permission denied\n", pids).is_err());
        assert!(lsof_process_ids(Some(1), b"p301\nftxt\nlsof: denied\n", pids).is_err());
        assert!(lsof_process_ids(Some(0), b"p301\nftxt\npnot-a-pid\n", pids).is_err());
        assert!(lsof_process_ids(Some(0), b"p999\nftxt\n", pids).is_err());
        assert!(lsof_process_ids(Some(0), b"", pids).is_err());
        assert!(lsof_process_ids(None, b"p301\nftxt\n", pids).is_err());
        assert!(lsof_process_ids(Some(2), b"", pids).is_err());
    }

    #[test]
    fn only_mapped_files_count_as_running_code() {
        let pids = &[301, 302];
        assert!(
            lsof_process_ids(Some(0), b"p301\nf0\nf24\nf*123\nffp.\n", pids)
                .unwrap()
                .is_empty()
        );
        assert_eq!(
            lsof_process_ids(Some(1), b"p301\nf3\np302\nf4\nftxt\nfmem\n", pids).unwrap(),
            vec![302]
        );
        for incomplete in ["ftxt\n", "p301\n", "p301\np302\nftxt\n", "p301\nfunknown\n"] {
            assert!(lsof_process_ids(Some(0), incomplete.as_bytes(), pids).is_err());
        }
    }

    #[test]
    fn executable_maps_are_exact_even_for_non_utf8_paths() {
        let maps = b"4000-5fff r-xp 0000 08:01 1 /Games/\xff Alpha/Among Us.exe\n\
                     6000-7fff r--p 0000 08:01 2 /Games/Neighbor/Among Us.exe\n";
        assert!(maps_executable(maps, b"/Games/\xff Alpha/Among Us.exe"));
        assert!(!maps_executable(maps, b"/Games/\xfe Alpha/Among Us.exe"));
        assert!(!maps_executable(maps, b"/Games/Neighbor/Among Us.exe"));
        assert!(!maps_executable(maps, b"/Among Us.exe"));
    }

    #[cfg(unix)]
    #[test]
    fn process_snapshot_finds_the_running_executable() {
        let executable = std::env::current_exe().unwrap();
        let snapshot = unix_process_output("pid=,state=,command=").unwrap();
        assert!(unix_game_candidates(&snapshot, &executable).contains(&std::process::id()));
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn macos_ownership_distinguishes_running_code_from_an_open_file() {
        let executable = std::env::current_exe().unwrap();
        let owners = [std::process::id()];
        assert_eq!(
            macos_processes_with_exact_file(&executable, &owners).unwrap(),
            owners
        );
        let dir = tempfile::tempdir().unwrap();
        let other = dir.path().join("Other 雪.exe");
        std::fs::write(&other, b"other program").unwrap();
        assert!(macos_processes_with_exact_file(&other, &owners)
            .unwrap()
            .is_empty());
        let _open = std::fs::File::open(&other).unwrap();
        assert!(macos_processes_with_exact_file(&other, &owners)
            .unwrap()
            .is_empty());
    }

    #[cfg(unix)]
    #[test]
    fn fast_query_exit_preserves_buffered_records_and_diagnostics() {
        let mut query = command("/bin/sh");
        query.args(["-c", "printf '%016384d' 1; printf tail >&2; exit 7"]);
        let (status, output) = unix_query_output(query, Duration::from_secs(3)).unwrap();
        assert_eq!(status.code(), Some(7));
        assert_eq!(output.len(), 16_388);
        assert!(output[..16_383].iter().all(|byte| *byte == b'0'));
        assert_eq!(&output[16_383..], b"1tail");
    }

    #[cfg(unix)]
    #[test]
    fn blocked_query_is_not_an_empty_snapshot() {
        let mut blocked = command("/bin/sleep");
        blocked.arg("5");
        let error = unix_query_output(blocked, Duration::from_millis(50)).unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::TimedOut);
    }

    #[test]
    fn unix_process_matching_ignores_crossover_dispatch_wrapper() {
        let game = Path::new("/Users/u/Perfect Sync/Main/current/Among Us.exe");
        let output = concat!(
            "  101 S  /usr/bin/perl /Applications/CrossOver.app/Contents/SharedSupport/CrossOver/bin/wine --bottle AU --wait-children -- /Users/u/Perfect Sync/Main/current/Among Us.exe\n",
            "  102 S+ /Applications/CrossOver.app/Contents/SharedSupport/CrossOver/lib/wine/x86_64-unix/wineloader Z:\\Users\\u\\Perfect Sync\\Main\\current\\Among Us.exe\n",
            "  103 S  /usr/bin/perl /Applications/CrossOver.app/Contents/SharedSupport/CrossOver/bin/wine --bottle AU --wait-children -- /Users/u/Perfect Sync/Other/current/Among Us.exe\n",
            "  104 R  /usr/bin/wine64 /Users/u/Perfect Sync/Main/current/Among Us.exe\n",
            "  105 Z  /Applications/CrossOver.app/Contents/SharedSupport/CrossOver/lib/wine/x86_64-unix/wineloader Z:\\Users\\u\\Perfect Sync\\Main\\current\\Among Us.exe\n",
            "  106 S  /Applications/CrossOver.app/Contents/SharedSupport/CrossOver/lib/wine/x86_64-unix/wineloader C:\\windows\\system32\\winewrapper.exe --wait-children Z:\\Users\\u\\Perfect Sync\\Main\\current\\Among Us.exe\n",
            "  107 S  /opt/cxoffice/bin/wine --bottle AU --wait-children -- /Users/u/Perfect Sync/Main/current/Among Us.exe\n",
            "  108 S  /opt/cxoffice/lib/wine/x86_64-unix/wineloader C:\\windows\\system32\\winewrapper.exe --wait-children Z:\\Users\\u\\Perfect Sync\\Main\\current\\Among Us.exe\n",
        );

        assert_eq!(
            unix_game_candidates(output.as_bytes(), game),
            vec![102, 104]
        );
        for invalid in ["0", "1", "-1", "4294967295"] {
            assert!(unix_process(&format!("{invalid} S Among Us.exe")).is_none());
        }
    }

    #[test]
    fn unix_process_matching_is_generic_and_exact_for_steam() {
        let steam = Path::new(
            "/Users/u/CrossOver/Bottles/Steam/drive_c/Program Files (x86)/Steam/steam.exe",
        );
        let output = concat!(
            "  401 S  /usr/bin/wine /Users/u/CrossOver/Bottles/Steam/drive_c/Program Files (x86)/Steam/steam.exe\n",
            "  402 S  /usr/bin/wine /Users/u/CrossOver/Bottles/Steam-Neighbor/drive_c/Program Files (x86)/Steam/steam.exe\n",
            "  403 S  /usr/bin/wine /Users/u/CrossOver/Bottles/Steam/drive_c/Program Files (x86)/Steam/steam.exe.backup\n",
            "  404 S  /usr/bin/wine C:\\Program Files (x86)\\Steam\\steam.exe\n",
        );

        let candidates = unix_game_candidates(output.as_bytes(), steam);
        assert_eq!(candidates, vec![401, 402, 404]);
        assert_eq!(
            lsof_process_ids(Some(0), b"p401\nftxt\np402\nf7\np404\nfmem\n", &candidates).unwrap(),
            vec![401, 404]
        );
    }
}

#[cfg(all(test, windows))]
mod tests {
    use super::*;

    #[test]
    fn terminate_game_dir_stops_only_the_matching_game_executable() {
        const CHILD: &str = "PERFECT_SYNC_TERMINATE_GAME_CHILD";
        const TEST: &str =
            "process::tests::terminate_game_dir_stops_only_the_matching_game_executable";

        if std::env::var_os(CHILD).is_some() {
            std::thread::sleep(Duration::from_secs(30));
            return;
        }

        let game_dir = tempfile::tempdir().unwrap();
        let game_executable = game_dir.path().join(GAME_EXE);
        std::fs::copy(std::env::current_exe().unwrap(), &game_executable).unwrap();
        let mut game = Command::new(&game_executable)
            .env(CHILD, "1")
            .args(["--exact", TEST, "--nocapture"])
            .spawn()
            .unwrap();
        let deadline = Instant::now() + Duration::from_secs(5);
        while !try_is_game_dir_running(game_dir.path()).unwrap() {
            assert!(Instant::now() < deadline, "game process was not detected");
            std::thread::sleep(Duration::from_millis(50));
        }

        assert!(terminate_game_dir(game_dir.path()).unwrap());
        assert!(!try_is_game_dir_running(game_dir.path()).unwrap());
        game.wait().unwrap();
    }

    #[test]
    fn windows_image_comparison_handles_unicode_at_prefix_boundaries() {
        let path = Path::new(r"C:\Game雪\Among Us.exe");
        assert!(same_windows_executable(path, Path::new(r"\\?\C:\Game雪\Among Us.exe")).unwrap());
        assert!(same_windows_executable(
            Path::new(r"C:\a雪\Among Us.exe"),
            Path::new(r"\\?\C:\a雪\Among Us.exe")
        )
        .unwrap());
    }

    const NO_CONSOLE_CHILD: &str = "PERFECT_SYNC_NO_CONSOLE_CHILD";
    const INTERACTIVE_CONSOLE_CHILD: &str = "PERFECT_SYNC_INTERACTIVE_CONSOLE_CHILD";
    const PATH_QUERY_CHILD: &str = "PERFECT_SYNC_PATH_QUERY_CHILD";
    const INVALID_STDIO_PARENT: &str = "PERFECT_SYNC_INVALID_STDIO_PARENT";
    const LAUNCH_TARGET: &str = "PERFECT_SYNC_LAUNCH_TARGET";

    #[link(name = "Kernel32")]
    extern "system" {
        fn GetConsoleWindow() -> isize;
        fn SetStdHandle(standard_handle: u32, handle: isize) -> i32;
    }

    struct OrdinaryThread;

    #[link(name = "advapi32")]
    extern "system" {
        fn LookupPrivilegeValueW(system: *const u16, name: *const u16, luid: *mut [u32; 2]) -> i32;
        fn ImpersonateSelf(level: i32) -> i32;
        fn RevertToSelf() -> i32;
        fn OpenThreadToken(
            thread: RawHandle,
            access: u32,
            as_self: i32,
            token: *mut RawHandle,
        ) -> i32;
        fn AdjustTokenPrivileges(
            token: RawHandle,
            disable_all: i32,
            state: RawHandle,
            length: u32,
            previous: RawHandle,
            returned: *mut u32,
        ) -> i32;
    }

    impl OrdinaryThread {
        fn without_debug_privilege() -> Self {
            #[link(name = "kernel32")]
            extern "system" {
                fn GetCurrentThread() -> RawHandle;
            }
            const SECURITY_IMPERSONATION: i32 = 2;
            const TOKEN_ADJUST_PRIVILEGES: u32 = 0x20;
            assert_ne!(unsafe { ImpersonateSelf(SECURITY_IMPERSONATION) }, 0);
            let scope = OrdinaryThread;
            let mut token = std::ptr::null_mut();
            assert_ne!(
                unsafe {
                    OpenThreadToken(GetCurrentThread(), TOKEN_ADJUST_PRIVILEGES, 1, &mut token)
                },
                0
            );
            let token = unsafe { OwnedHandle::from_raw_handle(token) };
            #[repr(C)]
            struct DisabledPrivilege {
                count: u32,
                luid: [u32; 2],
                attributes: u32,
            }
            let mut disabled = DisabledPrivilege {
                count: 1,
                luid: [0; 2],
                attributes: 0,
            };
            let name: Vec<_> = "SeDebugPrivilege\0".encode_utf16().collect();
            assert_ne!(
                unsafe {
                    LookupPrivilegeValueW(std::ptr::null(), name.as_ptr(), &mut disabled.luid)
                },
                0
            );
            assert_ne!(
                unsafe {
                    AdjustTokenPrivileges(
                        token.as_raw_handle(),
                        0,
                        std::ptr::addr_of_mut!(disabled).cast(),
                        0,
                        std::ptr::null_mut(),
                        std::ptr::null_mut(),
                    )
                },
                0
            );
            scope
        }
    }

    impl Drop for OrdinaryThread {
        fn drop(&mut self) {
            assert_ne!(unsafe { RevertToSelf() }, 0);
        }
    }

    fn deny_new_termination_handles(child: &Child) {
        #[link(name = "advapi32")]
        extern "system" {
            fn ConvertStringSecurityDescriptorToSecurityDescriptorW(
                text: *const u16,
                revision: u32,
                descriptor: *mut RawHandle,
                size: *mut u32,
            ) -> i32;
            fn SetKernelObjectSecurity(
                object: RawHandle,
                information: u32,
                descriptor: RawHandle,
            ) -> i32;
        }
        #[link(name = "kernel32")]
        extern "system" {
            fn LocalFree(memory: RawHandle) -> RawHandle;
        }
        const DACL_SECURITY_INFORMATION: u32 = 4;
        let text: Vec<u16> = "D:(D;;0x1;;;WD)(A;;0x00101000;;;WD)\0"
            .encode_utf16()
            .collect();
        let mut descriptor = std::ptr::null_mut();
        let converted = unsafe {
            ConvertStringSecurityDescriptorToSecurityDescriptorW(
                text.as_ptr(),
                1,
                &mut descriptor,
                std::ptr::null_mut(),
            )
        };
        assert_ne!(converted, 0);
        let applied = unsafe {
            SetKernelObjectSecurity(child.as_raw_handle(), DACL_SECURITY_INFORMATION, descriptor)
        };
        unsafe { LocalFree(descriptor) };
        assert_ne!(applied, 0);
    }

    #[test]
    fn game_launch_survives_parent_with_invalid_standard_handles() {
        const TEST_NAME: &str =
            "process::tests::game_launch_survives_parent_with_invalid_standard_handles";
        if std::env::var_os(LAUNCH_TARGET).is_some() {
            return;
        }
        if std::env::var_os(INVALID_STDIO_PARENT).is_some() {
            const STD_INPUT_HANDLE: u32 = -10_i32 as u32;
            const STD_OUTPUT_HANDLE: u32 = -11_i32 as u32;
            const STD_ERROR_HANDLE: u32 = -12_i32 as u32;
            const CLOSED_HANDLE_VALUE: isize = 0x1234;
            // SAFETY: this branch runs in an isolated subprocess created below.
            // Replacing its process-wide standard handles cannot affect the test
            // harness or another test process. The non-null values model stale
            // GUI-parent handles which cannot be inherited by a new child.
            unsafe {
                assert_ne!(SetStdHandle(STD_INPUT_HANDLE, CLOSED_HANDLE_VALUE), 0);
                assert_ne!(SetStdHandle(STD_OUTPUT_HANDLE, CLOSED_HANDLE_VALUE), 0);
                assert_ne!(SetStdHandle(STD_ERROR_HANDLE, CLOSED_HANDLE_VALUE), 0);
            }
            let executable = std::env::current_exe().unwrap();
            let mut launcher = launch(&LaunchSpec {
                program: executable,
                args: vec![OsString::from("--exact"), OsString::from(TEST_NAME)],
                cwd: std::env::current_dir().unwrap(),
                env: vec![(OsString::from(LAUNCH_TARGET), OsString::from("1"))],
                error: None,
            })
            .unwrap();
            assert!(launcher.child.wait().unwrap().success());
            return;
        }

        let output = Command::new(std::env::current_exe().unwrap())
            .env(INVALID_STDIO_PARENT, "1")
            .args(["--exact", TEST_NAME])
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{}{}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        );
    }

    #[test]
    fn process_paths_remove_verbatim_syntax() {
        use std::os::windows::ffi::OsStringExt;

        let decoded = |path| {
            let mut wide = win32_current_directory(std::path::Path::new(path));
            assert_eq!(wide.pop(), Some(0));
            OsString::from_wide(&wide)
        };
        assert_eq!(
            win32_conventional_path(std::path::Path::new(
                r"\\?\D:\Epic Games Games\AmongUs - TOU\EpicGamesStarter.exe"
            )),
            PathBuf::from(r"D:\Epic Games Games\AmongUs - TOU\EpicGamesStarter.exe")
        );
        assert_eq!(
            decoded(r"\\?\D:\Epic Games Games\AmongUs - TOU"),
            OsString::from(r"D:\Epic Games Games\AmongUs - TOU")
        );
        assert_eq!(
            decoded(r"\\?\UNC\server\share\Among Us"),
            OsString::from(r"\\server\share\Among Us")
        );
        assert_eq!(
            decoded(r"D:\SteamLibrary\Among Us"),
            OsString::from(r"D:\SteamLibrary\Among Us")
        );
    }

    #[test]
    fn spawned_helpers_have_no_console_window() {
        if std::env::var_os(NO_CONSOLE_CHILD).is_some() {
            // SAFETY: GetConsoleWindow has no parameters and returns the calling
            // process's console window handle, or zero when it has none.
            assert_eq!(unsafe { GetConsoleWindow() }, 0);
            return;
        }

        let output = command(std::env::current_exe().unwrap())
            .env(NO_CONSOLE_CHILD, "1")
            .args([
                "--exact",
                "process::tests::spawned_helpers_have_no_console_window",
            ])
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{}{}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        );
    }

    #[test]
    fn interactive_helpers_get_a_console_window() {
        if std::env::var_os(INTERACTIVE_CONSOLE_CHILD).is_some() {
            // SAFETY: GetConsoleWindow has no parameters and returns the calling
            // process's console window handle, or zero when it has none.
            assert_ne!(unsafe { GetConsoleWindow() }, 0);
            return;
        }

        let output = interactive_command(std::env::current_exe().unwrap())
            .env(INTERACTIVE_CONSOLE_CHILD, "1")
            .args([
                "--exact",
                "process::tests::interactive_helpers_get_a_console_window",
            ])
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{}{}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        );
    }
    #[test]
    fn path_specific_query_tracks_concurrent_game_directories_independently() {
        if std::env::var_os(PATH_QUERY_CHILD).is_some() {
            std::thread::sleep(std::time::Duration::from_secs(5));
            return;
        }

        let temp = tempfile::tempdir().unwrap();
        let first_dir = temp.path().join("雪 steam-profile");
        let second_dir = temp.path().join("雪 epic-profile");
        std::fs::create_dir(&first_dir).unwrap();
        std::fs::create_dir(&second_dir).unwrap();
        let current_executable = std::env::current_exe().unwrap();
        let first_executable = first_dir.join(GAME_EXE);
        let second_executable = second_dir.join(GAME_EXE);
        std::fs::copy(&current_executable, &first_executable).unwrap();
        std::fs::copy(&current_executable, &second_executable).unwrap();
        let spawn_game = |executable: &Path| {
            command(executable)
                .env(PATH_QUERY_CHILD, "1")
                .args([
                    "--exact",
                    "process::tests::path_specific_query_tracks_concurrent_game_directories_independently",
                ])
                .spawn()
                .unwrap()
        };
        let mut first = spawn_game(&first_executable);
        let mut second = spawn_game(&second_executable);
        deny_new_termination_handles(&second);
        let _ordinary = OrdinaryThread::without_debug_privilege();

        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(3);
        loop {
            if try_is_game_dir_running(&first_dir).unwrap()
                && try_is_game_dir_running(&second_dir).unwrap()
            {
                break;
            }
            assert!(
                std::time::Instant::now() < deadline,
                "concurrent copied Among Us.exe processes were not detected"
            );
            std::thread::sleep(std::time::Duration::from_millis(25));
        }

        assert!(terminate_game_dir(&first_dir).unwrap());
        first.wait().unwrap();
        assert!(!try_is_game_dir_running(&first_dir).unwrap());
        assert!(try_is_game_dir_running(&second_dir).unwrap());
        assert_eq!(
            terminate_game_dir(&second_dir).unwrap_err().kind(),
            io::ErrorKind::PermissionDenied
        );
        second.kill().unwrap();
        second.wait().unwrap();
    }
}
