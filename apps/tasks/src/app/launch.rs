//! The only way UI code starts a process (house rule 1): Windows' Task Manager, a Reopen and the restart after an
//! update go through a Launcher. app::main installs the Win32 one; every Harness test and scene records instead.
//! Folio and the browser get the user's rights whatever Tasks runs at (launch_route): a Tasks run as administrator
//! hands them to the desktop shell and never starts them with its own token.

use std::mem::ManuallyDrop;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use oled_shellmodel::startmenu::system_dir;
use oled_sys::pipe::Integrity;
use oled_ui::host::Proxy;
use windows::core::{w, Interface, BSTR, HSTRING, PCWSTR, PWSTR};
use windows::Win32::Foundation::{
    CloseHandle, ERROR_CALL_NOT_IMPLEMENTED, ERROR_FILE_NOT_FOUND, ERROR_NOT_ENOUGH_MEMORY, ERROR_PATH_NOT_FOUND, HWND,
};
use windows::Win32::System::Com::{
    CoAllowSetForegroundWindow, CoCreateInstance, CoInitializeEx, CoTaskMemFree, CoUninitialize, IDispatch,
    IServiceProvider, CLSCTX_INPROC_SERVER, CLSCTX_LOCAL_SERVER, COINIT_APARTMENTTHREADED,
};
use windows::Win32::System::Threading::{CreateProcessW, CREATE_NO_WINDOW, PROCESS_INFORMATION, STARTUPINFOW};
use windows::Win32::System::Variant::{VariantClear, VARIANT, VT_BSTR, VT_I4};
use windows::Win32::UI::Shell::{
    FileOpenDialog, IFileOpenDialog, ILCreateFromPathW, ILFree, IShellBrowser, IShellDispatch2, IShellFolderViewDual,
    IShellWindows, SHOpenFolderAndSelectItems, SID_STopLevelBrowser, ShellExecuteExW, ShellWindows, CSIDL_DESKTOP,
    FOS_FILEMUSTEXIST, FOS_FORCEFILESYSTEM, SEE_MASK_DOENVSUBST, SEE_MASK_FLAG_NO_UI, SEE_MASK_INVOKEIDLIST,
    SEE_MASK_NOASYNC, SHELLEXECUTEINFOW, SIGDN_FILESYSPATH, SVGIO_BACKGROUND, SWC_DESKTOP, SWFO_NEEDDISPATCH,
};
use windows::Win32::UI::WindowsAndMessaging::{
    AllowSetForegroundWindow, GetWindowThreadProcessId, ASFW_ANY, SW_SHOWNORMAL,
};

use super::access::{Prober, Win32Prober};

/// Err holds a Win32 or HRESULT code for the log.
pub trait Launcher: Send + Sync {
    /// taskmgr_file (never a bare name): CreateProcessW from an elevated Tasks (taskmgr_direct), else ShellExecuteExW,
    /// verb open, SW_SHOWNORMAL (Windows elevates it itself).
    fn open_taskmgr(&self) -> Result<(), u32>;
    /// ShellExecuteExW(launch, SEE_MASK_NOASYNC | SEE_MASK_FLAG_NO_UI); COM STA on the caller.
    fn open_launch(&self, launch: &str) -> Result<(), u32>;
    /// Opens a web address in the default browser, on a click only. The act of the band's Search online: the real
    /// launcher runs it off the UI thread and reports a failure as a LaunchFailed message; the default is open_launch.
    /// The browser gets the user's rights only: the real launcher asks the shell from its own process only when Tasks
    /// runs at medium (launch_route), and from any other level, or an unknown one, hands the address to the desktop
    /// shell or starts nothing.
    fn open_url(&self, url: &str) -> Result<(), u32> {
        self.open_launch(url)
    }
    /// CreateProcessW(current_exe, no arguments).
    fn restart_self(&self) -> Result<(), u32>;

    /// The Folio next to this Tasks: files.exe of an installed image (dock.exe, suite.json and files.exe beside
    /// tasks.exe); None for any other Tasks, and by default.
    fn files_beside(&self) -> Option<PathBuf> {
        None
    }
    /// Starts Folio on the folder of `file` with the file selected (files.exe --select <file>: Folio takes one target).
    /// The real launcher follows open_location's rule on the caller's thread (COM STA there).
    fn start_files(&self, files: &Path, file: &Path) -> Result<(), u32> {
        let _ = (files, file);
        Err(ERROR_CALL_NOT_IMPLEMENTED.0)
    }
    /// Opens the folder of `file` in the shell's own window with the file selected (SHOpenFolderAndSelectItems).
    fn select_in_shell(&self, file: &Path) -> Result<(), u32> {
        let _ = file;
        Err(ERROR_CALL_NOT_IMPLEMENTED.0)
    }
    /// Opens the folder of `file` with the file selected: in Folio when it sits beside this Tasks, else in the
    /// shell's window. Tasks does not read the dock's settings, so the choice is the installed image's alone.
    /// The real launcher starts Folio itself only when Tasks runs at medium (launch_route); from any other level, or
    /// an unknown one, the desktop shell starts it with the user's rights, and when the desktop shell cannot, the
    /// shell's own window opens instead: Tasks' administrator token never reaches Folio.
    fn open_location(&self, file: &Path) -> Result<(), u32> {
        file.parent().filter(|p| !p.as_os_str().is_empty()).ok_or(ERROR_PATH_NOT_FOUND.0)?;
        match self.files_beside() {
            Some(files) => self.start_files(&files, file),
            None => self.select_in_shell(file),
        }
    }
    /// The properties sheet of `file` (ShellExecuteExW, verb properties).
    fn show_properties(&self, file: &Path) -> Result<(), u32> {
        let _ = file;
        Err(ERROR_CALL_NOT_IMPLEMENTED.0)
    }
    /// What Run new task was given: a program, a folder, a document or an address, started with ShellExecuteExW (verb
    /// open) at Tasks' own level, never elevated. Called only after OK or Enter. A failure comes back as the code
    /// or, for the real launcher, as a LaunchFailed message.
    fn run_command(&self, text: &str) -> Result<(), u32> {
        let _ = text;
        Err(ERROR_CALL_NOT_IMPLEMENTED.0)
    }
    /// Run new task's "Browse...": the system's open-file dialog (no file-type filter) over the window `owner` (a
    /// window handle, 0 for none). The choice comes back as a BrowseDone message.
    fn browse_program(&self, owner: isize) -> Result<(), u32> {
        let _ = owner;
        Err(ERROR_CALL_NOT_IMPLEMENTED.0)
    }
}

