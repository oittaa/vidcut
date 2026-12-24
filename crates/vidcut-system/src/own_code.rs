use std::io;

pub fn load() {
    let started = crate::threads::spawn("vidcut-code", crate::threads::Work::Interactive, || {
        if let Err(e) = will_need() {
            vidcut_log::debug!("the program code is not loaded ahead: {e}");
        }
    });
    if let Err(e) = started {
        vidcut_log::debug!("the program code is not loaded ahead: {e}");
    }
}

#[cfg(windows)]
fn will_need() -> io::Result<()> {
    use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
    use windows_sys::Win32::System::Memory::{PrefetchVirtualMemory, WIN32_MEMORY_RANGE_ENTRY};
    use windows_sys::Win32::System::ProcessStatus::{GetModuleInformation, MODULEINFO};
    use windows_sys::Win32::System::Threading::GetCurrentProcess;

    let mut program = MODULEINFO::default();
    // SAFETY: reads where this process's own program is; the size given is that of `program`.
    let found = unsafe {
        GetModuleInformation(
            GetCurrentProcess(),
            GetModuleHandleW(std::ptr::null()),
            &raw mut program,
            size_of::<MODULEINFO>() as u32,
        )
    };
    if found == 0 {
        return Err(io::Error::last_os_error());
    }
    let range = WIN32_MEMORY_RANGE_ENTRY {
        VirtualAddress: program.lpBaseOfDll,
        NumberOfBytes: program.SizeOfImage as usize,
    };
    // SAFETY: one range, of the loaded program; the call changes no memory.
    if unsafe { PrefetchVirtualMemory(GetCurrentProcess(), 1, &raw const range, 0) } == 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

#[cfg(all(unix, not(target_os = "macos")))]
fn will_need() -> io::Result<()> {
    unsafe extern "C" fn parts(
        program: *mut libc::dl_phdr_info,
        _: usize,
        out: *mut libc::c_void,
    ) -> libc::c_int {
        // SAFETY: the system gives the headers of a loaded program, and `out` is the list below.
        let (program, headers, out) = unsafe {
            let program = &*program;
            let headers = std::slice::from_raw_parts(program.dlpi_phdr, program.dlpi_phnum.into());
            (program, headers, &mut *out.cast::<Vec<(usize, usize)>>())
        };
        let loaded = headers.iter().filter(|h| h.p_type == libc::PT_LOAD);
        out.extend(loaded.map(|h| {
            let start = program.dlpi_addr as usize + h.p_vaddr as usize;
            (start, h.p_filesz as usize)
        }));
        1
    }

    let mut ranges: Vec<(usize, usize)> = Vec::new();
    // SAFETY: `parts` runs only during the call; the first program it gets is this one.
    unsafe { libc::dl_iterate_phdr(Some(parts), (&raw mut ranges).cast()) };
    ranges.into_iter().try_for_each(advise)
}

#[cfg(target_os = "macos")]
fn will_need() -> io::Result<()> {
    unsafe extern "C" {
        fn getsegmentdata(
            program: *const libc::c_void,
            name: *const libc::c_char,
            size: *mut libc::c_ulong,
        ) -> *mut u8;
    }

    let mut size = 0;
    // SAFETY: `dladdr` finds the program that holds this function, `getsegmentdata` its code.
    let code = unsafe {
        let mut program: libc::Dl_info = std::mem::zeroed();
        if libc::dladdr(will_need as *const libc::c_void, &raw mut program) == 0 {
            return Err(io::Error::other("its place in memory is not known"));
        }
        getsegmentdata(program.dli_fbase, c"__TEXT".as_ptr(), &raw mut size)
    };
    advise((code as usize, size as usize))
}

#[cfg(unix)]
fn advise((start, size): (usize, usize)) -> io::Result<()> {
    // SAFETY: asks for the size of a page.
    let page = unsafe { libc::sysconf(libc::_SC_PAGESIZE) } as usize;
    let first = start - start % page;
    // SAFETY: the range is part of the loaded program; the advice changes no memory.
    match unsafe { libc::madvise(first as *mut _, start + size - first, libc::MADV_WILLNEED) } {
        0 => Ok(()),
        _ => Err(io::Error::last_os_error()),
    }
}
