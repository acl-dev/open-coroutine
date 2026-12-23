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

pub(super) fn register_handler(signal: Signal, handler: Handler) -> io::Result<()> {
    let slot = handler_slot(signal);
    if slot.get().is_some() {
        return Ok(());
    }
    slot.set(handler).map_err(|_| {
        io::Error::new(
            io::ErrorKind::AlreadyExists,
            "signal handler already registered",
        )
    })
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

    unsafe extern "C" {
        fn preempt_asm();
    }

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
                // (GPRs, XMMs, RFLAGS).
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
                if !rip_is_hijackable(context.Rip) {
                    _ = ResumeThread(handle);
                    _ = CloseHandle(handle);
                    return false;
                }
            } else if #[cfg(target_arch = "x86")] {
                if !rip_is_hijackable(u64::from(context.Eip)) {
                    _ = ResumeThread(handle);
                    _ = CloseHandle(handle);
                    return false;
                }
            }
        }

        cfg_if::cfg_if! {
            if #[cfg(target_arch = "x86_64")] {
                // Push the handler function pointer, its signum argument, and
                // the original instruction pointer onto the thread's stack.
                // preempt_asm loads the function pointer and argument from the
                // stack, calls it indirectly, then RETs to the original RIP.
                // Safety: the target thread's stack has ample space below the
                // current RSP for the trampoline slots and handler frame.
                context.Rsp -= 24;
                // [RSP+16] = return address (original RIP)
                *((context.Rsp + 16) as *mut u64) = context.Rip;
                // [RSP+8] = signal number passed to the handler
                *((context.Rsp + 8) as *mut u64) = u64::from(signum);
                // [RSP] = function pointer for preempt_asm to call
                *(context.Rsp as *mut u64) = handler as *const () as u64;
                context.Rip = preempt_asm as *const () as u64;
            } else if #[cfg(target_arch = "x86")] {
                // Push the handler function pointer, its signum argument, and
                // the original instruction pointer onto the thread's stack.
                // preempt_asm loads the function pointer and argument from the
                // stack, calls it indirectly, then RETs to the original EIP.
                // Safety: the target thread's stack has ample space below the
                // current ESP for the trampoline slots and handler frame.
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

/// Whether this process is an emulated x64 binary on ARM64 Windows
/// (Prism). `IsWow64Process2` reports the *native* machine separately
/// from the process machine; only the emulation case needs the RIP
/// guard below.
#[cfg(any(target_arch = "x86_64", target_arch = "x86"))]
fn is_emulated() -> bool {
    use windows_sys::Win32::System::SystemInformation::{
        IMAGE_FILE_MACHINE_ARM64, IMAGE_FILE_MACHINE_UNKNOWN,
    };
    use windows_sys::Win32::System::Threading::{GetCurrentProcess, IsWow64Process2};
    static EMULATED: OnceLock<bool> = OnceLock::new();
    *EMULATED.get_or_init(|| unsafe {
        let mut process_machine = IMAGE_FILE_MACHINE_UNKNOWN;
        let mut native_machine = IMAGE_FILE_MACHINE_UNKNOWN;
        IsWow64Process2(
            GetCurrentProcess(),
            &raw mut process_machine,
            &raw mut native_machine,
        ) != 0
            && native_machine == IMAGE_FILE_MACHINE_ARM64
    })
}

/// Whether `rip` is safe to return to after `preempt_asm`.
///
/// Under x64-on-ARM64 emulation (Prism), `GetThreadContext` can leak a
/// *native* RIP for a thread caught inside a syscall — it lands inside
/// ntdll's native stub region rather than at resumable guest code, and
/// returning there executes host bytes as x86 and crashes the process
/// (observed: `test_handler_delivery` hangs/crashes the whole test
/// binary). ntdll is the only module the emulator shares with the
/// native side, so under emulation RIPs inside it are rejected and the
/// hijack reports failure for the caller to retry; real x64 Windows
/// short-circuits and is unaffected.
#[cfg(any(target_arch = "x86_64", target_arch = "x86"))]
fn rip_is_hijackable(rip: u64) -> bool {
    use windows_sys::Win32::Foundation::HMODULE;
    use windows_sys::Win32::System::LibraryLoader::{GetModuleFileNameW, GetModuleHandleExW};
    const GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS: u32 = 0x4;
    const GET_MODULE_HANDLE_EX_FLAG_UNCHANGED_REFCOUNT: u32 = 0x2;
    if !is_emulated() {
        return true;
    }
    unsafe {
        let mut module: HMODULE = std::ptr::null_mut();
        if GetModuleHandleExW(
            GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS | GET_MODULE_HANDLE_EX_FLAG_UNCHANGED_REFCOUNT,
            rip as *const u16,
            &raw mut module,
        ) == 0
            || module.is_null()
        {
            return false;
        }
        let mut buf = [0u16; 260];
        let n = GetModuleFileNameW(module, buf.as_mut_ptr(), 260);
        if n == 0 {
            return false;
        }
        let path = String::from_utf16_lossy(&buf[..n as usize]);
        !path
            .rsplit(['\\', '/'])
            .next()
            .is_some_and(|name| name.eq_ignore_ascii_case("ntdll.dll"))
    }
}