/// AppMsg: the open-file dialog of Run new task ended; the path chosen, None when it was cancelled.
pub struct BrowseDone(pub Option<String>);

/// What Run new task hands to the shell: the file (a program, a folder, a document, an address) and its arguments.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RunTarget {
    pub file: String,
    pub params: String,
}

/// Splits what was typed into the file and its arguments, as the Run box does: a quoted start is the file up to the
/// closing quote; a text that names an existing path as a whole is that file; otherwise the first word is the file and
/// the rest its arguments. None for a blank text. `exists` tells whether a whole text is an existing path.
pub fn run_target(text: &str, exists: &dyn Fn(&str) -> bool) -> Option<RunTarget> {
    let text = text.trim();
    if text.is_empty() {
        return None;
    }
    if let Some(rest) = text.strip_prefix('"') {
        let (file, params) = rest.split_once('"').unwrap_or((rest, ""));
        return (!file.trim().is_empty())
            .then(|| RunTarget { file: file.trim().to_string(), params: params.trim().to_string() });
    }
    if !text.contains(char::is_whitespace) || exists(text) {
        return Some(RunTarget { file: text.to_string(), params: String::new() });
    }
    let (file, params) = text.split_once(char::is_whitespace).unwrap_or((text, ""));
    Some(RunTarget { file: file.to_string(), params: params.trim().to_string() })
}

/// The text with each %NAME% replaced by `lookup` of NAME; a name it does not know stays as written.
pub fn expand_env(text: &str, lookup: &dyn Fn(&str) -> Option<String>) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(start) = rest.find('%') {
        out.push_str(&rest[..start]);
        let after = &rest[start + 1..];
        match after.find('%') {
            Some(end) if end > 0 && lookup(&after[..end]).is_some() => {
                out.push_str(&lookup(&after[..end]).unwrap_or_default());
                rest = &after[end + 1..];
            }
            _ => {
                out.push('%');
                rest = after;
            }
        }
    }
    out.push_str(rest);
    out
}

/// AppMsg: an act that the real launcher ran off the UI thread failed with this code (the notice line says so).
pub struct LaunchFailed(pub u32);

/// Runs `job` on a new "tasks-act" thread in a COM single-threaded apartment (the shell's folder, properties and
/// URL launches need one and may wait for the launch to end), then tells `report` the code of a failure. The thread
/// is returned for a test to join.
pub fn run_in_apartment(
    job: impl FnOnce() -> Result<(), u32> + Send + 'static,
    report: Arc<dyn Fn(u32) + Send + Sync>,
) -> Option<std::thread::JoinHandle<()>> {
    let again = Arc::clone(&report);
    let spawned = std::thread::Builder::new().name("tasks-act".into()).spawn(move || {
        // SAFETY: paired with the CoUninitialize below when it succeeded; nothing else runs on this thread.
        let com = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) }.is_ok();
        if let Err(code) = job() {
            report(code);
        }
        if com {
            // SAFETY: this thread's CoInitializeEx succeeded above.
            unsafe { CoUninitialize() };
        }
    });
    match spawned {
        Ok(h) => Some(h),
        Err(e) => {
            oled_sys::log!("tasks: no launch thread ({e})");
            again(ERROR_NOT_ENOUGH_MEMORY.0);
            None
        }
    }
}

/// The real launcher; installed only by app::main. The acts the band asks for (folder, properties, web search) run
/// off the UI thread; a failure comes back through the proxy. Folio and the browser start from Tasks' process only
/// on the Direct route (Tasks at medium); otherwise the desktop shell starts them (desktop_open), never Tasks' token.
#[derive(Default)]
pub struct Win32Launcher {
    proxy: Mutex<Option<Proxy>>,
}

impl Win32Launcher {
    /// app::main: the window's proxy, once there is a window.
    pub fn attach(&self, p: Proxy) {
        *self.proxy.lock().unwrap_or_else(|e| e.into_inner()) = Some(p);
    }

    fn off_ui(&self, job: impl FnOnce() -> Result<(), u32> + Send + 'static) {
        let proxy = self.proxy.lock().unwrap_or_else(|e| e.into_inner()).clone();
        let report: Arc<dyn Fn(u32) + Send + Sync> = Arc::new(move |code| {
            if let Some(p) = &proxy {
                let _ = p.send(Box::new(LaunchFailed(code)));
            }
        });
        run_in_apartment(job, report);
    }
}

impl Launcher for Win32Launcher {
    fn open_taskmgr(&self) -> Result<(), u32> {
        let (file, dir) = taskmgr_start(system_dir()).ok_or(ERROR_PATH_NOT_FOUND.0)?;
        let (file, dir) = (HSTRING::from(file.as_os_str()), HSTRING::from(dir.as_os_str()));
        if taskmgr_direct(Win32Prober.own_level()) {
            create_process(&file, Some(&dir))
        } else {
            shell_execute(&file, Some(&dir), SEE_MASK_NOASYNC)
        }
    }

    fn open_launch(&self, launch: &str) -> Result<(), u32> {
        open_by_shell(launch)
    }

