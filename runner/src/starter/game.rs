// SPDX-License-Identifier: GPL-3.0-only
//! The started build and its game process, seen from outside: memory, modules, windows, and the
//! remote threads that load the DLL and call it (CreateRemoteThread with
//! LoadLibraryW, as Microsoft documents both).

use std::ffi::c_void;
use std::mem::{size_of, transmute, zeroed};
use std::ops::Deref;
use std::os::windows::ffi::OsStrExt;
use std::os::windows::io::{AsHandle, AsRawHandle, FromRawHandle, OwnedHandle};
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::AtomicBool;
use std::sync::atomic::Ordering::SeqCst;
use std::time::Duration;

use windows_sys::Win32::Foundation::{
    CloseHandle, DUPLICATE_SAME_ACCESS, DuplicateHandle, FILETIME, FreeLibrary, GetLastError,
    HANDLE, HWND, INVALID_HANDLE_VALUE, LPARAM, RECT, WAIT_OBJECT_0,
};
use windows_sys::Win32::System::Diagnostics::Debug::{ReadProcessMemory, WriteProcessMemory};
use windows_sys::Win32::System::Diagnostics::ToolHelp::{
    CreateToolhelp32Snapshot, MODULEENTRY32W, Module32FirstW, Module32NextW, PROCESSENTRY32W,
    Process32FirstW, Process32NextW, TH32CS_SNAPMODULE, TH32CS_SNAPPROCESS,
};
use windows_sys::Win32::System::LibraryLoader::{GetModuleHandleW, GetProcAddress, LoadLibraryW};
use windows_sys::Win32::System::Memory::{
    CreateFileMappingW, FILE_MAP_ALL_ACCESS, MEM_COMMIT, MEM_FREE, MEM_PRIVATE, MEM_RELEASE,
    MEM_RESERVE, MEMORY_BASIC_INFORMATION, MapViewOfFile, PAGE_GUARD, PAGE_NOACCESS,
    PAGE_READWRITE, VirtualAllocEx, VirtualFreeEx, VirtualQueryEx,
};
use windows_sys::Win32::System::SystemInformation::GetTickCount64;
use windows_sys::Win32::System::Threading::{
    CREATE_NO_WINDOW, CREATE_SUSPENDED, CreateRemoteThread, GetCurrentProcess, GetExitCodeProcess,
    GetExitCodeThread, GetProcessTimes, IsWow64Process, OpenProcess, PROCESS_CREATE_THREAD,
    PROCESS_DUP_HANDLE, PROCESS_QUERY_INFORMATION, PROCESS_SYNCHRONIZE, PROCESS_VM_OPERATION,
    PROCESS_VM_READ, PROCESS_VM_WRITE, QueryFullProcessImageNameW, WaitForSingleObject,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    EnumWindows, GW_OWNER, GetWindow, GetWindowRect, GetWindowThreadProcessId, IsWindowVisible,
    PostMessageW, SC_CLOSE, WM_SYSCOMMAND,
};

use super::tree::Tree;
use crate::shared::Shared;

/// What the build prints goes into these files.
pub const STDOUT: &str = "game-stdout.txt";
pub const STDERR: &str = "game-stderr.txt";
pub const DLL_NAME: &str = "runner_camera.dll";

/// How the title's image is found in the started process.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Image {
    /// A module whose name holds the start of the title's BLAKE3, or private
    /// memory with the title's PE header.
    Module,
    /// The dummy prints its fake image's address (tests only).
    Printed,
}

/// Everything needed to start a build.
#[derive(Clone, Debug)]
pub struct Target {
    pub exe: PathBuf,
    pub args: Vec<String>,
    /// The only changes to our own environment; `None` removes a name.
    pub env: Vec<(String, Option<String>)>,
    pub image: Image,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Module {
    pub name: String,
    pub base: u64,
    pub size: u64,
}

impl Module {
    pub fn holds(&self, address: u64) -> bool {
        (self.base..self.base + self.size).contains(&address)
    }
}

#[derive(Clone, Debug)]
pub struct Process {
    pub pid: u32,
    pub parent: u32,
    pub name: String,
}

fn wide(text: &std::ffi::OsStr) -> Vec<u16> {
    text.encode_wide().chain([0]).collect()
}

fn text(buffer: &[u16]) -> String {
    let end = buffer.iter().position(|c| *c == 0).unwrap_or(buffer.len());
    String::from_utf16_lossy(&buffer[..end])
}

pub(super) fn last_error(what: &str) -> String {
    // SAFETY: no arguments.
    format!("{what}: Windows error {}", unsafe { GetLastError() })
}

/// All running processes.
pub fn processes() -> Result<Vec<Process>, String> {
    let mut found = Vec::new();
    // SAFETY: the snapshot is closed; the entry has its size set.
    unsafe {
        let snapshot = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0);
        if snapshot == INVALID_HANDLE_VALUE {
            return Err(last_error("the process list can't be read"));
        }
        let mut e: PROCESSENTRY32W = zeroed();
        e.dwSize = size_of::<PROCESSENTRY32W>() as u32;
        let mut more = Process32FirstW(snapshot, &mut e);
        while more != 0 {
            let (pid, parent) = (e.th32ProcessID, e.th32ParentProcessID);
            found.push(Process { pid, parent, name: text(&e.szExeFile) });
            more = Process32NextW(snapshot, &mut e);
        }
        CloseHandle(snapshot);
    }
    if found.is_empty() { Err("the process list is empty".into()) } else { Ok(found) }
}

/// One process of the started tree. While it is open here, Windows does not
/// give its process ID to another one.
pub struct Member {
    handle: OwnedHandle,
    pub pid: u32,
    /// The path of its program, which Windows no longer tells after its end.
    path: String,
    /// Its window was asked to close.
    asked: bool,
}

/// The started build, and which process of its tree is the game: the started
/// one, or one that it has started. All that is done to "the game" goes to
/// that process ([`Deref`]).
pub struct Game {
    tree: Tree,
    /// The started process, then the others that were seen in its tree.
    members: Vec<Member>,
    /// How many processes the tree had had at the last look.
    looked: u32,
    /// Which of them is the game, once it is known.
    game: Option<usize>,
}

impl Deref for Game {
    type Target = Member;

    /// The started process, as long as the game is not known.
    fn deref(&self) -> &Member {
        &self.members[self.game.unwrap_or(0)]
    }
}

impl Game {
    /// Starts the build in the folder `out`, with its output going there too.
    /// When the runner itself is elevated, launches the build with a restricted
    /// Medium-integrity LUA token so untrusted community builds do not inherit
    /// administrator rights.
    pub fn start(target: &Target, out: &Path) -> Result<Game, String> {
        let failed = |e: String| format!("{} did not start: {e}", target.exe.display());
        if deelevate::is_process_elevated() {
            return deelevate::spawn_deelevated(target, out).map_err(failed);
        }
        let file =
            |name: &str| std::fs::File::create(out.join(name)).map_err(|e| format!("{name}: {e}"));
        let mut c = std::process::Command::new(&target.exe);
        c.args(&target.args).current_dir(out);
        for (name, value) in &target.env {
            match value {
                Some(value) => c.env(name, value),
                None => c.env_remove(name),
            };
        }
        c.stdin(std::process::Stdio::null());
        c.stdout(file(STDOUT)?).stderr(file(STDERR)?);
        // Its own hidden console: a Ctrl+C for the runner is not one for it.
        // It runs only once it is in the job, so that no child is missed.
        c.creation_flags(CREATE_NO_WINDOW | CREATE_SUSPENDED);
        let mut child = c.spawn().map_err(|e| failed(e.to_string()))?;
        let started = Tree::of(&child).and_then(|tree| {
            let handle = child.as_handle().try_clone_to_owned().map_err(|e| e.to_string())?;
            Ok((tree, Member::new(handle, child.id())))
        });
        match started {
            Ok((tree, member)) => Ok(Game { tree, members: vec![member], looked: 0, game: None }),
            Err(e) => {
                let _ = child.kill();
                Err(failed(e))
            }
        }
    }