// Windows preemption: assembly stub that saves all registers, calls the
// handler function pointer (passed on the stack by hijack), restores
// registers, and returns to the original instruction pointer.
//
// Stack layout on entry:
//   [RSP]    = handler function pointer
//   [RSP+8]  = signum argument (ECX)
//   [RSP+16] = original RIP (return address)
//
// After all register saves, fn_ptr is at [saved_rsp + 384]:
//   256 (XMM0-XMM15) + 120 (15 GPRs: RAX,RCX,RDX,RBX,RBP,RSI,RDI,R8-R15)
//   + 8 (RFLAGS) = 384
#[cfg(target_arch = "x86_64")]
std::arch::global_asm!(
    ".globl preempt_asm",
    ".def preempt_asm",
    "  .scl 2",
    "  .type 32",
    ".endef",
    "preempt_asm:",
    "pushfq",
    "push rax",
    "push rcx",
    "push rdx",
    "push rbx",
    "push rbp",
    "push rsi",
    "push rdi",
    "push r8",
    "push r9",
    "push r10",
    "push r11",
    "push r12",
    "push r13",
    "push r14",
    "push r15",
    "sub rsp, 256",
    "movups [rsp], xmm0",
    "movups [rsp+16], xmm1",
    "movups [rsp+32], xmm2",
    "movups [rsp+48], xmm3",
    "movups [rsp+64], xmm4",
    "movups [rsp+80], xmm5",
    "movups [rsp+96], xmm6",
    "movups [rsp+112], xmm7",
    "movups [rsp+128], xmm8",
    "movups [rsp+144], xmm9",
    "movups [rsp+160], xmm10",
    "movups [rsp+176], xmm11",
    "movups [rsp+192], xmm12",
    "movups [rsp+208], xmm13",
    "movups [rsp+224], xmm14",
    "movups [rsp+240], xmm15",
    "mov r12, rsp",
    // Align RSP to 16-byte boundary as required by Windows x64 ABI
    "and rsp, -16",
    // Allocate 32-byte shadow space for Windows x64 calling convention
    "sub rsp, 32",
    // Load fn_ptr and signum from saved stack and call indirectly
    "mov rax, [r12 + 384]",
    "mov ecx, [r12 + 392]",
    "call rax",
    "mov rsp, r12",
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
    "add rsp, 256",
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
);

// Stack layout on entry (i686):
//   [ESP]   = handler function pointer
//   [ESP+4] = signum argument
//   [ESP+8] = original EIP (return address)
//
// After all register saves, fn_ptr is at [saved_esp + 160]:
//   128 (XMM0-XMM7) + 28 (7 GPRs: EAX,ECX,EDX,EBX,EBP,ESI,EDI)
//   + 4 (EFLAGS) = 160
#[cfg(target_arch = "x86")]
std::arch::global_asm!(
    ".globl _preempt_asm",
    ".def _preempt_asm",
    "  .scl 2",
    "  .type 32",
    ".endef",
    "_preempt_asm:",
    "pushfd",
    "push eax",
    "push ecx",
    "push edx",
    "push ebx",
    "push ebp",
    "push esi",
    "push edi",
    "sub esp, 128",
    "movups [esp], xmm0",
    "movups [esp+16], xmm1",
    "movups [esp+32], xmm2",
    "movups [esp+48], xmm3",
    "movups [esp+64], xmm4",
    "movups [esp+80], xmm5",
    "movups [esp+96], xmm6",
    "movups [esp+112], xmm7",
    "mov ebx, esp",
    // Align ESP to 16-byte boundary for calling convention compliance
    "and esp, -16",
    // Load fn_ptr and push signum argument for cdecl, then call indirectly
    "mov eax, [ebx + 160]",
    "push dword ptr [ebx + 164]",
    "call eax",
    "mov esp, ebx",
    "movups xmm0, [esp]",
    "movups xmm1, [esp+16]",
    "movups xmm2, [esp+32]",
    "movups xmm3, [esp+48]",
    "movups xmm4, [esp+64]",
    "movups xmm5, [esp+80]",
    "movups xmm6, [esp+96]",
    "movups xmm7, [esp+112]",
    "add esp, 128",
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