    fn open_url(&self, url: &str) -> Result<(), u32> {
        let url = HSTRING::from(url);
        self.off_ui(move || match launch_route(Win32Prober.own_level()) {
            Route::Direct => open_by_shell(&url.to_string()),
            Route::DesktopShell => desktop_open(&url, None, None),
        });
        Ok(())
    }

    fn run_command(&self, text: &str) -> Result<(), u32> {
        let text = text.to_string();
        self.off_ui(move || run_by_shell(&text));
        Ok(())
    }

    fn browse_program(&self, owner: isize) -> Result<(), u32> {
        let proxy = self.proxy.lock().unwrap_or_else(|e| e.into_inner()).clone();
        let spawned = std::thread::Builder::new().name("tasks-browse".into()).spawn(move || {
            // SAFETY: paired with the CoUninitialize below when it succeeded; nothing else runs on this thread.
            let com = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) }.is_ok();
            let path = pick_file(owner);
            if let Some(p) = &proxy {
                let _ = p.send(Box::new(BrowseDone(path)));
            }
            if com {
                // SAFETY: this thread's CoInitializeEx succeeded above.
                unsafe { CoUninitialize() };
            }
        });
        spawned.map(|_| ()).map_err(|_| ERROR_NOT_ENOUGH_MEMORY.0)
    }

    fn open_location(&self, file: &Path) -> Result<(), u32> {
        file.parent().filter(|p| !p.as_os_str().is_empty()).ok_or(ERROR_PATH_NOT_FOUND.0)?;
        let (file, files) = (file.to_path_buf(), self.files_beside());
        self.off_ui(move || match (files, launch_route(Win32Prober.own_level())) {
            (Some(files), Route::Direct) => start_files_at(&files, &file),
            (Some(files), Route::DesktopShell) => files_through_desktop(&files, &file),
            (None, _) => select_item(&file),
        });
        Ok(())
    }

    fn show_properties(&self, file: &Path) -> Result<(), u32> {
        let file = file.to_path_buf();
        self.off_ui(move || properties_of(&file));
        Ok(())
    }

    fn restart_self(&self) -> Result<(), u32> {
        let exe = std::env::current_exe().map_err(|e| e.raw_os_error().map_or(1, |c| c as u32))?;
        create_process(&HSTRING::from(exe.as_os_str()), None)
    }

    fn files_beside(&self) -> Option<PathBuf> {
        let tasks = std::env::current_exe().ok()?;
        files_beside_tasks(&tasks, &|p| p.is_file())
    }

    fn start_files(&self, files: &Path, file: &Path) -> Result<(), u32> {
        match launch_route(Win32Prober.own_level()) {
            Route::Direct => start_files_at(files, file),
            Route::DesktopShell => files_through_desktop(files, file),
        }
    }

    fn select_in_shell(&self, file: &Path) -> Result<(), u32> {
        select_item(file)
    }
}

/// Run new task: the text split into file and arguments, then ShellExecuteExW with the verb open (never runas: the
/// program starts at Tasks' own level; one that asks for more is asked by Windows), the person's folder as the working
/// directory, no UI on a failure. COM STA on the caller.
fn run_by_shell(text: &str) -> Result<(), u32> {
    let env = |name: &str| std::env::var(name).ok();
    let target = run_target(text, &|p| Path::new(&expand_env(p, &env)).exists()).ok_or(ERROR_FILE_NOT_FOUND.0)?;
    let file = HSTRING::from(target.file.as_str());
    let params = HSTRING::from(target.params.as_str());
    let dir = std::env::var_os("USERPROFILE").map(|d| HSTRING::from(d.to_string_lossy().as_ref()));
    let mut sei = SHELLEXECUTEINFOW {
        cbSize: std::mem::size_of::<SHELLEXECUTEINFOW>() as u32,
        fMask: SEE_MASK_NOASYNC | SEE_MASK_FLAG_NO_UI | SEE_MASK_DOENVSUBST,
        lpVerb: w!("open"),
        lpFile: PCWSTR(file.as_ptr()),
        lpParameters: if target.params.is_empty() { PCWSTR::null() } else { PCWSTR(params.as_ptr()) },
        lpDirectory: dir.as_ref().map_or(PCWSTR::null(), |d| PCWSTR(d.as_ptr())),
        nShow: SW_SHOWNORMAL.0,
        ..Default::default()
    };
    // SAFETY: sei carries its cbSize; the strings (NUL-terminated HSTRINGs and a static) live for the call.
    unsafe { ShellExecuteExW(&mut sei) }.map_err(|e| e.code().0 as u32)
}

/// The open-file dialog over `owner`, files of the file system only, no file-type filter; the path chosen, None when
/// it was cancelled or could not be shown. COM STA on the caller.
fn pick_file(owner: isize) -> Option<String> {
    // SAFETY: plain COM calls on interfaces created here; the path string the dialog hands out is copied, then freed.
    unsafe {
        let dialog: IFileOpenDialog = CoCreateInstance(&FileOpenDialog, None, CLSCTX_INPROC_SERVER).ok()?;
        let options = dialog.GetOptions().ok()?;
        dialog.SetOptions(options | FOS_FORCEFILESYSTEM | FOS_FILEMUSTEXIST).ok()?;
        dialog.Show(Some(HWND(owner as *mut core::ffi::c_void))).ok()?;
        let item = dialog.GetResult().ok()?;
        let name = item.GetDisplayName(SIGDN_FILESYSPATH).ok()?;
        let path = name.to_string().ok();
        CoTaskMemFree(Some(name.0 as *const core::ffi::c_void));
        path
    }
}

/// ShellExecuteExW(launch) with the verb open, no UI on a failure; COM STA on the caller.
fn open_by_shell(launch: &str) -> Result<(), u32> {
    shell_execute(&HSTRING::from(launch), None, SEE_MASK_NOASYNC | SEE_MASK_FLAG_NO_UI)
}

