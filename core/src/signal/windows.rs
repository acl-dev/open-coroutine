use super::{Handler, Signal};
use std::io;
use std::sync::OnceLock;

static PREEMPT_HANDLER: OnceLock<Handler> = OnceLock::new();
static CANCEL_HANDLER: OnceLock<Handler> = OnceLock::new();
#[cfg(test)]
static TEST_HANDLER: OnceLock<Handler> = OnceLock::new();

fn handler_slot(signal: Signal) -> &'static OnceLock<Handler> {
    match signal {
        Signal::Preempt => &PREEMPT_HANDLER,
        Signal::Cancel => &CANCEL_HANDLER,
        #[cfg(test)]
        Signal::Test => &TEST_HANDLER,
    }
}

pub(super) fn current_thread_id() -> usize {
    (unsafe { windows_sys::Win32::System::Threading::GetCurrentThreadId() }) as usize
}

// Windows registration cannot fail; keep `io::Result` to match the platform API used by unix.
#[allow(clippy::unnecessary_wraps)]
pub(super) fn register_handler(signal: Signal, handler: Handler) -> io::Result<()> {
    // Multiple threads may resume their first coroutine concurrently and
    // register the same handler; `get_or_init` makes that race idempotent.
    _ = handler_slot(signal).get_or_init(|| handler);
    Ok(())
}

pub(super) fn send_to_thread(thread: usize, signal: Signal) -> bool {
    let Ok(thread_id) = u32::try_from(thread) else {
        return false;
    };
    let Some(handler) = handler_slot(signal).get().copied() else {
        return false;
    };
    let signum = u32::try_from(std::ffi::c_int::from(signal)).unwrap_or_default();
    hijack(thread_id, handler, signum)
}

/// Size of the trampoline frame written by the monitor thread below the target
/// thread's SP (`[handler, signum, orig_ip]`).
#[cfg(target_arch = "x86_64")]
const TRAMPOLINE_SIZE: usize = 24;
#[cfg(target_arch = "x86")]
const TRAMPOLINE_SIZE: usize = 12;

/// Checks via `VirtualQuery` that `[sp - TRAMPOLINE_SIZE, sp)` lies inside a
/// single committed, writable, non-guard memory region. Only the trampoline is
/// written from the monitor thread; `preempt_asm` itself runs on the target
/// thread where touching `PAGE_GUARD` triggers normal OS stack growth.
fn stack_has_room(sp: usize) -> bool {
    use windows_sys::Win32::System::Memory::{
        MEM_COMMIT, MEMORY_BASIC_INFORMATION, PAGE_EXECUTE_READWRITE, PAGE_EXECUTE_WRITECOPY,
        PAGE_GUARD, PAGE_READWRITE, PAGE_WRITECOPY, VirtualQuery,
    };

    const WRITABLE: u32 =
        PAGE_READWRITE | PAGE_WRITECOPY | PAGE_EXECUTE_READWRITE | PAGE_EXECUTE_WRITECOPY;

    let Some(low) = sp.checked_sub(TRAMPOLINE_SIZE) else {
        return false;
    };
    let mut mbi: MEMORY_BASIC_INFORMATION = unsafe { std::mem::zeroed() };
    let queried = unsafe {
        VirtualQuery(
            low as *const std::ffi::c_void,
            &raw mut mbi,
            size_of::<MEMORY_BASIC_INFORMATION>(),
        )
    };
    if queried == 0 {
        return false;
    }
    if mbi.State != MEM_COMMIT || (mbi.Protect & PAGE_GUARD) != 0 || (mbi.Protect & WRITABLE) == 0 {
        return false;
    }
    let base = mbi.BaseAddress as usize;
    let Some(end) = base.checked_add(mbi.RegionSize) else {
        return false;
    };
    low >= base && sp <= end
}