    /// The build has started other processes, and none of them all is known as
    /// the game yet.
    pub fn is_unclear(&self) -> bool {
        self.game.is_none() && self.members.len() > 1
    }

    /// The started process is not the game, or may not be.
    pub fn is_tree(&self) -> bool {
        self.game.map_or_else(|| self.is_unclear(), |i| i > 0)
    }

    /// Opens the processes that are new in the tree, and answers with them.
    /// Windows adds a console host to a console program, and its crash reporter
    /// to one that crashes. They do not count: the build has not started them.
    pub fn look_around(&mut self) -> Vec<String> {
        let mut new = vec![];
        let ever = self.tree.ever();
        if ever == self.looked {
            return new;
        }
        self.looked = ever;
        for pid in self.tree.pids() {
            if self.members.iter().all(|m| m.pid != pid)
                && let Some(member) = Member::open(pid)
                && self.tree.holds(member.handle())
                && !member.is_from_windows()
            {
                new.push(member.text());
                self.members.push(member);
            }
        }
        new
    }

    /// The started process first.
    pub fn members(&self) -> &[Member] {
        &self.members
    }

    /// The process that is the game from now on. If it is the started one, the
    /// tree no longer ends with the runner.
    pub fn is(&mut self, member: usize) -> Result<(), String> {
        self.game = Some(member);
        if member == 0 { self.let_go() } else { Ok(()) }
    }

    /// Whatever still runs stays when the runner ends.
    pub fn let_go(&self) -> Result<(), String> {
        self.tree.ends_with_us(false)
    }

    /// The process `pid`, if the build has started it or is it.
    pub fn of_tree(&self, pid: u32) -> Option<Member> {
        // Nothing of another program is opened.
        let listed = self.tree.pids().contains(&pid);
        let member = listed.then(|| Member::open(pid))??;
        (self.tree.holds(member.handle()) && !member.is_from_windows()).then_some(member)
    }

    /// Whether a process of the tree runs.
    pub fn runs(&mut self) -> bool {
        self.look_around();
        self.members.iter().any(|m| m.exit_code().is_none())
    }

    /// Ends the whole tree by force.
    pub fn end_tree(&self) {
        self.tree.end();
    }

    /// The exit code, once the game has ended. As long as nobody knows which
    /// process is the game, the whole tree must have ended, and the code is
    /// that of the started process.
    pub fn ended(&mut self) -> Option<u32> {
        let code = self.exit_code()?;
        // Looked at after its end: it can start nothing more.
        if self.game.is_none() && self.runs() { None } else { Some(code) }
    }

    /// Total kernel + user CPU time of the game process in seconds, and of the
    /// whole tree as long as the game is not known.
    pub fn cpu_seconds(&self) -> Result<f64, String> {
        if self.is_unclear() {
            return self
                .tree
                .cpu_seconds()
                .ok_or_else(|| last_error("reading the tree's CPU time"));
        }
        let mut created: FILETIME = unsafe { zeroed() };
        let mut exited: FILETIME = unsafe { zeroed() };
        let mut kernel: FILETIME = unsafe { zeroed() };
        let mut user: FILETIME = unsafe { zeroed() };
        // SAFETY: valid process handle and output structs.
        let ok = unsafe {
            GetProcessTimes(self.handle(), &mut created, &mut exited, &mut kernel, &mut user)
        };
        if ok == 0 {
            return Err(last_error("reading process CPU times"));
        }
        let ticks =
            |ft: FILETIME| (u64::from(ft.dwHighDateTime) << 32) | u64::from(ft.dwLowDateTime);
        Ok((ticks(kernel) + ticks(user)) as f64 * 1e-7)
    }
}

impl Member {
    fn new(handle: OwnedHandle, pid: u32) -> Member {
        let mut path = [0; 1024];
        let mut size = path.len() as u32;
        // SAFETY: a valid handle; writes at most `size` characters.
        unsafe {
            QueryFullProcessImageNameW(handle.as_raw_handle(), 0, path.as_mut_ptr(), &mut size)
        };
        Member { handle, pid, path: text(&path), asked: false }
    }

    fn open(pid: u32) -> Option<Member> {
        let rights = PROCESS_QUERY_INFORMATION
            | PROCESS_SYNCHRONIZE
            | PROCESS_VM_OPERATION
            | PROCESS_VM_READ
            | PROCESS_VM_WRITE
            | PROCESS_CREATE_THREAD
            | PROCESS_DUP_HANDLE;
        // SAFETY: the handle is our own if there is one.
        unsafe {
            let handle = OpenProcess(rights, 0, pid);
            let handle = (!handle.is_null()).then(|| OwnedHandle::from_raw_handle(handle))?;
            Some(Member::new(handle, pid))
        }
    }

    fn handle(&self) -> HANDLE {
        self.handle.as_raw_handle()
    }

    /// The exit code, once this process has ended.
    pub fn exit_code(&self) -> Option<u32> {
        let mut code = 0;
        // SAFETY: a valid handle; writes one number.
        let ended = unsafe {
            WaitForSingleObject(self.handle(), 0) == WAIT_OBJECT_0
                && GetExitCodeProcess(self.handle(), &mut code) != 0
        };
        ended.then_some(code)
    }

    fn is_from_windows(&self) -> bool {
        let root = std::env::var("SystemRoot").unwrap_or(r"C:\Windows".into());
        ["conhost.exe", "WerFault.exe"]
            .iter()
            .any(|name| self.path.eq_ignore_ascii_case(&format!(r"{root}\System32\{name}")))
    }

    /// The file name of its program.
    pub fn name(&self) -> &str {
        self.path.rsplit('\\').next().unwrap_or_default()
    }

    pub fn text(&self) -> String {
        format!("process {} ({})", self.pid, self.name())
    }

    pub fn read(&self, at: u64, buffer: &mut [u8]) -> Result<(), String> {
        let mut done = 0;
        // SAFETY: writes at most the buffer's length.
        let ok = unsafe {
            ReadProcessMemory(
                self.handle(),
                at as *const c_void,
                buffer.as_mut_ptr().cast(),
                buffer.len(),
                &mut done,
            )
        };
        if ok == 0 || done != buffer.len() {
            return Err(last_error(&format!("reading {at:#x}")));
        }
        Ok(())
    }

    pub fn read_u32(&self, at: u64) -> Result<u32, String> {
        let mut b = [0; 4];
        self.read(at, &mut b).map(|()| u32::from_le_bytes(b))
    }

    pub fn read_u64(&self, at: u64) -> Result<u64, String> {
        let mut b = [0; 8];
        self.read(at, &mut b).map(|()| u64::from_le_bytes(b))
    }

    /// The pages around `at` that are alike, or none past the last address.
    fn region(&self, at: u64) -> Option<MEMORY_BASIC_INFORMATION> {
        // SAFETY: fills one structure.
        unsafe {
            let mut m: MEMORY_BASIC_INFORMATION = zeroed();
            let size = size_of::<MEMORY_BASIC_INFORMATION>();
            (VirtualQueryEx(self.handle(), at as *const c_void, &mut m, size) != 0).then_some(m)
        }
    }

    /// The protection of the page at `at`; 0 if it can't be told.
    pub fn protection(&self, at: u64) -> u32 {
        self.region(at).map_or(0, |m| m.Protect)
    }

    /// Whether there is any memory at `at`.
    pub fn is_taken(&self, at: u64) -> bool {
        self.region(at).is_some_and(|m| m.State != MEM_FREE)
    }

    /// Where the private memory blocks start that can be read there.
    pub fn private_blocks(&self) -> Vec<u64> {
        let (mut found, mut at) = (vec![], 0);
        while let Some(m) = self.region(at) {
            let start = m.BaseAddress as u64;
            if m.AllocationBase == m.BaseAddress
                && (m.State, m.Type) == (MEM_COMMIT, MEM_PRIVATE)
                && m.Protect & (PAGE_GUARD | PAGE_NOACCESS) == 0
            {
                found.push(start);
            }
            at = start + m.RegionSize as u64;
        }
        found
    }