/// files.exe on the file's folder with the file selected, in its own folder (never the file's, which a lingering Folio
/// would then hold open).
fn start_files_at(files: &Path, file: &Path) -> Result<(), u32> {
    let line = format!("\"{}\" {}", files.display(), files_args(file));
    let dir = files.parent().map(|d| HSTRING::from(d.as_os_str()));
    create_process_line(&HSTRING::from(files.as_os_str()), &line, dir.as_ref())
}

/// files.exe on the file's folder with the file selected, started by the desktop shell in its own folder (as
/// start_files_at), with the user's rights; when the desktop shell cannot start it, the shell's own window on the
/// file's folder, which Explorer opens at its own level. Never CreateProcessW. COM STA on the caller.
fn files_through_desktop(files: &Path, file: &Path) -> Result<(), u32> {
    let dir = files.parent().map(|d| HSTRING::from(d.as_os_str()));
    let args = HSTRING::from(files_args(file).as_str());
    desktop_open(&HSTRING::from(files.as_os_str()), Some(&args), dir.as_ref()).or_else(|code| {
        oled_sys::log!("tasks: the desktop shell did not start Folio ({code:#010x}); the shell's window opens");
        select_item(file)
    })
}

/// Starts `file` (a program or a web address) with `args`, in `dir` when given, through the desktop shell, so that
/// Explorer runs it with the user's rights and never with Tasks' token: IShellWindows::FindWindowSW(CSIDL_DESKTOP) ->
/// IServiceProvider::QueryService(SID_STopLevelBrowser) -> IShellBrowser::QueryActiveShellView ->
/// IShellView::GetItemObject(SVGIO_BACKGROUND) as IShellFolderViewDual -> Application as IShellDispatch2 ->
/// ShellExecute, verb open, SW_SHOWNORMAL. Explorer is first given the foreground right that Tasks holds from the
/// click, so the program opens in front. Err when the desktop shell cannot be reached or refuses. COM STA on the
/// caller.
fn desktop_open(file: &HSTRING, args: Option<&HSTRING>, dir: Option<&HSTRING>) -> Result<(), u32> {
    let run = || -> windows::core::Result<()> {
        // SAFETY: COM STA on the caller; every interface is used on this thread only and released when it goes out
        // of scope; the VARIANTs given by pointer outlive the calls; hwnd is only read back as a window handle.
        unsafe {
            let windows: IShellWindows = CoCreateInstance(&ShellWindows, None, CLSCTX_LOCAL_SERVER)?;
            let (loc, root) = (Arg::i4(CSIDL_DESKTOP as i32), Arg::empty());
            let mut hwnd = 0i32;
            let desktop = windows.FindWindowSW(&loc.0, &root.0, SWC_DESKTOP, &mut hwnd, SWFO_NEEDDISPATCH)?;
            let browser: IShellBrowser = desktop.cast::<IServiceProvider>()?.QueryService(&SID_STopLevelBrowser)?;
            let background: IDispatch = browser.QueryActiveShellView()?.GetItemObject(SVGIO_BACKGROUND)?;
            let shell: IShellDispatch2 = background.cast::<IShellFolderViewDual>()?.Application()?.cast()?;
            let mut explorer = 0u32;
            GetWindowThreadProcessId(HWND(hwnd as isize as *mut core::ffi::c_void), Some(&mut explorer));
            if explorer == 0 || AllowSetForegroundWindow(explorer).is_err() {
                let _ = AllowSetForegroundWindow(ASFW_ANY);
            }
            let _ = CoAllowSetForegroundWindow(&shell, None);
            let (args, dir) = (Arg::opt_text(args), Arg::opt_text(dir));
            let (verb, show) = (Arg::text(&HSTRING::from("open")), Arg::i4(SW_SHOWNORMAL.0));
            shell.ShellExecute(&BSTR::from_wide(file), &args.0, &dir.0, &verb.0, &show.0)
        }
    };
    run().map_err(|e| e.code().0 as u32)
}

/// A VARIANT argument of the desktop shell's automation calls, cleared (VariantClear) when it is dropped.
struct Arg(VARIANT);

impl Arg {
    /// VT_EMPTY: an optional argument left out.
    fn empty() -> Self {
        Arg(VARIANT::default())
    }

    fn i4(n: i32) -> Self {
        let mut v = VARIANT::default();
        // SAFETY: v is a zeroed VARIANT (VT_EMPTY); the type tag and its union member are written together.
        unsafe {
            let inner = &mut *v.Anonymous.Anonymous;
            inner.vt = VT_I4;
            inner.Anonymous.lVal = n;
        }
        Arg(v)
    }

    fn text(s: &HSTRING) -> Self {
        let mut v = VARIANT::default();
        // SAFETY: as in i4; the BSTR belongs to the VARIANT, which VariantClear frees when it is dropped.
        unsafe {
            let inner = &mut *v.Anonymous.Anonymous;
            inner.vt = VT_BSTR;
            inner.Anonymous.bstrVal = ManuallyDrop::new(BSTR::from_wide(s));
        }
        Arg(v)
    }

    fn opt_text(s: Option<&HSTRING>) -> Self {
        s.map_or_else(Self::empty, Self::text)
    }
}

impl Drop for Arg {
    fn drop(&mut self) {
        // SAFETY: self.0 is a VARIANT built by the constructors above and owned here.
        let _ = unsafe { VariantClear(&mut self.0) };
    }
}

/// The shell's window on the file's folder with the file selected; COM STA on the caller.
fn select_item(file: &Path) -> Result<(), u32> {
    let wide = HSTRING::from(file.as_os_str());
    // SAFETY: wide is NUL-terminated and lives for the call; the item list it returns is freed once below.
    let item = unsafe { ILCreateFromPathW(PCWSTR(wide.as_ptr())) };
    if item.is_null() {
        return Err(ERROR_PATH_NOT_FOUND.0);
    }
    // SAFETY: item is a valid absolute item id list; a null folder with no children selects `item` in its folder.
    let done = unsafe { SHOpenFolderAndSelectItems(item, None, 0) };
    // SAFETY: item came from ILCreateFromPathW and is freed exactly once.
    unsafe { ILFree(Some(item)) };
    done.map_err(|e| e.code().0 as u32)
}