#[cfg(target_arch = "x86_64")]
fn select_preempt_stub() -> unsafe extern "C" fn() {
    if is_x86_feature_detected!("avx") {
        preempt_asm_avx
    } else {
        preempt_asm
    }
}

fn hijack(thread_id: u32, handler: Handler, signum: u32) -> bool {
    use windows_sys::Win32::Foundation::CloseHandle;
    use windows_sys::Win32::System::Diagnostics::Debug::CONTEXT;
    use windows_sys::Win32::System::Diagnostics::Debug::{GetThreadContext, SetThreadContext};
    use windows_sys::Win32::System::Threading::{
        OpenThread, ResumeThread, SuspendThread, THREAD_GET_CONTEXT, THREAD_SET_CONTEXT,
        THREAD_SUSPEND_RESUME,
    };

    // Windows API requires CONTEXT to be 16-byte aligned for
    // GetThreadContext/SetThreadContext on x86_64. The windows-sys crate
    // defines CONTEXT with #[repr(C)] (natural alignment 8), which is
    // insufficient. This wrapper ensures proper alignment.
    #[cfg(target_arch = "x86_64")]
    #[repr(C, align(16))]
    struct AlignedContext(CONTEXT);

    // `preempt_asm` is a Rust `#[unsafe(naked)]` fn in this module.

    unsafe {
        let handle = OpenThread(
            THREAD_SUSPEND_RESUME | THREAD_GET_CONTEXT | THREAD_SET_CONTEXT,
            0,
            thread_id,
        );
        if handle.is_null() {
            return false;
        }

        if SuspendThread(handle) == u32::MAX {
            _ = CloseHandle(handle);
            return false;
        }

        cfg_if::cfg_if! {
            if #[cfg(target_arch = "x86_64")] {
                let mut aligned = AlignedContext(std::mem::zeroed());
                let context = &mut aligned.0;
                // CONTEXT_CONTROL covers RIP/RSP; CONTEXT_INTEGER is also
                // required so nonvolatile GPRs (notably RBP) are captured and
                // restored instead of being zeroed by SetThreadContext.
                // preempt_asm saves and restores the remaining registers
                // (GPRs, XMMs/YMMs, MXCSR, RFLAGS).
                context.ContextFlags =
                    windows_sys::Win32::System::Diagnostics::Debug::CONTEXT_CONTROL_AMD64
                        | windows_sys::Win32::System::Diagnostics::Debug::CONTEXT_INTEGER_AMD64;
            } else if #[cfg(target_arch = "x86")] {
                let mut context: CONTEXT = std::mem::zeroed();
                let context = &mut context;
                // CONTEXT_CONTROL | CONTEXT_INTEGER for i386
                context.ContextFlags =
                    windows_sys::Win32::System::Diagnostics::Debug::CONTEXT_CONTROL_X86
                        | windows_sys::Win32::System::Diagnostics::Debug::CONTEXT_INTEGER_X86;
            }
        }

        if GetThreadContext(handle, &raw mut *context) == 0 {
            _ = ResumeThread(handle);
            _ = CloseHandle(handle);
            return false;
        }

        cfg_if::cfg_if! {
            if #[cfg(target_arch = "x86_64")] {
                let Ok(sp) = usize::try_from(context.Rsp) else {
                    _ = ResumeThread(handle);
                    _ = CloseHandle(handle);
                    return false;
                };
                if !stack_has_room(sp) {
                    _ = ResumeThread(handle);
                    _ = CloseHandle(handle);
                    return false;
                }
                let stub = select_preempt_stub();
                // Push the handler function pointer, its signum argument, and
                // the original instruction pointer onto the thread's stack.
                // preempt_asm loads the function pointer and argument from the
                // stack, calls it indirectly, then RETs to the original RIP.
                context.Rsp -= 24;
                // [RSP+16] = return address (original RIP)
                *((context.Rsp + 16) as *mut u64) = context.Rip;
                // [RSP+8] = signal number passed to the handler
                *((context.Rsp + 8) as *mut u64) = u64::from(signum);
                // [RSP] = function pointer for preempt_asm to call
                *(context.Rsp as *mut u64) = handler as *const () as u64;
                context.Rip = stub as *const () as u64;
            } else if #[cfg(target_arch = "x86")] {
                if !stack_has_room(context.Esp as usize) {
                    _ = ResumeThread(handle);
                    _ = CloseHandle(handle);
                    return false;
                }
                // Push the handler function pointer, its signum argument, and
                // the original instruction pointer onto the thread's stack.
                // preempt_asm loads the function pointer and argument from the
                // stack, calls it indirectly, then RETs to the original EIP.
                context.Esp -= 12;
                // [ESP+8] = return address (original EIP)
                *((context.Esp + 8) as *mut u32) = context.Eip;
                // [ESP+4] = signal number passed to the handler
                *((context.Esp + 4) as *mut u32) = signum;
                // [ESP] = function pointer for preempt_asm to call
                *(context.Esp as *mut u32) = handler as *const () as u32;
                context.Eip = preempt_asm as *const () as u32;
            }
        }

        if SetThreadContext(handle, &raw const *context) == 0 {
            _ = ResumeThread(handle);
            _ = CloseHandle(handle);
            return false;
        }

        _ = ResumeThread(handle);
        _ = CloseHandle(handle);
        true
    }
}