    pub fn modules(&self) -> Result<Vec<Module>, String> {
        let mut found = Vec::new();
        // SAFETY: the snapshot is closed; the entry has its size set.
        unsafe {
            // The call fails while the process changes its module list.
            let snapshot = (0..50)
                .find_map(|_| {
                    let s = CreateToolhelp32Snapshot(TH32CS_SNAPMODULE, self.pid);
                    if s != INVALID_HANDLE_VALUE {
                        return Some(s);
                    }
                    std::thread::sleep(Duration::from_millis(20));
                    None
                })
                .ok_or_else(|| last_error("the module list can't be read"))?;
            let mut e: MODULEENTRY32W = zeroed();
            e.dwSize = size_of::<MODULEENTRY32W>() as u32;
            let mut more = Module32FirstW(snapshot, &mut e);
            while more != 0 {
                found.push(Module {
                    name: text(&e.szModule),
                    base: e.modBaseAddr as u64,
                    size: u64::from(e.modBaseSize),
                });
                more = Module32NextW(snapshot, &mut e);
            }
            CloseHandle(snapshot);
        }
        // An empty list proves nothing about our DLL.
        if found.is_empty() { Err("the module list is empty".into()) } else { Ok(found) }
    }

    /// Starts `code` with one argument on a new thread of this process.
    ///
    /// # Safety
    /// `code` is a function of this process that takes the argument.
    unsafe fn start(&self, what: &str, code: u64, argument: u64) -> Result<OwnedHandle, String> {
        // SAFETY: as promised by the caller; the thread's handle is our own.
        unsafe {
            let code: unsafe extern "system" fn(*mut c_void) -> u32 = transmute(code as usize);
            let thread = CreateRemoteThread(
                self.handle(),
                std::ptr::null(),
                0,
                Some(code),
                argument as *const c_void,
                0,
                std::ptr::null_mut(),
            );
            if thread.is_null() {
                return Err(last_error(&format!("{what}: CreateRemoteThread")));
            }
            Ok(OwnedHandle::from_raw_handle(thread))
        }
    }

    /// Runs `code` with one argument on a new thread of this process and waits
    /// for its answer.
    ///
    /// # Safety
    /// `code` is a function of this process that takes the argument.
    unsafe fn thread(
        &self,
        what: &str,
        code: u64,
        argument: u64,
        wait: Duration,
    ) -> Result<u32, String> {
        // SAFETY: as promised by the caller.
        let thread = unsafe { self.start(what, code, argument) }?;
        answer(what, &thread, wait)
    }

    /// Whether this is a 64-bit program, as the runner is. Windows gives a
    /// 32-bit one its own user32 and kernel32, at other addresses.
    fn is_64_bit(&self) -> bool {
        let mut is_32_bit = 0;
        // SAFETY: a valid handle; writes one number.
        unsafe { IsWow64Process(self.handle(), &mut is_32_bit) != 0 && is_32_bit == 0 }
    }

    /// Lets this process, which has the focus, put `window` in front.
    pub fn hand_focus_to(&self, window: HWND) -> Result<(), String> {
        let what = "putting the game's window in front";
        // A launcher or a helper of the build can be a 32-bit program. A
        // thread that starts at our address of the function would crash it.
        if !self.is_64_bit() {
            return Err(format!("{what}: {} is a 32-bit program", self.text()));
        }
        let code = system(windows_sys::core::w!("user32.dll"), c"SetForegroundWindow")?;
        // SAFETY: a 64-bit process with a window has user32, at the same
        // address as here; the function takes one window.
        match unsafe { self.thread(what, code, window as u64, Duration::from_secs(1)) }? {
            0 => Err(format!("{what}: Windows refused it")),
            _ => Ok(()),
        }
    }

    /// Runs `code` on a new thread of this process, the game, and waits for
    /// its answer. `bytes` are copied into the game, and their address is the
    /// argument.
    fn call(&self, what: &str, code: u64, bytes: &[u8], wait: Duration) -> Result<u32, String> {
        // SAFETY: the memory and the thread are the game's own; the memory is
        // freed only when no thread of the game can read it.
        unsafe {
            let mut place = std::ptr::null_mut();
            let free = |place| {
                if !bytes.is_empty() {
                    VirtualFreeEx(self.handle(), place, 0, MEM_RELEASE);
                }
            };
            if !bytes.is_empty() {
                let kind = MEM_COMMIT | MEM_RESERVE;
                place = VirtualAllocEx(
                    self.handle(),
                    std::ptr::null(),
                    bytes.len(),
                    kind,
                    PAGE_READWRITE,
                );
                if place.is_null() {
                    return Err(last_error(&format!("{what}: no memory in the game")));
                }
                let from = bytes.as_ptr().cast();
                let done = WriteProcessMemory(
                    self.handle(),
                    place,
                    from,
                    bytes.len(),
                    std::ptr::null_mut(),
                );
                if done == 0 {
                    // The reason first: freeing can change Windows' last error.
                    let why = last_error(&format!("{what}: writing into the game"));
                    free(place);
                    return Err(why);
                }
            }
            // A thread that did not start reads nothing: the memory used to
            // stay in the game, once for each call that failed like this.
            let thread = self.start(what, code, place as u64).inspect_err(|_| free(place))?;
            // Without an answer it stays, because the thread may still read it.
            let answer = answer(what, &thread, wait)?;
            free(place);
            Ok(answer)
        }
    }
}

/// What a thread of [`Member::start`] answers, if it ends within `wait`.
fn answer(what: &str, thread: &OwnedHandle, wait: Duration) -> Result<u32, String> {
    let mut answer = 0;
    // SAFETY: a valid handle; writes one number.
    let answered = unsafe {
        WaitForSingleObject(thread.as_raw_handle(), wait.as_millis() as u32) == WAIT_OBJECT_0
            && GetExitCodeThread(thread.as_raw_handle(), &mut answer) != 0
    };
    if !answered {
        return Err(format!("{what}: no answer within {} s", wait.as_secs()));
    }
    Ok(answer)
}

impl Game {
    pub fn dll(&self) -> Result<Option<Module>, String> {
        let modules = self.modules()?;
        Ok(modules.into_iter().find(|m| m.name.eq_ignore_ascii_case(DLL_NAME)))
    }

    /// Loads the DLL and finds it in the module list.
    pub fn load(&self, dll: &Path) -> Result<Module, String> {
        let path: Vec<u8> = wide(dll.as_os_str()).iter().flat_map(|c| c.to_le_bytes()).collect();
        let what = "loading the DLL";
        let answer = self.call(
            what,
            system(windows_sys::core::w!("kernel32.dll"), c"LoadLibraryW")?,
            &path,
            Duration::from_secs(30),
        )?;
        match self.dll()? {
            Some(m) if answer == m.base as u32 => Ok(m),
            found => Err(format!(
                "LoadLibraryW answered {answer:#x} and the module list shows {found:?}. If \
                 security software has reported something, tell the user and add no exception"
            )),
        }
    }

    /// Calls the DLL's export at `offset`.
    pub fn call_dll(
        &self,
        what: &str,
        dll: &Module,
        offset: u64,
        params: &[u8],
        wait: Duration,
    ) -> Result<u32, String> {
        self.call(what, dll.base + offset, params, wait)
    }

    /// A handle to `section` that is valid in the game.
    pub fn give(&self, section: &Section) -> Result<u64, String> {
        let mut theirs = std::ptr::null_mut();
        // SAFETY: both processes are alive; the game gets the handle.
        let ok = unsafe {
            DuplicateHandle(
                GetCurrentProcess(),
                section.handle,
                self.handle(),
                &mut theirs,
                0,
                0,
                DUPLICATE_SAME_ACCESS,
            )
        };
        if ok == 0 { Err(last_error("sharing memory with the game")) } else { Ok(theirs as u64) }
    }