/// The properties sheet of the file; COM STA on the caller, which waits until the sheet is up (SEE_MASK_NOASYNC).
fn properties_of(file: &Path) -> Result<(), u32> {
    let wide = HSTRING::from(file.as_os_str());
    let mut sei = SHELLEXECUTEINFOW {
        cbSize: std::mem::size_of::<SHELLEXECUTEINFOW>() as u32,
        fMask: SEE_MASK_INVOKEIDLIST | SEE_MASK_NOASYNC,
        lpVerb: w!("properties"),
        lpFile: PCWSTR(wide.as_ptr()),
        nShow: SW_SHOWNORMAL.0,
        ..Default::default()
    };
    // SAFETY: sei carries its cbSize; the strings (a NUL-terminated HSTRING and a static) live for the call.
    unsafe { ShellExecuteExW(&mut sei) }.map_err(|e| e.code().0 as u32)
}

/// files.exe beside `tasks`: only in an installed image (dock.exe and suite.json beside tasks.exe) that also holds
/// files.exe. `is_file` is the seam.
pub fn files_beside_tasks(tasks: &Path, is_file: &dyn Fn(&Path) -> bool) -> Option<PathBuf> {
    let dir = tasks.parent()?;
    let installed = is_file(&dir.join("dock.exe")) && is_file(&dir.join("suite.json"));
    let files = dir.join("files.exe");
    (installed && is_file(&files)).then_some(files)
}

/// The arguments of files.exe for a file: --select and the file, quoted. Folio takes one target only and opens the
/// file's folder itself; a folder argument beside --select is refused (usage error).
pub fn files_args(file: &Path) -> String {
    format!("--select \"{}\"", file.display())
}

/// The URL of a web search for `name` and `suffix`: the words percent-encoded as UTF-8.
pub fn search_url(name: &str, suffix: &str) -> String {
    let words = format!("{name} {suffix}");
    let mut url = String::from("https://www.bing.com/search?q=");
    for b in words.trim().bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'~') {
            url.push(char::from(b));
        } else {
            url.push_str(&format!("%{b:02X}"));
        }
    }
    url
}

/// CreateProcessW(app, no arguments) with `dir` as its working directory, or the caller's when None.
fn create_process(app: &HSTRING, dir: Option<&HSTRING>) -> Result<(), u32> {
    // The command line is the quoted path alone.
    create_process_line(app, &format!("\"{app}\""), dir)
}

/// CreateProcessW(app, line) with `dir` as its working directory, or the caller's when None.
fn create_process_line(app: &HSTRING, line: &str, dir: Option<&HSTRING>) -> Result<(), u32> {
    // CreateProcessW may write into the command line, so it is a buffer of ours.
    let mut line: Vec<u16> = line.encode_utf16().chain(std::iter::once(0)).collect();
    let si = STARTUPINFOW { cb: std::mem::size_of::<STARTUPINFOW>() as u32, ..Default::default() };
    let mut pi = PROCESS_INFORMATION::default();
    // CREATE_NO_WINDOW is ignored for a program of the windows subsystem (tasks.exe and Task Manager are): it is passed
    // so that every process the suite starts carries it.
    // SAFETY: app and line are NUL-terminated and live for the call; si and pi are valid for it.
    unsafe {
        CreateProcessW(
            PCWSTR(app.as_ptr()),
            Some(PWSTR(line.as_mut_ptr())),
            None,
            None,
            false,
            CREATE_NO_WINDOW,
            None,
            dir.map_or(PCWSTR::null(), |d| PCWSTR(d.as_ptr())),
            &si,
            &mut pi,
        )
    }
    .map_err(|e| e.code().0 as u32)?;
    // SAFETY: both handles came from the successful CreateProcessW above and are closed once.
    unsafe {
        let _ = CloseHandle(pi.hThread);
        let _ = CloseHandle(pi.hProcess);
    }
    Ok(())
}

/// Windows' Task Manager: the file of `system_dir` (GetSystemDirectoryW), never the bare name, which ShellExecuteExW
/// would look for first in the working directory Tasks inherited from its starter, then along PATH.
pub fn taskmgr_file(system_dir: &Path) -> PathBuf {
    system_dir.join("Taskmgr.exe")
}

/// What Task Manager is started by: its file in the system directory and that directory as its working directory;
/// None when there is no system directory (nothing is started then, never a bare name).
pub fn taskmgr_start(system_dir: Option<PathBuf>) -> Option<(PathBuf, PathBuf)> {
    system_dir.map(|dir| (taskmgr_file(&dir), dir))
}

/// Whether a Tasks at `own` starts Task Manager with CreateProcessW: from High or System its manifest's
/// highestAvailable is met already and no per-user association of the shell is read on the way; from any other level,
/// or an unknown one, the shell starts it and shows Windows' elevation prompt.
pub fn taskmgr_direct(own: Option<Integrity>) -> bool {
    matches!(own, Some(Integrity::High | Integrity::System))
}

/// How the real launcher starts Folio and the browser (Open file location, Search online).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Route {
    /// From Tasks' own process (CreateProcessW for Folio, ShellExecuteExW for an address): Tasks has the user's rights.
    Direct,
    /// Through the desktop shell (Explorer, at the user's medium level), never with Tasks' token.
    DesktopShell,
}

/// The route of a Tasks at `own`: Direct only at medium. A Tasks run as administrator (High), as System, below medium
/// or unable to read its level hands Folio and the browser to the desktop shell, for the reason the Explorer restart
/// is refused from it: what it starts itself carries its token, not the user's rights.
pub fn launch_route(own: Option<Integrity>) -> Route {
    match own {
        Some(Integrity::Medium) => Route::Direct,
        _ => Route::DesktopShell,
    }
}