// Windows preemption: naked assembly stubs that save all registers (including
// MXCSR and, on AVX CPUs, full YMM0-YMM15), clear DF for the Windows x64 ABI,
// call the handler function pointer (passed on the stack by hijack), restore
// registers, and return to the original instruction pointer.
//
// Stack layout on entry (x86_64):
//   [RSP]    = handler function pointer
//   [RSP+8]  = signum argument (ECX)
//   [RSP+16] = original RIP (return address)
//
// `preempt_asm` (SSE) after all register saves:
//   256 (XMM0-XMM15) + 16 (MXCSR + pad) + 120 (15 GPRs) + 8 (RFLAGS) = 400
#[cfg(target_arch = "x86_64")]
#[unsafe(naked)]
#[allow(clippy::too_many_lines)]
unsafe extern "C" fn preempt_asm() {
    std::arch::naked_asm!(
        ".seh_proc .Lpreempt_asm_seh",
        ".Lpreempt_asm_seh:",
        // Applied last when unwinding: skips [handler, signum] so the unwinder
        // pops the saved original RIP as the return address.
        ".seh_stackalloc 16",
        "pushfq",
        ".seh_stackalloc 8",
        "push rax",
        ".seh_pushreg rax",
        "push rcx",
        ".seh_pushreg rcx",
        "push rdx",
        ".seh_pushreg rdx",
        "push rbx",
        ".seh_pushreg rbx",
        "push rbp",
        ".seh_pushreg rbp",
        "push rsi",
        ".seh_pushreg rsi",
        "push rdi",
        ".seh_pushreg rdi",
        "push r8",
        ".seh_pushreg r8",
        "push r9",
        ".seh_pushreg r9",
        "push r10",
        ".seh_pushreg r10",
        "push r11",
        ".seh_pushreg r11",
        "push r12",
        ".seh_pushreg r12",
        "push r13",
        ".seh_pushreg r13",
        "push r14",
        ".seh_pushreg r14",
        "push r15",
        ".seh_pushreg r15",
        "sub rsp, 272",
        ".seh_stackalloc 272",
        "movups [rsp], xmm0",
        "movups [rsp+16], xmm1",
        "movups [rsp+32], xmm2",
        "movups [rsp+48], xmm3",
        "movups [rsp+64], xmm4",
        "movups [rsp+80], xmm5",
        "movups [rsp+96], xmm6",
        ".seh_savexmm xmm6, 96",
        "movups [rsp+112], xmm7",
        ".seh_savexmm xmm7, 112",
        "movups [rsp+128], xmm8",
        ".seh_savexmm xmm8, 128",
        "movups [rsp+144], xmm9",
        ".seh_savexmm xmm9, 144",
        "movups [rsp+160], xmm10",
        ".seh_savexmm xmm10, 160",
        "movups [rsp+176], xmm11",
        ".seh_savexmm xmm11, 176",
        "movups [rsp+192], xmm12",
        ".seh_savexmm xmm12, 192",
        "movups [rsp+208], xmm13",
        ".seh_savexmm xmm13, 208",
        "movups [rsp+224], xmm14",
        ".seh_savexmm xmm14, 224",
        "movups [rsp+240], xmm15",
        ".seh_savexmm xmm15, 240",
        "mov r12, rsp",
        ".seh_setframe r12, 0",
        "stmxcsr [r12 + 256]",
        // Align RSP to 16-byte boundary as required by Windows x64 ABI
        "and rsp, -16",
        // Allocate 32-byte shadow space for Windows x64 calling convention
        "sub rsp, 32",
        ".seh_endprologue",
        // Windows x64 ABI requires DF=0 on function entry; restore happens in popfq.
        "cld",
        // Load fn_ptr and signum from saved stack and call indirectly
        "mov rax, [r12 + 400]",
        "mov ecx, [r12 + 408]",
        "call rax",
        "mov rsp, r12",
        "ldmxcsr [rsp + 256]",
        "movups xmm0, [rsp]",
        "movups xmm1, [rsp+16]",
        "movups xmm2, [rsp+32]",
        "movups xmm3, [rsp+48]",
        "movups xmm4, [rsp+64]",
        "movups xmm5, [rsp+80]",
        "movups xmm6, [rsp+96]",
        "movups xmm7, [rsp+112]",
        "movups xmm8, [rsp+128]",
        "movups xmm9, [rsp+144]",
        "movups xmm10, [rsp+160]",
        "movups xmm11, [rsp+176]",
        "movups xmm12, [rsp+192]",
        "movups xmm13, [rsp+208]",
        "movups xmm14, [rsp+224]",
        "movups xmm15, [rsp+240]",
        "add rsp, 272",
        "pop r15",
        "pop r14",
        "pop r13",
        "pop r12",
        "pop r11",
        "pop r10",
        "pop r9",
        "pop r8",
        "pop rdi",
        "pop rsi",
        "pop rbp",
        "pop rbx",
        "pop rdx",
        "pop rcx",
        "pop rax",
        "popfq",
        // Skip the fn_ptr and signum slots, then RET pops original RIP
        "add rsp, 16",
        "ret",
        ".seh_endproc",
    );
}