    /// The game's main window: its largest visible one. There is none as long
    /// as it is unclear which process is the game.
    pub fn window(&self) -> Option<HWND> {
        if self.is_unclear() { None } else { largest_window(self.pid) }
    }

    /// Asks the game's main window to close, as its close button does, once.
    /// As long as it is unclear which process is the game, all are asked.
    pub fn ask_to_close(&mut self) -> Result<(), String> {
        let game = self.game.unwrap_or(0);
        if self.game.is_none() {
            self.look_around();
        }
        let unclear = self.is_unclear();
        for (_, m) in self.members.iter_mut().enumerate().filter(|(i, _)| unclear || *i == game) {
            if !m.asked
                && let Some(window) = largest_window(m.pid)
            {
                // SAFETY: a message without pointers.
                if unsafe { PostMessageW(window, WM_SYSCOMMAND, SC_CLOSE as usize, 0) } == 0 {
                    return Err(last_error("asking the window to close"));
                }
                m.asked = true;
            }
        }
        let asked = self.members.iter().any(|m| m.asked);
        if asked { Ok(()) } else { Err("the game has no visible window".into()) }
    }
}

/// The address of a function of kernel32 or user32. It is the same in every
/// process of the same kind until Windows restarts.
fn system(module: windows_sys::core::PCWSTR, name: &std::ffi::CStr) -> Result<u64, String> {
    // SAFETY: a name that ends with 0; we use both modules, so they are loaded.
    let f = unsafe { GetProcAddress(GetModuleHandleW(module), name.as_ptr().cast()) };
    f.map(|f| f as usize as u64).ok_or_else(|| last_error("finding a function of Windows"))
}

/// Where the DLL's exports are, from its start: `start` and `stop`.
/// The DLL is loaded here for a moment; its `DllMain` does nothing.
pub fn exports(dll: &Path) -> Result<[u64; 2], String> {
    let [start, stop, _, _] = exports_all(dll)?;
    Ok([start, stop])
}

/// All four DLL exports: `start`, `stop`, `begin_zone`, `end_zone`.
pub fn exports_all(dll: &Path) -> Result<[u64; 4], String> {
    // SAFETY: our own DLL.
    unsafe {
        let module = LoadLibraryW(wide(dll.as_os_str()).as_ptr());
        if module.is_null() {
            return Err(last_error(&format!("{} can't be loaded", dll.display())));
        }
        let mut offsets = [0; 4];
        for (o, name) in offsets.iter_mut().zip([c"start", c"stop", c"begin_zone", c"end_zone"]) {
            let f = GetProcAddress(module, name.as_ptr().cast())
                .ok_or_else(|| last_error("the DLL has no such function"))?;
            *o = (f as usize - module as usize) as u64;
        }
        FreeLibrary(module);
        Ok(offsets)
    }
}

fn largest_window(pid: u32) -> Option<HWND> {
    struct Search {
        pid: u32,
        best: Option<(i64, HWND)>,
    }
    unsafe extern "system" fn each(window: HWND, search: LPARAM) -> i32 {
        // SAFETY: the pointer handed to EnumWindows below.
        unsafe {
            let s = &mut *(search as *mut Search);
            let mut pid = 0;
            GetWindowThreadProcessId(window, &mut pid);
            let own = pid == s.pid && IsWindowVisible(window) != 0;
            if own && GetWindow(window, GW_OWNER).is_null() {
                let mut r: RECT = zeroed();
                GetWindowRect(window, &mut r);
                let size = i64::from(r.right - r.left) * i64::from(r.bottom - r.top);
                if s.best.is_none_or(|(b, _)| size > b) {
                    s.best = Some((size, window));
                }
            }
        }
        1
    }
    let mut search = Search { pid, best: None };
    // SAFETY: the callback runs before this returns.
    unsafe { EnumWindows(Some(each), &raw mut search as LPARAM) };
    search.best.map(|b| b.1)
}

/// The memory shared with the DLL. The starter keeps it, so it can be read
/// after the game is gone. Never unmapped: the starter lives for one run.
pub struct Section {
    handle: HANDLE,
    shared: &'static Shared,
    beat: Arc<AtomicBool>,
}

impl Section {
    pub fn new() -> Result<Section, String> {
        // SAFETY: a new block of zeroes, which is a valid `Shared`.
        let (handle, shared) = unsafe {
            let handle = CreateFileMappingW(
                INVALID_HANDLE_VALUE,
                std::ptr::null(),
                PAGE_READWRITE,
                0,
                size_of::<Shared>() as u32,
                std::ptr::null(),
            );
            if handle.is_null() {
                return Err(last_error("making shared memory"));
            }
            let map = MapViewOfFile(handle, FILE_MAP_ALL_ACCESS, 0, 0, 0);
            let shared = map.Value.cast::<Shared>().as_ref();
            (handle, shared.ok_or_else(|| last_error("mapping shared memory"))?)
        };
        Ok(Section { handle, shared, beat: Arc::new(AtomicBool::new(true)) })
    }

    pub fn shared(&self) -> &'static Shared {
        self.shared
    }

    /// Shows the DLL that the starter is alive, until the section is dropped.
    pub fn keep_alive(&self) {
        // After `stop_beating` the new thread saw the old "no" and ended at
        // once: the recorder got no sign of life back after its own loop.
        self.beat.store(true, SeqCst);
        let (shared, beat) = (self.shared, self.beat.clone());
        // SAFETY: no arguments.
        let tick = || shared.heartbeat.store(unsafe { GetTickCount64() }, SeqCst);
        tick();
        std::thread::spawn(move || {
            while beat.load(SeqCst) {
                tick();
                std::thread::sleep(Duration::from_millis(250));
            }
        });
    }

    /// Also for the test of a runner that was killed.
    pub fn stop_beating(&self) {
        self.beat.store(false, SeqCst);
    }
}

impl Drop for Section {
    fn drop(&mut self) {
        self.stop_beating();
        // SAFETY: our own handle; the view stays mapped.
        unsafe { CloseHandle(self.handle) };
    }
}

mod deelevate {
    use std::collections::BTreeMap;
    use std::ffi::{OsStr, c_void};
    use std::fs::File;
    use std::mem::{size_of, zeroed};
    use std::os::windows::ffi::OsStrExt;
    use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
    use std::path::Path;
    use std::ptr::{null, null_mut};

    use windows_sys::Win32::Foundation::{CloseHandle, HANDLE, INVALID_HANDLE_VALUE};
    use windows_sys::Win32::System::Threading::{
        CREATE_NO_WINDOW, CREATE_SUSPENDED, GetCurrentProcess, PROCESS_INFORMATION, STARTUPINFOW,
        TerminateProcess,
    };

    use super::{Game, Member, STDERR, STDOUT, Target, Tree, last_error, wide};

    const TOKEN_ASSIGN_PRIMARY: u32 = 0x0001;
    const TOKEN_DUPLICATE: u32 = 0x0002;
    const TOKEN_QUERY: u32 = 0x0008;
    const TOKEN_ADJUST_PRIVILEGES: u32 = 0x0020;
    const TOKEN_ADJUST_DEFAULT: u32 = 0x0080;
    const TOKEN_ADJUST_SESSIONID: u32 = 0x0100;

    const LUA_TOKEN: u32 = 0x0000_0004;
    const TOKEN_USER_CLASS: u32 = 1;
    const TOKEN_OWNER_CLASS: u32 = 4;
    const TOKEN_DEFAULT_DACL_CLASS: u32 = 6;
    const TOKEN_ELEVATION_CLASS: u32 = 20;
    const TOKEN_INTEGRITY_LEVEL_CLASS: u32 = 25;

