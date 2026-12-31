// SPDX-License-Identifier: GPL-3.0-only
//! The hook in the title's four table entries. It runs the title's script
//! routine, and when the outermost script run of a thread is over, our work.

use std::ffi::c_void;
use std::mem::{size_of, transmute};
use std::sync::atomic::Ordering::{Relaxed, SeqCst};
use std::sync::atomic::{AtomicU32, AtomicUsize};

use windows_sys::Win32::Foundation::{GetLastError, SetLastError};
use windows_sys::Win32::System::Memory::{
    MEM_COMMIT, MEMORY_BASIC_INFORMATION, PAGE_EXECUTE_READWRITE, PAGE_GUARD, PAGE_NOACCESS,
    PAGE_READONLY, PAGE_READWRITE, PAGE_WRITECOPY, VirtualProtect, VirtualQuery,
};
use windows_sys::Win32::System::Threading::{
    TLS_OUT_OF_INDEXES, TlsAlloc, TlsGetValue, TlsSetValue,
};

use super::flyer::our_work;
use crate::title;

/// The title's script routine; set before an entry is exchanged.
static ORIGINAL: AtomicUsize = AtomicUsize::new(0);
/// A thread's depth of script runs. A slot of our own, so that nothing on the
/// title's threads leans on `thread_local!` in a DLL that was loaded late.
static DEPTH_SLOT: AtomicU32 = AtomicU32::new(TLS_OUT_OF_INDEXES);
/// Threads between the hook's entry and its end.
static INSIDE: AtomicUsize = AtomicUsize::new(0);

/// The title's routine reads six arguments.
type RunScript =
    unsafe extern "system-unwind" fn(usize, usize, usize, usize, usize, usize) -> usize;

/// Counts a thread in and out of our code, also when the title's routine is
/// left by unwinding.
struct Inside;

impl Inside {
    fn enter() -> Inside {
        INSIDE.fetch_add(1, SeqCst);
        Inside
    }
}

impl Drop for Inside {
    fn drop(&mut self) {
        INSIDE.fetch_sub(1, SeqCst);
    }
}

/// Counts the script runs under way on this thread.
struct Run;

impl Run {
    fn enter() -> Run {
        add_depth(1);
        Run
    }
}

impl Drop for Run {
    fn drop(&mut self) {
        add_depth(-1);
    }
}

/// The new depth. The thread's last error stays as the title left it.
fn add_depth(by: isize) -> isize {
    // SAFETY: the slot was made in `start`.
    unsafe {
        let error = GetLastError();
        let slot = DEPTH_SLOT.load(Relaxed);
        let depth = TlsGetValue(slot) as isize + by;
        TlsSetValue(slot, depth as *const c_void);
        SetLastError(error);
        depth
    }
}

/// Stands in the title's four table entries.
unsafe extern "system-unwind" fn hook(
    a: usize,
    b: usize,
    c: usize,
    d: usize,
    e: usize,
    f: usize,
) -> usize {
    let _inside = Inside::enter();
    let answer = {
        let _run = Run::enter();
        // SAFETY: the address that the entries held, with the title's own
        // arguments.
        unsafe {
            let original: RunScript = transmute(ORIGINAL.load(Relaxed));
            original(a, b, c, d, e, f)
        }
    };
    if add_depth(0) == 0 {
        // SAFETY: only this thread's last error.
        let error = unsafe { GetLastError() };
        {
            // Nothing that the title calls from inside starts our work again.
            let _run = Run::enter();
            our_work();
        }
        // SAFETY: as above.
        unsafe { SetLastError(error) };
    }
    answer
}

/// Changes one table entry from `from` to `to` in one aligned write.
///
/// # Safety
/// `at` is a table entry of the checked image.
unsafe fn exchange(at: usize, from: usize, to: usize) -> bool {
    if at == 0 || at % size_of::<usize>() != 0 {
        return false;
    }
    // SAFETY: aligned and checked via VirtualQuery before dereference; protection is put back.
    unsafe {
        let entry = at as *mut usize;
        let mut page: MEMORY_BASIC_INFORMATION = std::mem::zeroed();
        if VirtualQuery(entry.cast(), &mut page, size_of::<MEMORY_BASIC_INFORMATION>()) == 0 {
            return false;
        }
        if page.State != MEM_COMMIT || (page.Protect & (PAGE_GUARD | PAGE_NOACCESS)) != 0 {
            return false;
        }
        let base_protect = page.Protect & 0xFF;
        // Data pages only: a page with code would not run for a moment.
        let data = matches!(base_protect, PAGE_READONLY | PAGE_READWRITE | PAGE_WRITECOPY);
        // But a build that maps the image by hand can leave all of it as code
        // that may be written. Such an entry was refused, and is now changed
        // as it stands: its page keeps the right to run.
        let writable_code = base_protect == PAGE_EXECUTE_READWRITE;
        if !(data || writable_code) || entry.read_volatile() != from {
            return false;
        }
        if writable_code {
            return AtomicUsize::from_ptr(entry).compare_exchange(from, to, SeqCst, SeqCst).is_ok();
        }
        let mut old = 0;
        if VirtualProtect(entry.cast(), 8, PAGE_READWRITE, &mut old) == 0 {
            return false;
        }
        let done = AtomicUsize::from_ptr(entry).compare_exchange(from, to, SeqCst, SeqCst).is_ok();
        VirtualProtect(entry.cast(), 8, old, &mut old);
        done
    }
}