/// ShellExecuteExW(file) with the verb open and SW_SHOWNORMAL, `dir` as its working directory when given.
fn shell_execute(file: &HSTRING, dir: Option<&HSTRING>, mask: u32) -> Result<(), u32> {
    let mut sei = SHELLEXECUTEINFOW {
        cbSize: std::mem::size_of::<SHELLEXECUTEINFOW>() as u32,
        fMask: mask,
        lpVerb: w!("open"),
        lpFile: PCWSTR(file.as_ptr()),
        lpDirectory: dir.map_or(PCWSTR::null(), |d| PCWSTR(d.as_ptr())),
        nShow: SW_SHOWNORMAL.0,
        ..Default::default()
    };
    // SAFETY: sei carries its cbSize; the strings (a NUL-terminated HSTRING and a static) live for the call.
    unsafe { ShellExecuteExW(&mut sei) }.map_err(|e| e.code().0 as u32)
}

/// What a RecordingLauncher was asked.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LaunchReq {
    TaskMgr,
    Launch(String),
    RestartSelf,
    /// files.exe started on the file's folder with the file selected: (files.exe, file).
    FolioSelect(PathBuf, PathBuf),
    /// The shell's own window opened on the file's folder with the file selected.
    ShellSelect(PathBuf),
    Properties(PathBuf),
    /// Run new task was given this text (after OK or Enter).
    Run(String),
    /// Run new task's open-file dialog was asked for, over this window.
    Browse(isize),
}

/// Records every request and starts nothing; returns Ok(()). Every test and scene uses it.
#[derive(Default)]
pub struct RecordingLauncher {
    pub reqs: Mutex<Vec<LaunchReq>>,
    /// The Folio this launcher pretends sits beside Tasks (None: no installed image).
    pub files: Mutex<Option<PathBuf>>,
    /// The code run_command fails with (None: it succeeds).
    pub run_result: Mutex<Option<u32>>,
}

impl RecordingLauncher {
    fn push(&self, r: LaunchReq) {
        self.reqs.lock().unwrap_or_else(|p| p.into_inner()).push(r);
    }
}

impl Launcher for RecordingLauncher {
    fn open_taskmgr(&self) -> Result<(), u32> {
        self.push(LaunchReq::TaskMgr);
        Ok(())
    }

    fn open_launch(&self, launch: &str) -> Result<(), u32> {
        self.push(LaunchReq::Launch(launch.to_string()));
        Ok(())
    }

    fn restart_self(&self) -> Result<(), u32> {
        self.push(LaunchReq::RestartSelf);
        Ok(())
    }

    fn files_beside(&self) -> Option<PathBuf> {
        self.files.lock().unwrap_or_else(|p| p.into_inner()).clone()
    }

    fn start_files(&self, files: &Path, file: &Path) -> Result<(), u32> {
        self.push(LaunchReq::FolioSelect(files.to_path_buf(), file.to_path_buf()));
        Ok(())
    }

    fn select_in_shell(&self, file: &Path) -> Result<(), u32> {
        self.push(LaunchReq::ShellSelect(file.to_path_buf()));
        Ok(())
    }

    fn show_properties(&self, file: &Path) -> Result<(), u32> {
        self.push(LaunchReq::Properties(file.to_path_buf()));
        Ok(())
    }

    fn run_command(&self, text: &str) -> Result<(), u32> {
        self.push(LaunchReq::Run(text.to_string()));
        self.run_result.lock().unwrap_or_else(|p| p.into_inner()).map_or(Ok(()), Err)
    }