    const SE_GROUP_INTEGRITY: u32 = 0x0000_0020;
    const SE_WINDOW_OBJECT: u32 = 7;
    const DACL_SECURITY_INFORMATION: u32 = 0x0000_0004;
    const READ_CONTROL: u32 = 0x0002_0000;
    const WINSTA_ALL_ACCESS: u32 = 0x037F;
    const DESKTOP_ALL_ACCESS: u32 = 0x01FF;
    const GRANT_ACCESS: u32 = 1;
    const NO_INHERITANCE: u32 = 0;
    const NO_MULTIPLE_TRUSTEE: u32 = 0;
    const TRUSTEE_IS_SID: u32 = 0;
    const TRUSTEE_IS_UNKNOWN: u32 = 0;
    const SDDL_REVISION_1: u32 = 1;
    const ERROR_SUCCESS: u32 = 0;

    const STARTF_USESTDHANDLES: u32 = 0x0000_0100;
    const HANDLE_FLAG_INHERIT: u32 = 0x0000_0001;
    const EXTENDED_STARTUPINFO_PRESENT: u32 = 0x0008_0000;
    const CREATE_UNICODE_ENVIRONMENT: u32 = 0x0000_0400;
    const PROC_THREAD_ATTRIBUTE_HANDLE_LIST: usize = 0x0002_0002;
    const ERROR_INSUFFICIENT_BUFFER: u32 = 122;

    #[repr(C)]
    struct TokenElevation {
        token_is_elevated: u32,
    }

    #[repr(C)]
    struct SidAndAttributes {
        sid: *mut c_void,
        attributes: u32,
    }

    #[repr(C)]
    struct TokenMandatoryLabel {
        label: SidAndAttributes,
    }

    #[repr(C)]
    struct TokenUser {
        user: SidAndAttributes,
    }

    #[repr(C)]
    struct TokenOwner {
        owner: *mut c_void,
    }

    #[repr(C)]
    struct TokenDefaultDacl {
        default_dacl: *mut c_void,
    }

    #[repr(C)]
    struct TrusteeW {
        multiple_trustee: *mut TrusteeW,
        multiple_trustee_operation: u32,
        trustee_form: u32,
        trustee_type: u32,
        name: *mut u16,
    }

    #[repr(C)]
    struct ExplicitAccessW {
        access_permissions: u32,
        access_mode: u32,
        inheritance: u32,
        trustee: TrusteeW,
    }

    #[repr(C)]
    struct StartupInfoExW {
        startup_info: STARTUPINFOW,
        attribute_list: *mut c_void,
    }