/// Puts the title's routine back into every entry that holds our hook.
///
/// # Safety
/// `base` is the checked image.
pub unsafe fn restore(base: usize) -> bool {
    let (ours, original) = (hook as RunScript as usize, ORIGINAL.load(SeqCst));
    let mut all = true;
    for rva in title::ENTRIES {
        // SAFETY: a table entry of the checked image.
        unsafe {
            let at = base + rva;
            all &= exchange(at, ours, original) || (at as *const usize).read_volatile() == original;
        }
    }
    all
}

/// Puts the hook into all four entries; `false` if one of them did not hold
/// the title's routine or can't be written.
///
/// # Safety
/// `base` is the checked image.
pub unsafe fn install(base: usize) -> bool {
    let original = base + title::RUN_SCRIPT;
    ORIGINAL.store(original, SeqCst);
    // SAFETY: the slot is never freed, because the DLL stays loaded.
    unsafe {
        let slot = TlsAlloc();
        DEPTH_SLOT.store(slot, SeqCst);
        let ours = hook as RunScript as usize;
        slot != TLS_OUT_OF_INDEXES
            && title::ENTRIES.iter().all(|rva| exchange(base + rva, original, ours))
    }
}

/// Threads that are in our code now.
pub fn inside() -> usize {
    INSIDE.load(SeqCst)
}

#[cfg(test)]
mod tests {
    use windows_sys::Win32::System::Memory::{
        MEM_COMMIT, MEM_RESERVE, PAGE_EXECUTE_READ, VirtualAlloc,
    };

    use super::*;

    /// A page of its own with an entry that holds 1.
    fn entry(protect: u32) -> usize {
        // SAFETY: a new page, written before it gets its protection.
        unsafe {
            let at = VirtualAlloc(std::ptr::null(), 4096, MEM_COMMIT | MEM_RESERVE, PAGE_READWRITE);
            assert!(!at.is_null());
            at.cast::<usize>().write(1);
            let mut old = 0;
            assert!(VirtualProtect(at, 8, protect, &mut old) != 0);
            at as usize
        }
    }

    /// What the entry holds, and the protection of its page.
    fn state(at: usize) -> (usize, u32) {
        // SAFETY: a page of `entry`, which can be read.
        unsafe {
            let mut page: MEMORY_BASIC_INFORMATION = std::mem::zeroed();
            VirtualQuery(at as *const c_void, &mut page, size_of::<MEMORY_BASIC_INFORMATION>());
            ((at as *const usize).read_volatile(), page.Protect)
        }
    }

    #[test]
    fn an_entry_in_code_that_may_be_written_is_changed_as_it_stands() {
        use windows_sys::Win32::System::Memory::PAGE_EXECUTE;
        // SAFETY: entries of our own.
        unsafe {
            // As in an image that a build has mapped by hand.
            let at = entry(PAGE_EXECUTE_READWRITE);
            assert!(exchange(at, 1, 2));
            assert_eq!(state(at), (2, PAGE_EXECUTE_READWRITE));
            // It does not hold what it should: nothing is changed.
            assert!(!exchange(at, 1, 3));
            assert_eq!(state(at), (2, PAGE_EXECUTE_READWRITE));
            // Unaligned and execute-only pages are refused.
            assert!(!exchange(at + 1, 1, 2));
            let exec_only = entry(PAGE_EXECUTE);
            assert!(!exchange(exec_only, 1, 2));
            // Code that may not be written is still refused.
            let at = entry(PAGE_EXECUTE_READ);
            assert!(!exchange(at, 1, 2));
            assert_eq!(state(at), (1, PAGE_EXECUTE_READ));
            // A data page, as in the real image: it is read only again.
            let at = entry(PAGE_READONLY);
            assert!(exchange(at, 1, 2));
            assert_eq!(state(at), (2, PAGE_READONLY));
        }
    }
}