// `preempt_asm_avx` (AVX) after all register saves:
//   512 (YMM0-YMM15) + 16 (MXCSR + pad) + 120 (15 GPRs) + 8 (RFLAGS) = 656
#[cfg(target_arch = "x86_64")]
#[unsafe(naked)]
#[allow(clippy::too_many_lines)]
unsafe extern "C" fn preempt_asm_avx() {
    std::arch::naked_asm!(
        ".seh_proc .Lpreempt_asm_avx_seh",
        ".Lpreempt_asm_avx_seh:",
        ".seh_stackalloc 16",
        "pushfq",
        ".seh_stackalloc 8",
        "push rax",
        ".seh_pushreg rax",
        "push rcx",
        ".seh_pushreg rcx",
        "push rdx",
        ".seh_pushreg rdx",
        "push rbx",
        ".seh_pushreg rbx",
        "push rbp",
        ".seh_pushreg rbp",
        "push rsi",
        ".seh_pushreg rsi",
        "push rdi",
        ".seh_pushreg rdi",
        "push r8",
        ".seh_pushreg r8",
        "push r9",
        ".seh_pushreg r9",
        "push r10",
        ".seh_pushreg r10",
        "push r11",
        ".seh_pushreg r11",
        "push r12",
        ".seh_pushreg r12",
        "push r13",
        ".seh_pushreg r13",
        "push r14",
        ".seh_pushreg r14",
        "push r15",
        ".seh_pushreg r15",
        "sub rsp, 528",
        ".seh_stackalloc 528",
        "vmovdqu [rsp], ymm0",
        "vmovdqu [rsp+32], ymm1",
        "vmovdqu [rsp+64], ymm2",
        "vmovdqu [rsp+96], ymm3",
        "vmovdqu [rsp+128], ymm4",
        "vmovdqu [rsp+160], ymm5",
        "vmovdqu [rsp+192], ymm6",
        ".seh_savexmm xmm6, 192",
        "vmovdqu [rsp+224], ymm7",
        ".seh_savexmm xmm7, 224",
        "vmovdqu [rsp+256], ymm8",
        ".seh_savexmm xmm8, 256",
        "vmovdqu [rsp+288], ymm9",
        ".seh_savexmm xmm9, 288",
        "vmovdqu [rsp+320], ymm10",
        ".seh_savexmm xmm10, 320",
        "vmovdqu [rsp+352], ymm11",
        ".seh_savexmm xmm11, 352",
        "vmovdqu [rsp+384], ymm12",
        ".seh_savexmm xmm12, 384",
        "vmovdqu [rsp+416], ymm13",
        ".seh_savexmm xmm13, 416",
        "vmovdqu [rsp+448], ymm14",
        ".seh_savexmm xmm14, 448",
        "vmovdqu [rsp+480], ymm15",
        ".seh_savexmm xmm15, 480",
        "mov r12, rsp",
        ".seh_setframe r12, 0",
        "stmxcsr [r12 + 512]",
        "and rsp, -16",
        "sub rsp, 32",
        ".seh_endprologue",
        "vzeroupper",
        "cld",
        "mov rax, [r12 + 656]",
        "mov ecx, [r12 + 664]",
        "call rax",
        "mov rsp, r12",
        "ldmxcsr [rsp + 512]",
        "vmovdqu ymm0, [rsp]",
        "vmovdqu ymm1, [rsp+32]",
        "vmovdqu ymm2, [rsp+64]",
        "vmovdqu ymm3, [rsp+96]",
        "vmovdqu ymm4, [rsp+128]",
        "vmovdqu ymm5, [rsp+160]",
        "vmovdqu ymm6, [rsp+192]",
        "vmovdqu ymm7, [rsp+224]",
        "vmovdqu ymm8, [rsp+256]",
        "vmovdqu ymm9, [rsp+288]",
        "vmovdqu ymm10, [rsp+320]",
        "vmovdqu ymm11, [rsp+352]",
        "vmovdqu ymm12, [rsp+384]",
        "vmovdqu ymm13, [rsp+416]",
        "vmovdqu ymm14, [rsp+448]",
        "vmovdqu ymm15, [rsp+480]",
        "add rsp, 528",
        "pop r15",
        "pop r14",
        "pop r13",
        "pop r12",
        "pop r11",
        "pop r10",
        "pop r9",
        "pop r8",
        "pop rdi",
        "pop rsi",
        "pop rbp",
        "pop rbx",
        "pop rdx",
        "pop rcx",
        "pop rax",
        "popfq",
        "add rsp, 16",
        "ret",
        ".seh_endproc",
    );
}