    fn browse_program(&self, owner: isize) -> Result<(), u32> {
        self.push(LaunchReq::Browse(owner));
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn never(_: &str) -> bool {
        false
    }

    #[test]
    fn run_text_splits_into_a_file_and_its_arguments() {
        let t = |s: &str, exists: &dyn Fn(&str) -> bool| run_target(s, exists).map(|r| (r.file, r.params));
        assert_eq!(t("notepad", &never), Some(("notepad".into(), "".into())));
        assert_eq!(t("  cmd /k dir  ", &never), Some(("cmd".into(), "/k dir".into())));
        assert_eq!(
            t("\"C:\\Program Files\\A B\\a.exe\" -x 1", &never),
            Some(("C:\\Program Files\\A B\\a.exe".into(), "-x 1".into()))
        );
        assert_eq!(t("\"C:\\a b\\c.exe\"", &never), Some(("C:\\a b\\c.exe".into(), "".into())));
        let whole = |p: &str| p == "C:\\Program Files\\A B\\a.exe";
        assert_eq!(
            t("C:\\Program Files\\A B\\a.exe", &whole),
            Some(("C:\\Program Files\\A B\\a.exe".into(), "".into()))
        );
        assert_eq!(
            t("C:\\Program Files\\A B\\a.exe", &never),
            Some(("C:\\Program".into(), "Files\\A B\\a.exe".into()))
        );
        assert_eq!(t("https://example.com/a b", &never), Some(("https://example.com/a".into(), "b".into())));
        assert_eq!(t("   ", &never), None);
        assert_eq!(t("\"\"", &never), None);
    }

    #[test]
    fn environment_names_expand_and_unknown_ones_stay() {
        let look = |n: &str| (n == "TEMP").then(|| "C:\\T".to_string());
        assert_eq!(expand_env("%TEMP%\\x.exe", &look), "C:\\T\\x.exe");
        assert_eq!(expand_env("%NOPE%\\x", &look), "%NOPE%\\x");
        assert_eq!(expand_env("100%", &look), "100%");
        assert_eq!(expand_env("a%%b", &look), "a%%b");
    }

    #[test]
    fn run_new_task_never_elevates() {
        let src = include_str!("launch.rs").replace("\r\n", "\n");
        let body = &src[src.find("fn run_by_shell(").unwrap()..];
        let body = &body[..body.find("\n}\n").unwrap()];
        let verb = ["run", "as"].concat();
        assert!(!body.contains(verb.as_str()), "no elevating verb");
        assert!(body.contains("w!(\"open\")"), "the verb is open");
        let default =
            &src[src.find("fn run_command(&self, text: &str) -> Result<(), u32> {\n        let _ = text;").unwrap()..];
        assert!(default[..200].contains("ERROR_CALL_NOT_IMPLEMENTED"), "a launcher that does not say starts nothing");
    }

    #[test]
    fn the_recording_launcher_records_a_run_and_a_browse_and_starts_nothing() {
        let l = RecordingLauncher::default();
        assert_eq!(l.run_command("notepad x.txt"), Ok(()));
        assert_eq!(l.browse_program(7), Ok(()));
        *l.run_result.lock().unwrap() = Some(2);
        assert_eq!(l.run_command("nope"), Err(2));
        let reqs = l.reqs.lock().unwrap().clone();
        assert_eq!(
            reqs,
            vec![LaunchReq::Run("notepad x.txt".into()), LaunchReq::Browse(7), LaunchReq::Run("nope".into())]
        );
    }

    #[test]
    fn recording_launcher_records_in_order() {
        let l = RecordingLauncher::default();
        assert_eq!(l.open_taskmgr(), Ok(()));
        assert_eq!(l.open_launch("shell:AppsFolder\\Orbit.App"), Ok(()));
        assert_eq!(l.restart_self(), Ok(()));
        let reqs = l.reqs.lock().unwrap().clone();
        assert_eq!(
            reqs,
            [LaunchReq::TaskMgr, LaunchReq::Launch("shell:AppsFolder\\Orbit.App".into()), LaunchReq::RestartSelf]
        );
    }

    /// The location opens in Folio only from an installed image that holds files.exe, else in the shell's window;
    /// either way once, on the file's folder.
    #[test]
    fn the_location_opens_in_folio_beside_tasks_else_in_the_shell() {
        let file = Path::new(r"C:\Apps\Ember\ember.exe");
        let l = RecordingLauncher::default();
        assert_eq!(l.open_location(file), Ok(()));
        *l.files.lock().unwrap() = Some(PathBuf::from(r"C:\Suite\files.exe"));
        assert_eq!(l.open_location(file), Ok(()));
        let reqs = l.reqs.lock().unwrap().clone();
        assert_eq!(
            reqs,
            [
                LaunchReq::ShellSelect(file.to_path_buf()),
                LaunchReq::FolioSelect(PathBuf::from(r"C:\Suite\files.exe"), file.to_path_buf()),
            ]
        );
        assert_eq!(l.open_location(Path::new("ember.exe")), Err(ERROR_PATH_NOT_FOUND.0), "no folder, nothing opens");
    }

    /// Folio is beside Tasks only in an installed image that has files.exe.
    #[test]
    fn folio_is_beside_tasks_only_in_an_installed_image() {
        let tasks = Path::new(r"C:\Suite\tasks.exe");
        let has =
            |names: &'static [&'static str]| move |p: &Path| names.iter().any(|n| p == Path::new(r"C:\Suite").join(n));
        let all = has(&["dock.exe", "suite.json", "files.exe"]);
        assert_eq!(files_beside_tasks(tasks, &all), Some(PathBuf::from(r"C:\Suite\files.exe")));
        assert_eq!(files_beside_tasks(tasks, &has(&["dock.exe", "files.exe"])), None, "no suite.json");
        assert_eq!(files_beside_tasks(tasks, &has(&["suite.json", "files.exe"])), None, "no dock.exe");
        assert_eq!(files_beside_tasks(tasks, &has(&["dock.exe", "suite.json"])), None, "no files.exe");
    }

    /// Folio gets the file alone after --select, quoted: it takes one target only and opens the file's folder with the
    /// file selected. A file in a drive root has no folder argument whose closing backslash would escape its quote.
    #[test]
    fn folio_is_given_the_file_alone() {
        assert_eq!(files_args(Path::new(r"C:\My Apps\Ember Pro.exe")), r#"--select "C:\My Apps\Ember Pro.exe""#);
        assert_eq!(files_args(Path::new(r"C:\ember.exe")), r#"--select "C:\ember.exe""#);
    }

    /// The search words are percent-encoded as UTF-8 and nothing else is left that a URL would read.
    #[test]
    fn the_search_url_encodes_the_words() {
        assert_eq!(search_url("Ember", "process"), "https://www.bing.com/search?q=Ember%20process");
        assert_eq!(
            search_url("caf\u{e9} & co/x?y=1#z", "processo"),
            "https://www.bing.com/search?q=caf%C3%A9%20%26%20co%2Fx%3Fy%3D1%23z%20processo"
        );
        assert_eq!(search_url("a+b%", "p"), "https://www.bing.com/search?q=a%2Bb%25%20p");
        assert_eq!(search_url("", "p"), "https://www.bing.com/search?q=p");
    }

    /// A shell act runs on its own COM apartment thread (never the caller's), and its failure is reported from there.
    #[test]
    fn a_shell_act_runs_in_its_own_apartment_and_reports_a_failure() {
        use windows::Win32::Foundation::S_FALSE;
        let caller = std::thread::current().id();
        let (tx, rx) = std::sync::mpsc::channel();
        let seen = tx.clone();
        let report: Arc<dyn Fn(u32) + Send + Sync> = Arc::new(move |code| {
            let _ = tx.send(("failed", code, std::thread::current().id()));
        });
        let handle = run_in_apartment(
            move || {
                // SAFETY: a second initialisation of the same mode only counts; it is undone right below.
                let again = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) };
                if again.is_ok() {
                    // SAFETY: paired with the successful call just above.
                    unsafe { CoUninitialize() };
                }
                let _ = seen.send(("com", u32::from(again == S_FALSE), std::thread::current().id()));
                Err(87)
            },
            report,
        )
        .expect("a thread");
        handle.join().expect("the thread ends");
        let first = rx.recv().expect("the job ran");
        let second = rx.recv().expect("the failure was reported");
        assert_eq!((first.0, first.1), ("com", 1), "the thread was in an apartment already (S_FALSE)");
        assert_eq!((second.0, second.1), ("failed", 87));
        assert_ne!(first.2, caller, "off the caller's thread");
    }