    #[link(name = "advapi32")]
    unsafe extern "system" {
        fn OpenProcessToken(process: HANDLE, access: u32, token: *mut HANDLE) -> i32;
        fn GetTokenInformation(
            token: HANDLE,
            class: u32,
            info: *mut c_void,
            length: u32,
            return_length: *mut u32,
        ) -> i32;
        fn SetTokenInformation(
            token: HANDLE,
            class: u32,
            info: *const c_void,
            length: u32,
        ) -> i32;
        fn CreateRestrictedToken(
            existing_token: HANDLE,
            flags: u32,
            disable_sid_count: u32,
            sids_to_disable: *const c_void,
            delete_privilege_count: u32,
            privileges_to_delete: *const c_void,
            restricted_sid_count: u32,
            sids_to_restrict: *const c_void,
            new_token: *mut HANDLE,
        ) -> i32;
        fn ConvertStringSidToSidW(string_sid: *const u16, sid: *mut *mut c_void) -> i32;
        fn ConvertSidToStringSidW(sid: *const c_void, string_sid: *mut *mut u16) -> i32;
        fn ConvertStringSecurityDescriptorToSecurityDescriptorW(
            string_sd: *const u16,
            revision: u32,
            sd: *mut *mut c_void,
            sd_size: *mut u32,
        ) -> i32;
        fn GetSecurityDescriptorDacl(
            sd: *const c_void,
            dacl_present: *mut i32,
            dacl: *mut *mut c_void,
            dacl_defaulted: *mut i32,
        ) -> i32;
        fn GetLengthSid(sid: *const c_void) -> u32;
        fn GetSecurityInfo(
            handle: HANDLE,
            object_type: u32,
            security_info: u32,
            owner: *mut *mut c_void,
            group: *mut *mut c_void,
            dacl: *mut *mut c_void,
            sacl: *mut *mut c_void,
            sd: *mut *mut c_void,
        ) -> u32;
        fn SetSecurityInfo(
            handle: HANDLE,
            object_type: u32,
            security_info: u32,
            owner: *const c_void,
            group: *const c_void,
            dacl: *const c_void,
            sacl: *const c_void,
        ) -> u32;
        fn SetEntriesInAclW(
            count: u32,
            entries: *const ExplicitAccessW,
            old_acl: *const c_void,
            new_acl: *mut *mut c_void,
        ) -> u32;
        fn CreateProcessAsUserW(
            token: HANDLE,
            application_name: *const u16,
            command_line: *mut u16,
            process_attributes: *const c_void,
            thread_attributes: *const c_void,
            inherit_handles: i32,
            creation_flags: u32,
            environment: *const c_void,
            current_directory: *const u16,
            startup_info: *const STARTUPINFOW,
            process_information: *mut PROCESS_INFORMATION,
        ) -> i32;
        #[cfg(test)]
        fn GetSidSubAuthorityCount(sid: *const c_void) -> *mut u8;
        #[cfg(test)]
        fn GetSidSubAuthority(sid: *const c_void, sub_authority: u32) -> *mut u32;
    }

    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GetCurrentThreadId() -> u32;
        fn LocalFree(mem: *mut c_void) -> *mut c_void;
        fn SetHandleInformation(handle: HANDLE, mask: u32, flags: u32) -> i32;
        fn InitializeProcThreadAttributeList(
            list: *mut c_void,
            attribute_count: u32,
            flags: u32,
            size: *mut usize,
        ) -> i32;
        fn UpdateProcThreadAttribute(
            list: *mut c_void,
            flags: u32,
            attribute: usize,
            value: *const c_void,
            size: usize,
            previous_value: *mut c_void,
            return_size: *mut usize,
        ) -> i32;
        fn DeleteProcThreadAttributeList(list: *mut c_void);
        fn GetEnvironmentStringsW() -> *mut u16;
        fn FreeEnvironmentStringsW(env: *mut u16) -> i32;
    }

    #[link(name = "user32")]
    unsafe extern "system" {
        fn GetProcessWindowStation() -> HANDLE;
        fn GetThreadDesktop(thread_id: u32) -> HANDLE;
    }

    struct LocalMem(*mut c_void);

    impl Drop for LocalMem {
        fn drop(&mut self) {
            if !self.0.is_null() {
                // SAFETY: pointer allocated by Win32 LocalAlloc-family APIs.
                unsafe { LocalFree(self.0) };
            }
        }
    }

    struct ProcThreadAttributeList {
        buf: Vec<usize>,
    }

    impl ProcThreadAttributeList {
        fn with_handle_list(handles: &[HANDLE]) -> Result<Self, String> {
            let mut bytes = 0usize;
            // SAFETY: queries required buffer size with null list pointer.
            let ok = unsafe { InitializeProcThreadAttributeList(null_mut(), 1, 0, &mut bytes) };
            if ok != 0 || bytes == 0 {
                let err = unsafe { windows_sys::Win32::Foundation::GetLastError() };
                if err != ERROR_INSUFFICIENT_BUFFER || bytes == 0 {
                    return Err(last_error("sizing process attribute list"));
                }
            }
            let words = bytes.div_ceil(size_of::<usize>());
            let mut buf = vec![0usize; words];
            // SAFETY: buf is properly aligned and at least `bytes` bytes long.
            if unsafe {
                InitializeProcThreadAttributeList(buf.as_mut_ptr().cast(), 1, 0, &mut bytes)
            } == 0
            {
                return Err(last_error("initializing process attribute list"));
            }
            let list = Self { buf };
            // SAFETY: `handles` stays valid until CreateProcessAsUserW returns.
            if unsafe {
                UpdateProcThreadAttribute(
                    list.as_mut_ptr(),
                    0,
                    PROC_THREAD_ATTRIBUTE_HANDLE_LIST,
                    handles.as_ptr().cast(),
                    size_of_val(handles),
                    null_mut(),
                    null_mut(),
                )
            } == 0
            {
                return Err(last_error("setting handle inheritance list"));
            }
            Ok(list)
        }

        fn as_mut_ptr(&self) -> *mut c_void {
            self.buf.as_ptr() as *mut c_void
        }
    }

    impl Drop for ProcThreadAttributeList {
        fn drop(&mut self) {
            // SAFETY: initialized successfully in `with_handle_list`.
            unsafe { DeleteProcThreadAttributeList(self.buf.as_mut_ptr().cast()) };
        }
    }

    fn token_is_elevated(token: HANDLE) -> bool {
        let mut elev = TokenElevation { token_is_elevated: 0 };
        let mut needed = 0u32;
        // SAFETY: queries fixed-size TokenElevation struct.
        let ok = unsafe {
            GetTokenInformation(
                token,
                TOKEN_ELEVATION_CLASS,
                (&raw mut elev).cast(),
                size_of::<TokenElevation>() as u32,
                &mut needed,
            )
        };
        ok != 0 && elev.token_is_elevated != 0
    }

    pub(super) fn is_process_elevated() -> bool {
        let mut token: HANDLE = null_mut();
        // SAFETY: queries current process token with read-only TOKEN_QUERY.
        if unsafe { OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token) } == 0 {
            return false;
        }
        // SAFETY: newly returned owned token handle.
        let token = unsafe { OwnedHandle::from_raw_handle(token) };
        token_is_elevated(token.as_raw_handle())
    }

    fn token_user_buffer(token: HANDLE) -> Result<Vec<usize>, String> {
        let mut needed = 0u32;
        // SAFETY: first call probes required size.
        unsafe { GetTokenInformation(token, TOKEN_USER_CLASS, null_mut(), 0, &mut needed) };
        if needed == 0 {
            return Err(last_error("sizing token user"));
        }
        let words = (needed as usize).div_ceil(size_of::<usize>());
        let mut buf = vec![0usize; words];
        // SAFETY: buffer is aligned and large enough for `needed` bytes.
        if unsafe {
            GetTokenInformation(token, TOKEN_USER_CLASS, buf.as_mut_ptr().cast(), needed, &mut needed)
        } == 0
        {
            return Err(last_error("reading token user"));
        }
        Ok(buf)
    }

    fn sid_to_string(sid: *const c_void) -> Result<String, String> {
        let mut raw: *mut u16 = null_mut();
        // SAFETY: converts a valid SID pointer to a LocalAlloc wide string.
        if unsafe { ConvertSidToStringSidW(sid, &mut raw) } == 0 || raw.is_null() {
            return Err(last_error("formatting user SID"));
        }
        let _guard = LocalMem(raw.cast());
        let mut len = 0usize;
        // SAFETY: Win32 guarantees NUL termination.
        unsafe {
            while *raw.add(len) != 0 {
                len += 1;
            }
            let slice = std::slice::from_raw_parts(raw, len);
            Ok(String::from_utf16_lossy(slice))
        }
    }

    fn set_medium_integrity(token: HANDLE) -> Result<(), String> {
        let sid_text = wide(OsStr::new("S-1-16-8192"));
        let mut raw_sid: *mut c_void = null_mut();
        // SAFETY: converts well-known Medium IL SID string.
        if unsafe { ConvertStringSidToSidW(sid_text.as_ptr(), &mut raw_sid) } == 0
            || raw_sid.is_null()
        {
            return Err(last_error("creating Medium integrity SID"));
        }
        let _sid_guard = LocalMem(raw_sid);
        // SAFETY: valid SID pointer.
        let sid_len = unsafe { GetLengthSid(raw_sid) } as usize;
        let header_len = size_of::<TokenMandatoryLabel>();
        let total_len = header_len + sid_len;
        let words = total_len.div_ceil(size_of::<usize>());
        let mut buf = vec![0usize; words];
        // SAFETY: buffer is usize-aligned and holds TokenMandatoryLabel + inline SID copy.
        unsafe {
            let base = buf.as_mut_ptr() as *mut u8;
            let inline_sid = base.add(header_len);
            std::ptr::copy_nonoverlapping(raw_sid as *const u8, inline_sid, sid_len);
            let label = base as *mut TokenMandatoryLabel;
            (*label).label = SidAndAttributes {
                sid: inline_sid.cast(),
                attributes: SE_GROUP_INTEGRITY,
            };
            if SetTokenInformation(
                token,
                TOKEN_INTEGRITY_LEVEL_CLASS,
                base.cast(),
                total_len as u32,
            ) == 0
            {
                return Err(last_error("setting Medium integrity level"));
            }
        }
        Ok(())
    }

    fn set_owner_and_default_dacl(token: HANDLE, user_sid: *mut c_void) -> Result<(), String> {
        let owner = TokenOwner { owner: user_sid };
        // SAFETY: sets TokenOwner to the token's own user SID.
        if unsafe {
            SetTokenInformation(
                token,
                TOKEN_OWNER_CLASS,
                (&raw const owner).cast(),
                size_of::<TokenOwner>() as u32,
            )
        } == 0
        {
            return Err(last_error("setting token owner"));
        }
        let user_sid_str = sid_to_string(user_sid)?;
        let sddl = wide(OsStr::new(&format!("D:(A;;GA;;;SY)(A;;GA;;;BA)(A;;GA;;;{user_sid_str})")));
        let mut sd: *mut c_void = null_mut();
        // SAFETY: creates a self-relative security descriptor from SDDL.
        if unsafe {
            ConvertStringSecurityDescriptorToSecurityDescriptorW(
                sddl.as_ptr(),
                SDDL_REVISION_1,
                &mut sd,
                null_mut(),
            )
        } == 0
            || sd.is_null()
        {
            return Err(last_error("building default token DACL"));
        }
        let _sd_guard = LocalMem(sd);
        let mut present = 0i32;
        let mut defaulted = 0i32;
        let mut dacl: *mut c_void = null_mut();
        // SAFETY: extracts DACL pointer owned by `sd`, which lives through SetTokenInformation.
        if unsafe { GetSecurityDescriptorDacl(sd, &mut present, &mut dacl, &mut defaulted) } == 0
            || present == 0
        {
            return Err(last_error("reading default token DACL"));
        }
        let default_dacl = TokenDefaultDacl { default_dacl: dacl };
        // SAFETY: applies default DACL to the restricted token.
        if unsafe {
            SetTokenInformation(
                token,
                TOKEN_DEFAULT_DACL_CLASS,
                (&raw const default_dacl).cast(),
                size_of::<TokenDefaultDacl>() as u32,
            )
        } == 0
        {
            return Err(last_error("applying default token DACL"));
        }
        Ok(())
    }

    /// Best-effort grant so the de-elevated child can attach to the window station
    /// and desktop (avoids 0xc0000142 initialization crashes). Preserves NULL DACLs.
    fn grant_window_object_access(handle: HANDLE, access: u32, user_sid: *mut c_void) {
        if handle.is_null() || handle == INVALID_HANDLE_VALUE {
            return;
        }
        let mut dacl: *mut c_void = null_mut();
        let mut sd: *mut c_void = null_mut();
        // SAFETY: reads existing DACL from the window station or desktop handle.
        let got = unsafe {
            GetSecurityInfo(
                handle,
                SE_WINDOW_OBJECT,
                DACL_SECURITY_INFORMATION,
                null_mut(),
                null_mut(),
                &mut dacl,
                null_mut(),
                &mut sd,
            )
        };
        if got != ERROR_SUCCESS {
            return;
        }
        let _sd_guard = LocalMem(sd);
        // A NULL DACL already grants full access to everyone; do not replace it.
        if dacl.is_null() {
            return;
        }
        let entry = ExplicitAccessW {
            access_permissions: access,
            access_mode: GRANT_ACCESS,
            inheritance: NO_INHERITANCE,
            trustee: TrusteeW {
                multiple_trustee: null_mut(),
                multiple_trustee_operation: NO_MULTIPLE_TRUSTEE,
                trustee_form: TRUSTEE_IS_SID,
                trustee_type: TRUSTEE_IS_UNKNOWN,
                name: user_sid.cast(),
            },
        };
        let mut new_dacl: *mut c_void = null_mut();
        // SAFETY: merges one explicit allow ACE into the existing DACL.
        let built = unsafe { SetEntriesInAclW(1, &entry, dacl, &mut new_dacl) };
        if built != ERROR_SUCCESS || new_dacl.is_null() {
            return;
        }
        let _new_dacl_guard = LocalMem(new_dacl);
        // SAFETY: applies merged DACL back to the window object.
        let _ = unsafe {
            SetSecurityInfo(
                handle,
                SE_WINDOW_OBJECT,
                DACL_SECURITY_INFORMATION,
                null(),
                null(),
                new_dacl,
                null(),
            )
        };
    }

    pub(super) fn create_medium_lua_token() -> Result<OwnedHandle, String> {
        let mut process_token: HANDLE = null_mut();
        let desired = TOKEN_DUPLICATE
            | TOKEN_QUERY
            | TOKEN_ASSIGN_PRIMARY
            | TOKEN_ADJUST_DEFAULT
            | TOKEN_ADJUST_PRIVILEGES
            | TOKEN_ADJUST_SESSIONID;
        // SAFETY: opens current process token.
        if unsafe { OpenProcessToken(GetCurrentProcess(), desired, &mut process_token) } == 0 {
            return Err(last_error("opening current process token"));
        }
        // SAFETY: newly returned owned token handle.
        let process_token = unsafe { OwnedHandle::from_raw_handle(process_token) };

        let mut restricted: HANDLE = null_mut();
        // SAFETY: creates a primary-usable LUA restricted token.
        if unsafe {
            CreateRestrictedToken(
                process_token.as_raw_handle(),
                LUA_TOKEN,
                0,
                null(),
                0,
                null(),
                0,
                null(),
                &mut restricted,
            )
        } == 0
        {
            return Err(last_error("creating restricted LUA token"));
        }
        // SAFETY: newly returned owned token handle.
        let restricted = unsafe { OwnedHandle::from_raw_handle(restricted) };

        set_medium_integrity(restricted.as_raw_handle())?;
        let user_buf = token_user_buffer(restricted.as_raw_handle())?;
        // SAFETY: `user_buf` holds a valid TokenUser whose SID pointer points inside `user_buf`.
        let user_sid = unsafe { (*(user_buf.as_ptr() as *const TokenUser)).user.sid };
        set_owner_and_default_dacl(restricted.as_raw_handle(), user_sid)?;

        // SAFETY: queries current process window station and thread desktop.
        unsafe {
            grant_window_object_access(GetProcessWindowStation(), READ_CONTROL | WINSTA_ALL_ACCESS, user_sid);
            grant_window_object_access(
                GetThreadDesktop(GetCurrentThreadId()),
                READ_CONTROL | DESKTOP_ALL_ACCESS,
                user_sid,
            );
        }
        Ok(restricted)
    }

    pub(super) fn try_windows_command_line(exe: &Path, args: &[String]) -> Result<Vec<u16>, String> {
        let mut parts = Vec::with_capacity(args.len() + 1);
        let exe_text = exe.to_string_lossy();
        if exe_text.contains('\0') {
            return Err("executable path contains a NUL byte".into());
        }
        parts.push(quote_windows_arg(&exe_text));
        for arg in args {
            if arg.contains('\0') {
                return Err("command argument contains a NUL byte".into());
            }
            parts.push(quote_windows_arg(arg));
        }
        let line = parts.join(" ");
        Ok(line.encode_utf16().chain([0]).collect())
    }

    fn quote_windows_arg(arg: &str) -> String {
        if !arg.is_empty() && !arg.chars().any(|c| matches!(c, ' ' | '\t' | '"')) {
            return arg.to_string();
        }
        let mut out = String::with_capacity(arg.len() + 2);
        out.push('"');
        let mut backslashes = 0usize;
        for ch in arg.chars() {
            match ch {
                '\\' => backslashes += 1,
                '"' => {
                    out.extend(std::iter::repeat_n('\\', backslashes * 2 + 1));
                    out.push('"');
                    backslashes = 0;
                }
                _ => {
                    out.extend(std::iter::repeat_n('\\', backslashes));
                    backslashes = 0;
                    out.push(ch);
                }
            }
        }
        out.extend(std::iter::repeat_n('\\', backslashes * 2));
        out.push('"');
        out
    }

    fn build_environment_block(overrides: &[(String, Option<String>)]) -> Result<Vec<u16>, String> {
        let mut vars: BTreeMap<String, (String, String)> = BTreeMap::new();
        // SAFETY: reads the process's double-NUL-terminated UTF-16 environment block.
        unsafe {
            let block = GetEnvironmentStringsW();
            if block.is_null() {
                return Err(last_error("reading environment block"));
            }
            let mut ptr = block;
            while *ptr != 0 {
                let mut len = 0usize;
                while *ptr.add(len) != 0 {
                    len += 1;
                }
                let entry = String::from_utf16_lossy(std::slice::from_raw_parts(ptr, len));
                ptr = ptr.add(len + 1);
                if let Some((key, val)) = entry.split_once('=') {
                    if !key.is_empty() {
                        vars.insert(key.to_ascii_uppercase(), (key.to_string(), val.to_string()));
                    }
                }
            }
            FreeEnvironmentStringsW(block);
        }
        for (key, value) in overrides {
            if key.contains('\0') || value.as_deref().is_some_and(|v| v.contains('\0')) {
                return Err("environment variable contains a NUL byte".into());
            }
            let lookup = key.to_ascii_uppercase();
            match value {
                Some(val) => {
                    vars.insert(lookup, (key.clone(), val.clone()));
                }
                None => {
                    vars.remove(&lookup);
                }
            }
        }
        let mut block = Vec::new();
        for (key, val) in vars.values() {
            block.extend(OsStr::new(key).encode_wide());
            block.push(b'=' as u16);
            block.extend(OsStr::new(val).encode_wide());
            block.push(0);
        }
        block.push(0);
        Ok(block)
    }

    fn set_inheritable(file: &File) -> Result<HANDLE, String> {
        let handle = file.as_raw_handle();
        // SAFETY: marks our newly opened output file handle inheritable.
        if unsafe { SetHandleInformation(handle, HANDLE_FLAG_INHERIT, HANDLE_FLAG_INHERIT) } == 0 {
            return Err(last_error("making output handle inheritable"));
        }
        Ok(handle)
    }

    pub(super) fn spawn_deelevated(target: &Target, out: &Path) -> Result<Game, String> {
        let token = create_medium_lua_token()?;
        let stdout =
            File::create(out.join(STDOUT)).map_err(|e| format!("{STDOUT}: {e}"))?;
        let stderr =
            File::create(out.join(STDERR)).map_err(|e| format!("{STDERR}: {e}"))?;
        let stdout_h = set_inheritable(&stdout)?;
        let stderr_h = set_inheritable(&stderr)?;
        let mut inherit_handles = vec![stdout_h];
        if stderr_h != stdout_h {
            inherit_handles.push(stderr_h);
        }
        let attr_list = ProcThreadAttributeList::with_handle_list(&inherit_handles)?;

        let app_name = wide(target.exe.as_os_str());
        let mut cmd_line = try_windows_command_line(&target.exe, &target.args)?;
        let env_block = build_environment_block(&target.env)?;
        let cwd = wide(out.as_os_str());

        // SAFETY: zeroed STARTUPINFOEXW with cb set to its exact byte size.
        let mut si: StartupInfoExW = unsafe { zeroed() };
        si.startup_info.cb = size_of::<StartupInfoExW>() as u32;
        si.startup_info.dwFlags = STARTF_USESTDHANDLES;
        si.startup_info.hStdInput = null_mut();
        si.startup_info.hStdOutput = stdout_h;
        si.startup_info.hStdError = stderr_h;
        si.attribute_list = attr_list.as_mut_ptr();

        // SAFETY: zeroed output struct.
        let mut pi: PROCESS_INFORMATION = unsafe { zeroed() };
        let flags = CREATE_NO_WINDOW
            | CREATE_SUSPENDED
            | CREATE_UNICODE_ENVIRONMENT
            | EXTENDED_STARTUPINFO_PRESENT;
        // SAFETY: all pointers remain valid through the call; handle list restricts inheritance.
        let ok = unsafe {
            CreateProcessAsUserW(
                token.as_raw_handle(),
                app_name.as_ptr(),
                cmd_line.as_mut_ptr(),
                null(),
                null(),
                1,
                flags,
                env_block.as_ptr().cast(),
                cwd.as_ptr(),
                (&raw const si).cast(),
                &mut pi,
            )
        };
        if ok == 0 {
            return Err(last_error("launching build with restricted token"));
        }
        // Close the thread handle immediately; Tree::of_handle resumes by PID.
        // SAFETY: valid owned handles returned by CreateProcessAsUserW.
        let process = unsafe {
            CloseHandle(pi.hThread);
            OwnedHandle::from_raw_handle(pi.hProcess)
        };
        let pid = pi.dwProcessId;
        match Tree::of_handle(process.as_raw_handle(), pid) {
            Ok(tree) => Ok(Game {
                tree,
                members: vec![Member::new(process, pid)],
                looked: 0,
                game: None,
            }),
            Err(e) => {
                // SAFETY: process is still suspended and owned by us.
                unsafe { TerminateProcess(process.as_raw_handle(), 1) };
                Err(e)
            }
        }
    }

    #[cfg(test)]
    fn token_integrity_rid(token: HANDLE) -> Result<u32, String> {
        let mut needed = 0u32;
        // SAFETY: probes required size.
        unsafe {
            GetTokenInformation(token, TOKEN_INTEGRITY_LEVEL_CLASS, null_mut(), 0, &mut needed);
        }
        if needed == 0 {
            return Err(last_error("sizing token integrity level"));
        }
        let words = (needed as usize).div_ceil(size_of::<usize>());
        let mut buf = vec![0usize; words];
        // SAFETY: aligned buffer of sufficient length.
        unsafe {
            if GetTokenInformation(
                token,
                TOKEN_INTEGRITY_LEVEL_CLASS,
                buf.as_mut_ptr().cast(),
                needed,
                &mut needed,
            ) == 0
            {
                return Err(last_error("reading token integrity level"));
            }
            let label = &*(buf.as_ptr() as *const TokenMandatoryLabel);
            let count = *GetSidSubAuthorityCount(label.label.sid);
            if count == 0 {
                return Err("integrity SID has no sub-authority".into());
            }
            Ok(*GetSidSubAuthority(label.label.sid, u32::from(count - 1)))
        }
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        #[test]
        fn windows_command_line_quotes_spaces_quotes_and_trailing_slashes() {
            let line = try_windows_command_line(
                Path::new(r"C:\Games\My Build\game.exe"),
                &[
                    "--plain".into(),
                    "with space".into(),
                    "".into(),
                    r#"quote"here\"#.into(),
                ],
            )
            .unwrap();
            let text = String::from_utf16_lossy(&line[..line.len() - 1]);
            assert_eq!(
                text,
                r#""C:\Games\My Build\game.exe" --plain "with space" "" "quote\"here\\""#
            );
        }

        #[test]
        fn windows_command_line_rejects_embedded_nul() {
            assert!(try_windows_command_line(Path::new("game\0.exe"), &[]).is_err());
            assert!(try_windows_command_line(Path::new("game.exe"), &["bad\0arg".into()]).is_err());
        }

        #[test]
        fn deelevated_restricted_token_strips_elevation_and_quotes_args() {
            let token = create_medium_lua_token().unwrap();
            assert!(!token_is_elevated(token.as_raw_handle()));
            assert_eq!(token_integrity_rid(token.as_raw_handle()).unwrap(), 0x2000);
            let line = try_windows_command_line(
                Path::new(r"C:\Test App\run.exe"),
                &["a b".into()],
            )
            .unwrap();
            assert_eq!(
                String::from_utf16_lossy(&line[..line.len() - 1]),
                r#""C:\Test App\run.exe" "a b""#
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use std::process::{Command, Stdio};
    use std::time::Instant;

    use super::*;

    #[test]
    fn the_heartbeat_comes_back_after_it_was_stopped() {
        let section = Section::new().unwrap();
        let beat = || section.shared().heartbeat.load(SeqCst);
        section.keep_alive();
        section.stop_beating();
        // Longer than its thread sleeps between two beats: that one has ended.
        std::thread::sleep(Duration::from_millis(400));
        section.keep_alive();
        // The first beat is of `keep_alive` itself, the next ones of its thread.
        let first = beat();
        let from = Instant::now();
        while beat() == first {
            assert!(from.elapsed() < Duration::from_secs(5), "no beat after the first one");
            std::thread::sleep(Duration::from_millis(50));
        }
    }

    #[test]
    fn no_thread_is_started_in_a_32_bit_program() {
        // The 32-bit command line of Windows stands in for a launcher. Its
        // input is a pipe that nobody writes to, so it waits.
        let root = std::env::var("SystemRoot").unwrap_or(r"C:\Windows".into());
        let mut cmd = Command::new(Path::new(&root).join(r"SysWOW64\cmd.exe"));
        cmd.stdin(Stdio::piped()).stdout(Stdio::null()).stderr(Stdio::null());
        // A Windows without 32-bit programs has no such case.
        let Ok(mut launcher) = cmd.creation_flags(CREATE_NO_WINDOW).spawn() else { return };
        let member = Member::open(launcher.id()).unwrap();
        let (is_64_bit, done) = (member.is_64_bit(), member.hand_focus_to(std::ptr::null_mut()));
        // A thread at our 64-bit address of the function would have ended it.
        let runs = member.exit_code().is_none();
        launcher.kill().unwrap();
        launcher.wait().unwrap();
        assert!(!is_64_bit && runs);
        assert!(done.unwrap_err().ends_with("(cmd.exe) is a 32-bit program"));
        assert!(Member::open(std::process::id()).unwrap().is_64_bit());
    }

    #[test]
    fn the_memory_of_a_call_that_fails_is_freed() {
        // A program that never gets to run stands in for the game, so all
        // that changes in its memory is ours. Without the right to write
        // there, the call fails when it has its memory. Without the right to
        // start a thread it would not fail: Windows starts one all the same.
        let mut cmd = Command::new("cmd.exe");
        cmd.stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null());
        let mut game = cmd.creation_flags(CREATE_NO_WINDOW | CREATE_SUSPENDED).spawn().unwrap();
        let rights = PROCESS_QUERY_INFORMATION | PROCESS_VM_OPERATION | PROCESS_VM_READ;
        // SAFETY: the handle is our own if there is one.
        let member = unsafe {
            let handle = OpenProcess(rights, 0, game.id());
            assert!(!handle.is_null());
            Member::new(OwnedHandle::from_raw_handle(handle), game.id())
        };
        let code = system(windows_sys::core::w!("kernel32.dll"), c"GetTickCount").unwrap();
        let before = member.private_blocks();
        let failed = member.call("a test", code, b"some bytes", Duration::from_secs(1));
        let after = member.private_blocks();
        game.kill().unwrap();
        game.wait().unwrap();
        let e = failed.unwrap_err();
        assert!(e.starts_with("a test: writing into the game: Windows error "), "{e}");
        assert_eq!(before, after);
    }
}