// Stack layout on entry (i686):
//   [ESP]   = handler function pointer
//   [ESP+4] = signum argument
//   [ESP+8] = original EIP (return address)
//
// After all register saves, fn_ptr is at [saved_esp + 176]:
//   128 (XMM0-XMM7) + 16 (MXCSR + pad) + 28 (7 GPRs) + 4 (EFLAGS) = 176
#[cfg(target_arch = "x86")]
#[unsafe(naked)]
unsafe extern "C" fn preempt_asm() {
    std::arch::naked_asm!(
        "pushfd",
        "push eax",
        "push ecx",
        "push edx",
        "push ebx",
        "push ebp",
        "push esi",
        "push edi",
        "sub esp, 144",
        "movups [esp], xmm0",
        "movups [esp+16], xmm1",
        "movups [esp+32], xmm2",
        "movups [esp+48], xmm3",
        "movups [esp+64], xmm4",
        "movups [esp+80], xmm5",
        "movups [esp+96], xmm6",
        "movups [esp+112], xmm7",
        "mov ebx, esp",
        "stmxcsr [ebx + 128]",
        // Align ESP to 16-byte boundary for calling convention compliance
        "and esp, -16",
        "sub esp, 12",
        "cld",
        // Load fn_ptr and push signum argument for cdecl, then call indirectly
        "mov eax, [ebx + 176]",
        "push dword ptr [ebx + 180]",
        "call eax",
        "mov esp, ebx",
        "ldmxcsr [esp + 128]",
        "movups xmm0, [esp]",
        "movups xmm1, [esp+16]",
        "movups xmm2, [esp+32]",
        "movups xmm3, [esp+48]",
        "movups xmm4, [esp+64]",
        "movups xmm5, [esp+80]",
        "movups xmm6, [esp+96]",
        "movups xmm7, [esp+112]",
        "add esp, 144",
        "pop edi",
        "pop esi",
        "pop ebp",
        "pop ebx",
        "pop edx",
        "pop ecx",
        "pop eax",
        "popfd",
        // Skip the fn_ptr and signum slots, then RET pops original EIP
        "add esp, 8",
        "ret",
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_stack_has_room() {
        use windows_sys::Win32::System::Memory::{
            MEM_COMMIT, MEM_RELEASE, MEM_RESERVE, PAGE_GUARD, PAGE_READWRITE, VirtualAlloc,
            VirtualFree,
        };

        assert!(!stack_has_room(0));
        assert!(!stack_has_room(TRAMPOLINE_SIZE));
        assert!(stack_has_room(psm::stack_pointer() as usize));

        // Guard page below SP must be rejected so the monitor thread never
        // consumes a target thread's `PAGE_GUARD`.
        let page = crate::common::page_size();
        let mem = unsafe {
            VirtualAlloc(
                std::ptr::null(),
                page * 2,
                MEM_RESERVE | MEM_COMMIT,
                PAGE_READWRITE,
            )
        };
        assert!(!mem.is_null());
        let guard_ok = unsafe { VirtualAlloc(mem, page, MEM_COMMIT, PAGE_READWRITE | PAGE_GUARD) };
        assert!(!guard_ok.is_null());
        let boundary = (mem as usize) + page;
        assert!(!stack_has_room(boundary));
        assert!(!stack_has_room(boundary + TRAMPOLINE_SIZE - 1));
        assert!(stack_has_room(boundary + TRAMPOLINE_SIZE));
        assert_ne!(unsafe { VirtualFree(mem, 0, MEM_RELEASE) }, 0);
    }

    #[cfg(target_arch = "x86_64")]
    #[test]
    fn test_preempt_stub_clears_df_and_preserves_mxcsr() {
        use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};

        static HANDLER_DF_ZERO: AtomicBool = AtomicBool::new(false);
        static HANDLER_SIGNUM: AtomicU32 = AtomicU32::new(0);

        extern "C" fn check_handler(signum: std::ffi::c_int) {
            let flags: u64;
            unsafe {
                std::arch::asm!(
                    "pushfq",
                    "pop {flags}",
                    flags = out(reg) flags,
                    options(nomem, preserves_flags),
                );
            }
            HANDLER_DF_ZERO.store((flags & (1 << 10)) == 0, Ordering::Release);
            HANDLER_SIGNUM.store(signum.cast_unsigned(), Ordering::Release);
            // Dirty MXCSR rounding mode (RC=round down) so restoration is proven.
            let mut mxcsr: u32 = 0;
            unsafe {
                std::arch::asm!("stmxcsr [{ptr}]", ptr = in(reg) &raw mut mxcsr);
                mxcsr = (mxcsr & !(0b11 << 13)) | (0b01 << 13);
                std::arch::asm!("ldmxcsr [{ptr}]", ptr = in(reg) &raw const mxcsr);
            }
        }

        let stub = select_preempt_stub();
        let mut before_mxcsr: u32 = 0;
        let mut after_mxcsr: u32 = 0;
        let after_flags: u64;
        unsafe {
            std::arch::asm!("stmxcsr [{ptr}]", ptr = in(reg) &raw mut before_mxcsr);
            std::arch::asm!(
                "sub rsp, 24",
                "lea rax, [rip + 2f]",
                "mov qword ptr [rsp + 16], rax",
                "mov qword ptr [rsp + 8], 16",
                "mov qword ptr [rsp], {handler}",
                "std",
                "jmp {stub}",
                "2:",
                "pushfq",
                "pop rax",
                "cld",
                handler = in(reg) check_handler as *const () as u64,
                stub = in(reg) stub as *const () as u64,
                out("rax") after_flags,
                clobber_abi("C"),
            );
            std::arch::asm!("stmxcsr [{ptr}]", ptr = in(reg) &raw mut after_mxcsr);
        }
        assert!(
            HANDLER_DF_ZERO.load(Ordering::Acquire),
            "handler must run with DF=0"
        );
        assert_eq!(HANDLER_SIGNUM.load(Ordering::Acquire), 16);
        assert_ne!(
            after_flags & (1 << 10),
            0,
            "original DF=1 must be restored on return"
        );
        assert_eq!(before_mxcsr, after_mxcsr, "MXCSR must be restored");
    }

    #[cfg(target_arch = "x86_64")]
    #[test]
    fn test_preempt_stub_preserves_ymm_upper_lanes() {
        if !std::is_x86_feature_detected!("avx") {
            return;
        }
        extern "C" fn clobber_ymm(_signum: std::ffi::c_int) {
            let zeroes = [0u64; 4];
            unsafe {
                std::arch::asm!(
                    "vmovdqu ymm0, [{z}]",
                    "vmovdqu ymm6, [{z}]",
                    z = in(reg) zeroes.as_ptr(),
                    options(readonly),
                );
            }
        }

        let stub = select_preempt_stub();
        let expected: [u64; 4] = [
            0x1111_2222_3333_4444,
            0x5555_6666_7777_8888,
            0x9999_aaaa_bbbb_cccc,
            0xdddd_eeee_ffff_0123,
        ];
        let mut out0 = [0u64; 4];
        let mut out6 = [0u64; 4];
        unsafe {
            std::arch::asm!(
                "vmovdqu ymm0, [{exp}]",
                "vmovdqu ymm6, [{exp}]",
                "sub rsp, 24",
                "lea rax, [rip + 2f]",
                "mov qword ptr [rsp + 16], rax",
                "mov qword ptr [rsp + 8], 16",
                "mov qword ptr [rsp], {handler}",
                "jmp {stub}",
                "2:",
                "vmovdqu [{o0}], ymm0",
                "vmovdqu [{o6}], ymm6",
                "vzeroupper",
                exp = in(reg) expected.as_ptr(),
                handler = in(reg) clobber_ymm as *const () as u64,
                stub = in(reg) stub as *const () as u64,
                o0 = in(reg) out0.as_mut_ptr(),
                o6 = in(reg) out6.as_mut_ptr(),
                out("rax") _,
                clobber_abi("C"),
            );
        }
        assert_eq!(out0, expected, "YMM0 must be preserved across preemption");
        assert_eq!(out6, expected, "YMM6 must be preserved across preemption");
    }
}