    /// Task Manager is the file of the system directory given, never a bare name that the shell would look up in the
    /// working directory first.
    #[test]
    fn taskmgr_is_the_file_of_the_system_directory() {
        let sys = Path::new(r"D:\OS\System32");
        let file = taskmgr_file(sys);
        assert!(file.is_absolute(), "{file:?}");
        assert_eq!(file.parent(), Some(sys));
        assert!(file.file_name().is_some_and(|n| n.eq_ignore_ascii_case("taskmgr.exe")), "{file:?}");
    }

    /// Task Manager starts from the system directory only, with that directory as its working directory; without a
    /// system directory nothing starts. The Win32 launcher takes both from `taskmgr_start(system_dir())`.
    #[test]
    fn taskmgr_starts_only_from_the_system_directory() {
        let sys = PathBuf::from(r"D:\OS\System32");
        let (file, dir) = taskmgr_start(Some(sys.clone())).unwrap();
        assert_eq!((file, dir), (taskmgr_file(&sys), sys));
        assert_eq!(taskmgr_start(None), None);
        let src = include_str!("launch.rs").replace("\r\n", "\n");
        let body = &src[src.find("fn open_taskmgr(&self) -> Result<(), u32> {\n        let (file, dir)").unwrap()..];
        let body = &body[..body.find("\n    }\n").unwrap()];
        assert!(body.contains("taskmgr_start(system_dir())"), "{body}");
        assert!(!body.contains("\"taskmgr") && !body.contains("\"Taskmgr"), "no bare name: {body}");
        assert!(body.contains("Some(&dir)"), "the working directory is passed: {body}");
    }

    /// Only an elevated Tasks starts Task Manager itself; any other, or one that cannot read its own level, goes
    /// through the shell and its elevation prompt.
    #[test]
    fn only_an_elevated_tasks_starts_taskmgr_itself() {
        assert!(taskmgr_direct(Some(Integrity::High)) && taskmgr_direct(Some(Integrity::System)));
        for own in [None, Some(Integrity::Untrusted), Some(Integrity::Low), Some(Integrity::Medium)] {
            assert!(!taskmgr_direct(own), "{own:?}");
        }
    }

    /// Folio and the browser start from Tasks' own process only at medium, the user's level; any other level, or one
    /// that cannot be read, hands them to the desktop shell.
    #[test]
    fn only_a_medium_tasks_starts_folio_and_the_browser_itself() {
        assert_eq!(launch_route(Some(Integrity::Medium)), Route::Direct);
        let others =
            [None, Some(Integrity::Untrusted), Some(Integrity::Low), Some(Integrity::High), Some(Integrity::System)];
        for own in others {
            assert_eq!(launch_route(own), Route::DesktopShell, "{own:?}");
        }
    }

    /// A Tasks run as administrator never hands its token to Folio or the browser: in the real launcher, Folio's
    /// CreateProcessW and the in-process ShellExecuteExW are reached on the Direct route only, the desktop shell on the
    /// other; the desktop shell's helpers start nothing in-process, and Folio's falls back to the shell's window alone.
    #[test]
    fn an_elevated_tasks_starts_folio_and_the_browser_through_the_desktop_shell() {
        let src = include_str!("launch.rs").replace("\r\n", "\n");
        let real = &src[src.find("impl Launcher for Win32Launcher {").unwrap()..];
        let body = |name: &str| {
            let b = &real[real.find(name).unwrap()..];
            b[..b.find("\n    }\n").unwrap()].to_string()
        };
        let acts = ["fn open_location(&self", "fn open_url(&self", "fn start_files(&self"];
        let direct = ["start_files_at(", "create_process", "open_by_shell(", "shell_execute("];
        for name in acts {
            let b = body(name);
            assert!(b.contains("launch_route(Win32Prober.own_level())"), "the route is read: {b}");
            assert!(b.contains("Route::DesktopShell"), "{b}");
            for line in b.lines().filter(|l| direct.iter().any(|c| l.contains(c))) {
                assert!(line.contains("Route::Direct"), "only the Direct route starts in-process: {line}");
            }
        }
        assert!(body(acts[0]).contains("Route::DesktopShell) => files_through_desktop(&files, &file)"), "Folio");
        assert!(body(acts[1]).contains("Route::DesktopShell => desktop_open(&url, None, None)"), "the address");
        assert!(body(acts[2]).contains("Route::DesktopShell => files_through_desktop(files, file)"), "Folio");
        let helper = |name: &str| {
            let h = &src[src.find(name).unwrap()..];
            h[..h.find("\n}\n").unwrap()].to_string()
        };
        let desktop = helper("fn desktop_open(");
        let chain = [
            "FindWindowSW(",
            "SID_STopLevelBrowser",
            "QueryActiveShellView()",
            "SVGIO_BACKGROUND",
            "IShellFolderViewDual",
            "IShellDispatch2",
            ".ShellExecute(",
            "\"open\"",
        ];
        for step in chain {
            assert!(desktop.contains(step), "{step}: {desktop}");
        }
        let folio = helper("fn files_through_desktop(");
        assert!(folio.contains("desktop_open(") && folio.contains("select_item(file)"), "{folio}");
        for h in [desktop, folio] {
            for own in ["CreateProcessW", "create_process", "ShellExecuteExW", "shell_execute(", "open_by_shell("] {
                assert!(!h.contains(own), "{own} in {h}");
            }
            assert!(!h.contains("start_files_at("), "{h}");
        }
    }
}
