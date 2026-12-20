//! Pure Win32 FFI (`extern "system"`, zero extra crates) Windows AppContainer +
//! pre-resume hardened Job Object execution for untrusted add-on executables.
//!
//! Enforced controls:
//! 1. Zero-TOCTOU binary lock (`CreateFileW` with `FILE_SHARE_READ` only + streaming SHA-256).
//! 2. Zero-capability AppContainer SID (`ImugiHub.AddonSandbox.v1`, zero network/device caps).
//! 3. Scoped temporary DACL ACEs with protected-folder read-accessibility check and RAII revoke.
//! 4. Pre-resume hardened Job Object (`KILL_ON_JOB_CLOSE`, `ACTIVE_PROCESS = 4`, UI restrictions)
//!    and explicit `PROC_THREAD_ATTRIBUTE_HANDLE_LIST` whitelist.

use std::path::{Path, PathBuf};

/// Configuration for running an executable inside the Windows AppContainer sandbox.
pub struct SandboxedSpawnConfig<'a> {
    pub exe_path: &'a Path,
    pub expected_sha256: &'a str,
    pub args: &'a [String],
    pub work_dir: &'a Path,
    pub envs: &'a [(&'a str, &'a str)],
    pub ro_paths: &'a [PathBuf],
    pub rw_paths: &'a [PathBuf],
    pub max_stdout_bytes: usize,
    pub max_stderr_bytes: usize,
}

/// Captured result from a sandboxed process execution.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SandboxedOutput {
    pub status_code: i32,
    pub stdout: String,
    pub stderr: String,
    pub stdout_truncated: bool,
}

/// Convenience wrapper that runs a sandboxed process without a line streaming callback.
#[cfg(test)]
pub fn run_sandboxed_process_buffered(
    cfg: &SandboxedSpawnConfig<'_>,
) -> Result<SandboxedOutput, String> {
    run_sandboxed_process(cfg, |_| {})
}

#[cfg(not(windows))]
pub fn run_sandboxed_process<F>(
    _cfg: &SandboxedSpawnConfig<'_>,
    _on_stdout_line: F,
) -> Result<SandboxedOutput, String>
where
    F: FnMut(&str),
{
    Err("Windows AppContainer sandbox is only supported on Windows".to_string())
}

#[cfg(windows)]
pub fn run_sandboxed_process<F>(
    cfg: &SandboxedSpawnConfig<'_>,
    on_stdout_line: F,
) -> Result<SandboxedOutput, String>
where
    F: FnMut(&str),
{
    win_impl::run_sandboxed_process_impl(cfg, on_stdout_line)
}

#[cfg(windows)]
mod win_impl {
    use super::{SandboxedOutput, SandboxedSpawnConfig};
    use sha2::{Digest, Sha256};
    use std::collections::BTreeMap;
    use std::ffi::{c_void, OsStr};
    use std::mem::{size_of, size_of_val, zeroed};
    use std::os::windows::ffi::OsStrExt;
    use std::path::{Path, PathBuf};
    use std::ptr;
    use std::sync::Mutex;

    type Handle = isize;
    type Bool = i32;
    type Dword = u32;
    type Hresult = i32;
    type Psid = *mut c_void;
    type Pacl = *mut c_void;

    const INVALID_HANDLE_VALUE: Handle = -1;

    // Access rights & file flags
    const GENERIC_READ: Dword = 0x8000_0000;
    const GENERIC_WRITE: Dword = 0x4000_0000;
    const GENERIC_EXECUTE: Dword = 0x2000_0000;
    const GENERIC_ALL: Dword = 0x1000_0000;

    const DELETE_ACCESS: Dword = 0x0001_0000;
    const FILE_GENERIC_READ: Dword = 0x0012_0089;
    const FILE_GENERIC_WRITE: Dword = 0x0012_0116;
    const FILE_GENERIC_EXECUTE: Dword = 0x0012_00A0;
    const FILE_RX: Dword = FILE_GENERIC_READ | FILE_GENERIC_EXECUTE;
    const FILE_RWXD: Dword =
        FILE_GENERIC_READ | FILE_GENERIC_WRITE | FILE_GENERIC_EXECUTE | DELETE_ACCESS;

    const FILE_SHARE_READ: Dword = 0x0000_0001;
    const FILE_SHARE_WRITE: Dword = 0x0000_0002;
    const OPEN_EXISTING: Dword = 3;
    const FILE_ATTRIBUTE_NORMAL: Dword = 0x0000_0080;

    const HANDLE_FLAG_INHERIT: Dword = 0x0000_0001;
    const STARTF_USESTDHANDLES: Dword = 0x0000_0100;

    // Process creation flags
    const CREATE_SUSPENDED: Dword = 0x0000_0004;
    const CREATE_UNICODE_ENVIRONMENT: Dword = 0x0000_0400;
    const EXTENDED_STARTUPINFO_PRESENT: Dword = 0x0008_0000;
    const CREATE_NO_WINDOW: Dword = 0x0800_0000;

    // ProcThreadAttribute constants
    const PROC_THREAD_ATTRIBUTE_HANDLE_LIST: usize = 0x0002_0002;
    const PROC_THREAD_ATTRIBUTE_SECURITY_CAPABILITIES: usize = 0x0002_0009;

    // Job Object constants
    const JOB_OBJECT_BASIC_UI_RESTRICTIONS: Dword = 4;
    const JOB_OBJECT_EXTENDED_LIMIT_INFORMATION: Dword = 9;
    const JOB_OBJECT_LIMIT_ACTIVE_PROCESS: Dword = 0x0000_0008;
    const JOB_OBJECT_LIMIT_DIE_ON_UNHANDLED_EXCEPTION: Dword = 0x0000_0400;
    const JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE: Dword = 0x0000_2000;
    const JOB_OBJECT_UILIMIT_ALL: Dword = 0x0000_00FF;

    // Security / ACL constants
    const SE_FILE_OBJECT: Dword = 1;
    const DACL_SECURITY_INFORMATION: Dword = 0x0000_0004;
    const GRANT_ACCESS: Dword = 1;
    const REVOKE_ACCESS: Dword = 4;
    const NO_INHERITANCE: Dword = 0x0;
    const SUB_CONTAINERS_AND_OBJECTS_INHERIT: Dword = 0x3;
    const NO_MULTIPLE_TRUSTEE: Dword = 0;
    const TRUSTEE_IS_SID: Dword = 0;
    const TRUSTEE_IS_UNKNOWN: Dword = 0;
    const ACL_SIZE_INFORMATION_CLASS: Dword = 2;
    const ACCESS_ALLOWED_ACE_TYPE: u8 = 0;
    const ACCESS_DENIED_ACE_TYPE: u8 = 1;
    const INHERIT_ONLY_ACE: u8 = 0x08;

    const ERROR_SUCCESS: Dword = 0;
    const ERROR_BROKEN_PIPE: Dword = 109;
    const ERROR_INSUFFICIENT_BUFFER: Dword = 122;
    const HRESULT_ALREADY_EXISTS: Hresult = 0x8007_00B7u32 as Hresult;
    const INFINITE: Dword = 0xFFFF_FFFF;

    const APPCONTAINER_NAME: &str = "ImugiHub.AddonSandbox.v1";
    const APPCONTAINER_DISPLAY: &str = "Imugi Hub Addon Sandbox";
    const APPCONTAINER_DESC: &str = "Zero-network AppContainer sandbox for Imugi Hub add-ons";
    const ALL_APP_PACKAGES_SID: &str = "S-1-15-2-1";

    #[repr(C)]
    struct SecurityAttributes {
        n_length: Dword,
        lp_security_descriptor: *mut c_void,
        b_inherit_handle: Bool,
    }

    #[repr(C)]
    struct SecurityCapabilities {
        app_container_sid: Psid,
        capabilities: *mut c_void,
        capability_count: Dword,
        reserved: Dword,
    }

    #[repr(C)]
    struct StartupInfoW {
        cb: Dword,
        lp_reserved: *mut u16,
        lp_desktop: *mut u16,
        lp_title: *mut u16,
        dw_x: Dword,
        dw_y: Dword,
        dw_x_size: Dword,
        dw_y_size: Dword,
        dw_x_count_chars: Dword,
        dw_y_count_chars: Dword,
        dw_fill_attribute: Dword,
        dw_flags: Dword,
        w_show_window: u16,
        cb_reserved2: u16,
        lp_reserved2: *mut u8,
        h_std_input: Handle,
        h_std_output: Handle,
        h_std_error: Handle,
    }

    #[repr(C)]
    struct StartupInfoExW {
        startup_info: StartupInfoW,
        lp_attribute_list: *mut c_void,
    }

    #[repr(C)]
    struct ProcessInformation {
        h_process: Handle,
        h_thread: Handle,
        dw_process_id: Dword,
        dw_thread_id: Dword,
    }

    #[repr(C)]
    struct JobObjectBasicLimitInformation {
        per_process_user_time_limit: i64,
        per_job_user_time_limit: i64,
        limit_flags: Dword,
        minimum_working_set_size: usize,
        maximum_working_set_size: usize,
        active_process_limit: Dword,
        affinity: usize,
        priority_class: Dword,
        scheduling_class: Dword,
    }

    #[repr(C)]
    struct IoCounters {
        read_operation_count: u64,
        write_operation_count: u64,
        other_operation_count: u64,
        read_transfer_count: u64,
        write_transfer_count: u64,
        other_transfer_count: u64,
    }

    #[repr(C)]
    struct JobObjectExtendedLimitInformation {
        basic_limit_information: JobObjectBasicLimitInformation,
        io_info: IoCounters,
        process_memory_limit: usize,
        job_memory_limit: usize,
        peak_process_memory_used: usize,
        peak_job_memory_used: usize,
    }

    #[repr(C)]
    struct JobObjectBasicUiRestrictions {
        ui_restrictions_class: Dword,
    }

    #[repr(C)]
    struct TrusteeW {
        p_multiple_trustee: *mut TrusteeW,
        multiple_trustee_operation: Dword,
        trustee_form: Dword,
        trustee_type: Dword,
        ptstr_name: *mut u16,
    }

    #[repr(C)]
    struct ExplicitAccessW {
        grf_access_permissions: Dword,
        grf_access_mode: Dword,
        grf_inheritance: Dword,
        trustee: TrusteeW,
    }

    #[repr(C)]
    struct AclSizeInformation {
        ace_count: Dword,
        acl_bytes_in_use: Dword,
        acl_bytes_free: Dword,
    }

    #[repr(C)]
    struct AceHeader {
        ace_type: u8,
        ace_flags: u8,
        ace_size: u16,
    }

    #[repr(C)]
    struct AccessAce {
        header: AceHeader,
        mask: Dword,
        sid_start: Dword,
    }

    #[link(name = "kernel32")]
    extern "system" {
        fn GetLastError() -> Dword;
        fn CloseHandle(h_object: Handle) -> Bool;
        fn LocalFree(h_mem: *mut c_void) -> *mut c_void;

        fn CreateFileW(
            lp_file_name: *const u16,
            dw_desired_access: Dword,
            dw_share_mode: Dword,
            lp_security_attributes: *mut SecurityAttributes,
            dw_creation_disposition: Dword,
            dw_flags_and_attributes: Dword,
            h_template_file: Handle,
        ) -> Handle;

        fn ReadFile(
            h_file: Handle,
            lp_buffer: *mut c_void,
            n_number_of_bytes_to_read: Dword,
            lp_number_of_bytes_read: *mut Dword,
            lp_overlapped: *mut c_void,
        ) -> Bool;

        fn CreatePipe(
            h_read_pipe: *mut Handle,
            h_write_pipe: *mut Handle,
            lp_pipe_attributes: *mut SecurityAttributes,
            n_size: Dword,
        ) -> Bool;

        fn SetHandleInformation(
            h_object: Handle,
            dw_mask: Dword,
            dw_flags: Dword,
        ) -> Bool;

        fn InitializeProcThreadAttributeList(
            lp_attribute_list: *mut c_void,
            dw_attribute_count: Dword,
            dw_flags: Dword,
            lp_size: *mut usize,
        ) -> Bool;

        fn UpdateProcThreadAttribute(
            lp_attribute_list: *mut c_void,
            dw_flags: Dword,
            attribute: usize,
            lp_value: *mut c_void,
            cb_size: usize,
            lp_previous_value: *mut c_void,
            lp_return_size: *mut usize,
        ) -> Bool;

        fn DeleteProcThreadAttributeList(lp_attribute_list: *mut c_void);

        fn GetCurrentProcess() -> Handle;

        fn CreateProcessW(
            lp_application_name: *const u16,
            lp_command_line: *mut u16,
            lp_process_attributes: *mut SecurityAttributes,
            lp_thread_attributes: *mut SecurityAttributes,
            b_inherit_handles: Bool,
            dw_creation_flags: Dword,
            lp_environment: *mut c_void,
            lp_current_directory: *const u16,
            lp_startup_info: *mut StartupInfoW,
            lp_process_information: *mut ProcessInformation,
        ) -> Bool;

        fn CreateJobObjectW(
            lp_job_attributes: *mut c_void,
            lp_name: *const u16,
        ) -> Handle;

        fn SetInformationJobObject(
            h_job: Handle,
            job_object_information_class: Dword,
            lp_job_object_information: *const c_void,
            cb_job_object_information_length: Dword,
        ) -> Bool;

        fn AssignProcessToJobObject(h_job: Handle, h_process: Handle) -> Bool;
        fn ResumeThread(h_thread: Handle) -> Dword;
        fn TerminateProcess(h_process: Handle, u_exit_code: Dword) -> Bool;
        fn WaitForSingleObject(h_handle: Handle, dw_milliseconds: Dword) -> Dword;
        fn GetExitCodeProcess(h_process: Handle, lp_exit_code: *mut Dword) -> Bool;
    }

    #[link(name = "userenv")]
    extern "system" {
        fn CreateAppContainerProfile(
            psz_app_container_name: *const u16,
            psz_display_name: *const u16,
            psz_description: *const u16,
            p_capabilities: *mut c_void,
            dw_capability_count: Dword,
            pp_sid_app_container_sid: *mut Psid,
        ) -> Hresult;

        fn DeriveAppContainerSidFromAppContainerName(
            psz_app_container_name: *const u16,
            ppsid_app_container_sid: *mut Psid,
        ) -> Hresult;
    }

    #[link(name = "advapi32")]
    extern "system" {
        fn FreeSid(p_sid: Psid) -> *mut c_void;
        fn EqualSid(p_sid1: Psid, p_sid2: Psid) -> Bool;
        fn ConvertStringSidToSidW(string_sid: *const u16, sid: *mut Psid) -> Bool;

        fn GetNamedSecurityInfoW(
            p_object_name: *const u16,
            object_type: Dword,
            security_info: Dword,
            ppsid_owner: *mut Psid,
            ppsid_group: *mut Psid,
            pp_dacl: *mut Pacl,
            pp_sacl: *mut Pacl,
            pp_security_descriptor: *mut *mut c_void,
        ) -> Dword;

        fn SetEntriesInAclW(
            c_count_of_explicit_entries: Dword,
            p_list_of_explicit_entries: *mut ExplicitAccessW,
            old_acl: Pacl,
            new_acl: *mut Pacl,
        ) -> Dword;

        fn SetNamedSecurityInfoW(
            p_object_name: *mut u16,
            object_type: Dword,
            security_info: Dword,
            psid_owner: Psid,
            psid_group: Psid,
            p_dacl: Pacl,
            p_sacl: Pacl,
        ) -> Dword;

        fn GetAclInformation(
            p_acl: Pacl,
            p_acl_information: *mut c_void,
            n_acl_information_length: Dword,
            dw_acl_information_class: Dword,
        ) -> Bool;

        fn GetAce(p_acl: Pacl, dw_ace_index: Dword, p_ace: *mut *mut c_void) -> Bool;

        fn OpenProcessToken(
            process_handle: Handle,
            desired_access: Dword,
            token_handle: *mut Handle,
        ) -> Bool;

        fn DuplicateTokenEx(
            h_existing_token: Handle,
            dw_desired_access: Dword,
            lp_token_attributes: *mut SecurityAttributes,
            impersonation_level: Dword,
            token_type: Dword,
            ph_new_token: *mut Handle,
        ) -> Bool;

        fn SetTokenInformation(
            token_handle: Handle,
            token_information_class: Dword,
            token_information: *mut c_void,
            token_information_length: Dword,
        ) -> Bool;

        fn ConvertStringSecurityDescriptorToSecurityDescriptorW(
            string_security_descriptor: *const u16,
            string_sd_revision: Dword,
            security_descriptor: *mut *mut c_void,
            security_descriptor_size: *mut Dword,
        ) -> Bool;

        fn GetSecurityDescriptorSacl(
            p_security_descriptor: *mut c_void,
            lpb_sacl_present: *mut Bool,
            p_sacl: *mut Pacl,
            lpb_sacl_defaulted: *mut Bool,
        ) -> Bool;

        fn CreateProcessAsUserW(
            h_token: Handle,
            lp_application_name: *const u16,
            lp_command_line: *mut u16,
            lp_process_attributes: *mut SecurityAttributes,
            lp_thread_attributes: *mut SecurityAttributes,
            b_inherit_handles: Bool,
            dw_creation_flags: Dword,
            lp_environment: *mut c_void,
            lp_current_directory: *const u16,
            lp_startup_info: *mut StartupInfoW,
            lp_process_information: *mut ProcessInformation,
        ) -> Bool;
    }

    const LABEL_SECURITY_INFORMATION: Dword = 0x0000_0010;
    const SDDL_REVISION_1: Dword = 1;
    const TOKEN_ASSIGN_PRIMARY: Dword = 0x0001;
    const TOKEN_DUPLICATE: Dword = 0x0002;
    const TOKEN_QUERY: Dword = 0x0008;
    const TOKEN_ADJUST_DEFAULT: Dword = 0x0080;
    const MAXIMUM_ALLOWED: Dword = 0x0200_0000;
    const SECURITY_IMPERSONATION: Dword = 2;
    const TOKEN_PRIMARY: Dword = 1;
    const TOKEN_INTEGRITY_LEVEL: Dword = 25;
    const SE_GROUP_INTEGRITY: Dword = 0x0000_0020;
    const LOW_INTEGRITY_SID_STR: &str = "S-1-16-4096";
    const LOW_INTEGRITY_SDDL: &str = "S:(ML;OICI;NW;;;LW)";
    const MEDIUM_INTEGRITY_SDDL: &str = "S:(ML;OICI;NW;;;ME)";

    #[repr(C)]
    struct SidAndAttributes {
        sid: Psid,
        attributes: Dword,
    }

    #[repr(C)]
    struct TokenMandatoryLabel {
        label: SidAndAttributes,
    }

    fn set_mandatory_label(path: &Path, sddl: &str) -> Result<(), String> {
        let sddl_w = str_to_wide_null(sddl);
        let mut sd: *mut c_void = ptr::null_mut();
        if unsafe {
            ConvertStringSecurityDescriptorToSecurityDescriptorW(
                sddl_w.as_ptr(),
                SDDL_REVISION_1,
                &mut sd,
                ptr::null_mut(),
            )
        } == 0
            || sd.is_null()
        {
            return Err(format!(
                "ConvertStringSecurityDescriptorToSecurityDescriptorW failed (err={})",
                unsafe { GetLastError() }
            ));
        }
        let mut sacl_present: Bool = 0;
        let mut sacl: Pacl = ptr::null_mut();
        let mut sacl_defaulted: Bool = 0;
        let ok = unsafe {
            GetSecurityDescriptorSacl(sd, &mut sacl_present, &mut sacl, &mut sacl_defaulted)
        };
        if ok == 0 || sacl_present == 0 {
            unsafe { LocalFree(sd); }
            return Err("Failed extracting mandatory label SACL".into());
        }
        let mut path_w = to_wide_null(path.as_os_str());
        let rc = unsafe {
            SetNamedSecurityInfoW(
                path_w.as_mut_ptr(),
                SE_FILE_OBJECT,
                LABEL_SECURITY_INFORMATION,
                ptr::null_mut(),
                ptr::null_mut(),
                ptr::null_mut(),
                sacl,
            )
        };
        unsafe { LocalFree(sd); }
        if rc != 0 {
            return Err(format!(
                "SetNamedSecurityInfoW(LABEL) failed on '{}' (err={rc})",
                path.display()
            ));
        }
        Ok(())
    }

    struct LowIntegrityLabelGuard {
        labeled_paths: Vec<PathBuf>,
    }

    impl LowIntegrityLabelGuard {
        fn new() -> Self {
            Self { labeled_paths: Vec::new() }
        }
        fn label_low(&mut self, path: &Path) -> Result<(), String> {
            set_mandatory_label(path, LOW_INTEGRITY_SDDL)?;
            self.labeled_paths.push(path.to_path_buf());
            Ok(())
        }
    }

    impl Drop for LowIntegrityLabelGuard {
        fn drop(&mut self) {
            for p in self.labeled_paths.iter().rev() {
                let _ = set_mandatory_label(p, MEDIUM_INTEGRITY_SDDL);
            }
        }
    }

    fn create_low_integrity_primary_token() -> Result<OwnedHandle, String> {
        let mut cur_raw: Handle = 0;
        if unsafe {
            OpenProcessToken(
                GetCurrentProcess(),
                TOKEN_DUPLICATE | TOKEN_ADJUST_DEFAULT | TOKEN_QUERY | TOKEN_ASSIGN_PRIMARY,
                &mut cur_raw,
            )
        } == 0
        {
            return Err(format!("OpenProcessToken failed (err={})", unsafe { GetLastError() }));
        }
        let cur_tok = OwnedHandle::new(cur_raw)
            .ok_or_else(|| "OpenProcessToken returned null handle".to_string())?;

        let mut dup_raw: Handle = 0;
        if unsafe {
            DuplicateTokenEx(
                cur_tok.raw(),
                MAXIMUM_ALLOWED,
                ptr::null_mut(),
                SECURITY_IMPERSONATION,
                TOKEN_PRIMARY,
                &mut dup_raw,
            )
        } == 0
        {
            return Err(format!("DuplicateTokenEx failed (err={})", unsafe { GetLastError() }));
        }
        let low_tok = OwnedHandle::new(dup_raw)
            .ok_or_else(|| "DuplicateTokenEx returned null handle".to_string())?;

        let sid_w = str_to_wide_null(LOW_INTEGRITY_SID_STR);
        let mut low_sid: Psid = ptr::null_mut();
        if unsafe { ConvertStringSidToSidW(sid_w.as_ptr(), &mut low_sid) } == 0 || low_sid.is_null() {
            return Err(format!("ConvertStringSidToSidW(Low) failed (err={})", unsafe { GetLastError() }));
        }
        let owned_sid = OwnedSid {
            ptr: low_sid,
            use_local_free: true,
        };
        let mut tml = TokenMandatoryLabel {
            label: SidAndAttributes {
                sid: owned_sid.raw(),
                attributes: SE_GROUP_INTEGRITY,
            },
        };
        if unsafe {
            SetTokenInformation(
                low_tok.raw(),
                TOKEN_INTEGRITY_LEVEL,
                (&mut tml as *mut TokenMandatoryLabel).cast(),
                size_of::<TokenMandatoryLabel>() as Dword,
            )
        } == 0
        {
            return Err(format!("SetTokenInformation(Low) failed (err={})", unsafe { GetLastError() }));
        }
        Ok(low_tok)
    }

    struct OwnedHandle(Handle);

    impl OwnedHandle {
        fn new(h: Handle) -> Option<Self> {
            if h == 0 || h == INVALID_HANDLE_VALUE {
                None
            } else {
                Some(Self(h))
            }
        }

        fn raw(&self) -> Handle {
            self.0
        }

        fn into_raw(self) -> Handle {
            let h = self.0;
            std::mem::forget(self);
            h
        }
    }

    impl Drop for OwnedHandle {
        fn drop(&mut self) {
            if self.0 != 0 && self.0 != INVALID_HANDLE_VALUE {
                unsafe {
                    CloseHandle(self.0);
                }
            }
        }
    }

    struct OwnedSid {
        ptr: Psid,
        use_local_free: bool,
    }

    impl OwnedSid {
        fn raw(&self) -> Psid {
            self.ptr
        }
    }

    impl Drop for OwnedSid {
        fn drop(&mut self) {
            if !self.ptr.is_null() {
                unsafe {
                    if self.use_local_free {
                        LocalFree(self.ptr);
                    } else {
                        FreeSid(self.ptr);
                    }
                }
            }
        }
    }

    struct ProcThreadAttrList {
        _storage: Vec<u64>,
        ptr: *mut c_void,
    }

    impl ProcThreadAttrList {
        fn new(attr_count: Dword) -> Result<Self, String> {
            let mut size: usize = 0;
            let ok = unsafe {
                InitializeProcThreadAttributeList(ptr::null_mut(), attr_count, 0, &mut size)
            };
            if ok == 0 {
                let err = unsafe { GetLastError() };
                if err != ERROR_INSUFFICIENT_BUFFER || size == 0 {
                    return Err(format!(
                        "InitializeProcThreadAttributeList size query failed (err={err})"
                    ));
                }
            }
            let mut storage = vec![0u64; size.div_ceil(8)];
            let list_ptr = storage.as_mut_ptr() as *mut c_void;
            let ok = unsafe {
                InitializeProcThreadAttributeList(list_ptr, attr_count, 0, &mut size)
            };
            if ok == 0 {
                return Err(format!(
                    "InitializeProcThreadAttributeList failed (err={})",
                    unsafe { GetLastError() }
                ));
            }
            Ok(Self {
                _storage: storage,
                ptr: list_ptr,
            })
        }

        fn update(&mut self, attribute: usize, value: *mut c_void, size: usize) -> Result<(), String> {
            let ok = unsafe {
                UpdateProcThreadAttribute(
                    self.ptr,
                    0,
                    attribute,
                    value,
                    size,
                    ptr::null_mut(),
                    ptr::null_mut(),
                )
            };
            if ok == 0 {
                return Err(format!(
                    "UpdateProcThreadAttribute(0x{attribute:x}) failed (err={})",
                    unsafe { GetLastError() }
                ));
            }
            Ok(())
        }
    }

    impl Drop for ProcThreadAttrList {
        fn drop(&mut self) {
            unsafe {
                DeleteProcThreadAttributeList(self.ptr);
            }
        }
    }

    struct AclGuard {
        app_container_sid: Psid,
        granted_paths: Vec<PathBuf>,
    }

    impl AclGuard {
        fn new(app_container_sid: Psid) -> Self {
            Self {
                app_container_sid,
                granted_paths: Vec::new(),
            }
        }

        fn grant(
            &mut self,
            path: &Path,
            all_app_packages_sid: Psid,
            access_mask: Dword,
            inheritance: Dword,
        ) -> Result<(), String> {
            if !path.exists() {
                return Err(format!(
                    "Sandbox ACL target path does not exist: {}",
                    path.display()
                ));
            }
            // Protected folders (e.g. C:\Windows\System32, C:\Program Files) already grant
            // ALL APPLICATION PACKAGES read/execute; skip SetNamedSecurityInfoW when satisfied.
            if dacl_grants_access(path, self.app_container_sid, all_app_packages_sid, access_mask) {
                return Ok(());
            }
            modify_path_dacl(path, self.app_container_sid, access_mask, GRANT_ACCESS, inheritance)
                .map_err(|e| {
                    format!(
                        "Failed to grant AppContainer ACL on '{}': {e}",
                        path.display()
                    )
                })?;
            self.granted_paths.push(path.to_path_buf());
            Ok(())
        }
    }

    impl Drop for AclGuard {
        fn drop(&mut self) {
            for path in self.granted_paths.iter().rev() {
                let _ = modify_path_dacl(
                    path,
                    self.app_container_sid,
                    0,
                    REVOKE_ACCESS,
                    NO_INHERITANCE,
                );
            }
        }
    }

    fn to_wide_null(s: &OsStr) -> Vec<u16> {
        let mut w: Vec<u16> = s.encode_wide().collect();
        w.push(0);
        w
    }

    fn str_to_wide_null(s: &str) -> Vec<u16> {
        to_wide_null(OsStr::new(s))
    }

    fn expand_generic_file_mask(mask: Dword) -> Dword {
        let mut out = mask;
        if (mask & GENERIC_ALL) != 0 {
            out |= FILE_RWXD;
        }
        if (mask & GENERIC_READ) != 0 {
            out |= FILE_GENERIC_READ;
        }
        if (mask & GENERIC_WRITE) != 0 {
            out |= FILE_GENERIC_WRITE;
        }
        if (mask & GENERIC_EXECUTE) != 0 {
            out |= FILE_GENERIC_EXECUTE;
        }
        out
    }

    fn dacl_grants_access(
        path: &Path,
        app_container_sid: Psid,
        all_app_packages_sid: Psid,
        required_mask: Dword,
    ) -> bool {
        let path_w = to_wide_null(path.as_os_str());
        let mut p_dacl: Pacl = ptr::null_mut();
        let mut p_sd: *mut c_void = ptr::null_mut();
        let rc = unsafe {
            GetNamedSecurityInfoW(
                path_w.as_ptr(),
                SE_FILE_OBJECT,
                DACL_SECURITY_INFORMATION,
                ptr::null_mut(),
                ptr::null_mut(),
                &mut p_dacl,
                ptr::null_mut(),
                &mut p_sd,
            )
        };
        if rc != ERROR_SUCCESS {
            return false;
        }
        let granted = if p_dacl.is_null() {
            // Null DACL grants full access to everyone.
            true
        } else {
            let mut info = AclSizeInformation {
                ace_count: 0,
                acl_bytes_in_use: 0,
                acl_bytes_free: 0,
            };
            let ok = unsafe {
                GetAclInformation(
                    p_dacl,
                    (&mut info as *mut AclSizeInformation).cast(),
                    size_of::<AclSizeInformation>() as Dword,
                    ACL_SIZE_INFORMATION_CLASS,
                )
            };
            if ok == 0 {
                false
            } else {
                let mut allowed: Dword = 0;
                let mut denied: Dword = 0;
                for idx in 0..info.ace_count {
                    let mut ace_ptr: *mut c_void = ptr::null_mut();
                    if unsafe { GetAce(p_dacl, idx, &mut ace_ptr) } == 0 || ace_ptr.is_null() {
                        continue;
                    }
                    let ace = unsafe { &*(ace_ptr as *const AccessAce) };
                    if (ace.header.ace_flags & INHERIT_ONLY_ACE) != 0 {
                        continue;
                    }
                    let ace_type = ace.header.ace_type;
                    if ace_type != ACCESS_ALLOWED_ACE_TYPE && ace_type != ACCESS_DENIED_ACE_TYPE {
                        continue;
                    }
                    let sid_ptr = (&ace.sid_start as *const Dword) as Psid;
                    let matches = unsafe {
                        EqualSid(sid_ptr, app_container_sid) != 0
                            || EqualSid(sid_ptr, all_app_packages_sid) != 0
                    };
                    if !matches {
                        continue;
                    }
                    let expanded = expand_generic_file_mask(ace.mask);
                    if ace_type == ACCESS_DENIED_ACE_TYPE {
                        denied |= expanded;
                    } else {
                        allowed |= expanded & !denied;
                    }
                }
                (allowed & required_mask) == required_mask
            }
        };
        if !p_sd.is_null() {
            unsafe {
                LocalFree(p_sd);
            }
        }
        granted
    }

    fn modify_path_dacl(
        path: &Path,
        sid: Psid,
        access_mask: Dword,
        access_mode: Dword,
        inheritance: Dword,
    ) -> Result<(), String> {
        let mut path_w = to_wide_null(path.as_os_str());
        let mut old_dacl: Pacl = ptr::null_mut();
        let mut p_sd: *mut c_void = ptr::null_mut();
        let rc = unsafe {
            GetNamedSecurityInfoW(
                path_w.as_ptr(),
                SE_FILE_OBJECT,
                DACL_SECURITY_INFORMATION,
                ptr::null_mut(),
                ptr::null_mut(),
                &mut old_dacl,
                ptr::null_mut(),
                &mut p_sd,
            )
        };
        if rc != ERROR_SUCCESS {
            return Err(format!("GetNamedSecurityInfoW failed (err={rc})"));
        }

        let mut ea = ExplicitAccessW {
            grf_access_permissions: access_mask,
            grf_access_mode: access_mode,
            grf_inheritance: inheritance,
            trustee: TrusteeW {
                p_multiple_trustee: ptr::null_mut(),
                multiple_trustee_operation: NO_MULTIPLE_TRUSTEE,
                trustee_form: TRUSTEE_IS_SID,
                trustee_type: TRUSTEE_IS_UNKNOWN,
                ptstr_name: sid as *mut u16,
            },
        };
        let mut new_dacl: Pacl = ptr::null_mut();
        let set_rc = unsafe { SetEntriesInAclW(1, &mut ea, old_dacl, &mut new_dacl) };
        if set_rc != ERROR_SUCCESS {
            if !p_sd.is_null() {
                unsafe {
                    LocalFree(p_sd);
                }
            }
            return Err(format!("SetEntriesInAclW failed (err={set_rc})"));
        }

        let apply_rc = unsafe {
            SetNamedSecurityInfoW(
                path_w.as_mut_ptr(),
                SE_FILE_OBJECT,
                DACL_SECURITY_INFORMATION,
                ptr::null_mut(),
                ptr::null_mut(),
                new_dacl,
                ptr::null_mut(),
            )
        };
        unsafe {
            if !new_dacl.is_null() {
                LocalFree(new_dacl);
            }
            if !p_sd.is_null() {
                LocalFree(p_sd);
            }
        }
        if apply_rc != ERROR_SUCCESS {
            return Err(format!("SetNamedSecurityInfoW failed (err={apply_rc})"));
        }
        Ok(())
    }

    static APPCONTAINER_PROFILE_LOCK: Mutex<()> = Mutex::new(());

    fn get_or_create_appcontainer_sid() -> Result<OwnedSid, String> {
        let _guard = APPCONTAINER_PROFILE_LOCK
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        let name_w = str_to_wide_null(APPCONTAINER_NAME);
        let disp_w = str_to_wide_null(APPCONTAINER_DISPLAY);
        let desc_w = str_to_wide_null(APPCONTAINER_DESC);
        let mut sid: Psid = ptr::null_mut();
        let hr = unsafe {
            CreateAppContainerProfile(
                name_w.as_ptr(),
                disp_w.as_ptr(),
                desc_w.as_ptr(),
                ptr::null_mut(),
                0,
                &mut sid,
            )
        };
        if hr == 0 && !sid.is_null() {
            return Ok(OwnedSid {
                ptr: sid,
                use_local_free: false,
            });
        }
        if hr == HRESULT_ALREADY_EXISTS {
            let hr2 =
                unsafe { DeriveAppContainerSidFromAppContainerName(name_w.as_ptr(), &mut sid) };
            if hr2 == 0 && !sid.is_null() {
                return Ok(OwnedSid {
                    ptr: sid,
                    use_local_free: false,
                });
            }
            return Err(format!(
                "DeriveAppContainerSidFromAppContainerName failed (hr=0x{:08x})",
                hr2 as u32
            ));
        }
        Err(format!(
            "CreateAppContainerProfile failed (hr=0x{:08x})",
            hr as u32
        ))
    }

    fn get_all_app_packages_sid() -> Result<OwnedSid, String> {
        let s_w = str_to_wide_null(ALL_APP_PACKAGES_SID);
        let mut sid: Psid = ptr::null_mut();
        let ok = unsafe { ConvertStringSidToSidW(s_w.as_ptr(), &mut sid) };
        if ok == 0 || sid.is_null() {
            return Err(format!(
                "ConvertStringSidToSidW(S-1-15-2-1) failed (err={})",
                unsafe { GetLastError() }
            ));
        }
        Ok(OwnedSid {
            ptr: sid,
            use_local_free: true,
        })
    }

    /// Opens `exe_path` with `GENERIC_READ` + `FILE_SHARE_READ` ONLY (blocking writes/deletes)
    /// and verifies streaming SHA-256 over that exact handle.
    fn lock_and_verify_executable(exe_path: &Path, expected_sha256: &str) -> Result<OwnedHandle, String> {
        let expected = expected_sha256.trim();
        if expected.len() != 64 || !expected.bytes().all(|b| b.is_ascii_hexdigit()) {
            return Err(format!(
                "Invalid expected_sha256 (must be 64 hex chars): '{}'",
                expected_sha256
            ));
        }

        let path_w = to_wide_null(exe_path.as_os_str());
        let raw = unsafe {
            CreateFileW(
                path_w.as_ptr(),
                GENERIC_READ,
                FILE_SHARE_READ,
                ptr::null_mut(),
                OPEN_EXISTING,
                FILE_ATTRIBUTE_NORMAL,
                0,
            )
        };
        let handle = OwnedHandle::new(raw).ok_or_else(|| {
            format!(
                "Failed to open executable '{}' with read-only share lock (err={})",
                exe_path.display(),
                unsafe { GetLastError() }
            )
        })?;

        let mut hasher = Sha256::new();
        let mut buf = [0u8; 64 * 1024];
        loop {
            let mut bytes_read: Dword = 0;
            let ok = unsafe {
                ReadFile(
                    handle.raw(),
                    buf.as_mut_ptr().cast(),
                    buf.len() as Dword,
                    &mut bytes_read,
                    ptr::null_mut(),
                )
            };
            if ok == 0 {
                return Err(format!(
                    "Failed reading locked executable '{}' for SHA-256 (err={})",
                    exe_path.display(),
                    unsafe { GetLastError() }
                ));
            }
            if bytes_read == 0 {
                break;
            }
            hasher.update(&buf[..bytes_read as usize]);
        }

        let digest = hasher.finalize();
        let mut actual_hex = String::with_capacity(64);
        for b in digest {
            actual_hex.push_str(&format!("{b:02x}"));
        }
        if !actual_hex.eq_ignore_ascii_case(expected) {
            return Err(format!(
                "SHA-256 mismatch for '{}': expected {}, got {}",
                exe_path.display(),
                expected.to_ascii_lowercase(),
                actual_hex
            ));
        }

        Ok(handle)
    }

    fn create_inheritable_pipe() -> Result<(OwnedHandle, OwnedHandle), String> {
        let mut sa = SecurityAttributes {
            n_length: size_of::<SecurityAttributes>() as Dword,
            lp_security_descriptor: ptr::null_mut(),
            b_inherit_handle: 1,
        };
        let mut read_h: Handle = 0;
        let mut write_h: Handle = 0;
        if unsafe { CreatePipe(&mut read_h, &mut write_h, &mut sa, 0) } == 0 {
            return Err(format!("CreatePipe failed (err={})", unsafe { GetLastError() }));
        }
        let read_owned = OwnedHandle::new(read_h)
            .ok_or_else(|| "CreatePipe returned invalid read handle".to_string())?;
        let write_owned = OwnedHandle::new(write_h)
            .ok_or_else(|| "CreatePipe returned invalid write handle".to_string())?;
        if unsafe { SetHandleInformation(read_owned.raw(), HANDLE_FLAG_INHERIT, 0) } == 0 {
            return Err(format!(
                "SetHandleInformation(read non-inherit) failed (err={})",
                unsafe { GetLastError() }
            ));
        }
        if unsafe { SetHandleInformation(write_owned.raw(), HANDLE_FLAG_INHERIT, HANDLE_FLAG_INHERIT) }
            == 0
        {
            return Err(format!(
                "SetHandleInformation(write inherit) failed (err={})",
                unsafe { GetLastError() }
            ));
        }
        Ok((read_owned, write_owned))
    }

    fn open_nul_stdin() -> Result<OwnedHandle, String> {
        let mut sa = SecurityAttributes {
            n_length: size_of::<SecurityAttributes>() as Dword,
            lp_security_descriptor: ptr::null_mut(),
            b_inherit_handle: 1,
        };
        let nul_w = str_to_wide_null("NUL");
        let raw = unsafe {
            CreateFileW(
                nul_w.as_ptr(),
                GENERIC_READ,
                FILE_SHARE_READ | FILE_SHARE_WRITE,
                &mut sa,
                OPEN_EXISTING,
                FILE_ATTRIBUTE_NORMAL,
                0,
            )
        };
        let h = OwnedHandle::new(raw).ok_or_else(|| {
            format!("Failed to open NUL stdin handle (err={})", unsafe { GetLastError() })
        })?;
        if unsafe { SetHandleInformation(h.raw(), HANDLE_FLAG_INHERIT, HANDLE_FLAG_INHERIT) } == 0 {
            return Err(format!(
                "SetHandleInformation(NUL stdin) failed (err={})",
                unsafe { GetLastError() }
            ));
        }
        Ok(h)
    }

    fn quote_win_arg(arg: &str) -> String {
        if !arg.is_empty() && !arg.chars().any(|c| c == ' ' || c == '\t' || c == '"') {
            return arg.to_string();
        }
        let mut out = String::with_capacity(arg.len() + 2);
        out.push('"');
        let mut backslashes = 0usize;
        for ch in arg.chars() {
            if ch == '\\' {
                backslashes += 1;
            } else if ch == '"' {
                for _ in 0..(backslashes * 2 + 1) {
                    out.push('\\');
                }
                out.push('"');
                backslashes = 0;
            } else {
                for _ in 0..backslashes {
                    out.push('\\');
                }
                backslashes = 0;
                out.push(ch);
            }
        }
        for _ in 0..(backslashes * 2) {
            out.push('\\');
        }
        out.push('"');
        out
    }

    fn build_command_line(exe_path: &Path, args: &[String]) -> Vec<u16> {
        let mut cmd = quote_win_arg(&exe_path.to_string_lossy());
        for a in args {
            cmd.push(' ');
            cmd.push_str(&quote_win_arg(a));
        }
        str_to_wide_null(&cmd)
    }

    fn build_environment_block(work_dir: &Path, envs: &[(&str, &str)]) -> Vec<u16> {
        // Minimal sanitized baseline env required by Windows CRT/System32 and AppContainer setup.
        // CreateProcessW requires USERPROFILE/LOCALAPPDATA/APPDATA in custom env blocks for AppContainer.
        const BASELINE_KEYS: &[&str] = &[
            "SystemRoot",
            "WINDIR",
            "SystemDrive",
            "COMSPEC",
            "PATHEXT",
            "OS",
            "NUMBER_OF_PROCESSORS",
            "PROCESSOR_ARCHITECTURE",
            "USERPROFILE",
            "LOCALAPPDATA",
            "APPDATA",
            "ProgramData",
            "ALLUSERSPROFILE",
        ];

        // Case-insensitive key deduplication while preserving canonical key spelling.
        let mut map: BTreeMap<String, (String, String)> = BTreeMap::new();
        for &k in BASELINE_KEYS {
            if let Ok(v) = std::env::var(k) {
                map.insert(k.to_ascii_uppercase(), (k.to_string(), v));
            }
        }
        if let Ok(sysroot) = std::env::var("SystemRoot").or_else(|_| std::env::var("WINDIR")) {
            let safe_path = format!("{sysroot}\\System32;{sysroot}");
            map.insert("PATH".to_string(), ("PATH".to_string(), safe_path));
        }
        let wd = work_dir.to_string_lossy().to_string();
        map.insert("TEMP".to_string(), ("TEMP".to_string(), wd.clone()));
        map.insert("TMP".to_string(), ("TMP".to_string(), wd));

        for &(k, v) in envs {
            if k.is_empty() || k.contains('=') || k.contains('\0') || v.contains('\0') {
                continue;
            }
            map.insert(k.to_ascii_uppercase(), (k.to_string(), v.to_string()));
        }

        let mut block: Vec<u16> = Vec::new();
        for (k, v) in map.values() {
            block.extend(OsStr::new(k).encode_wide());
            block.push(b'=' as u16);
            block.extend(OsStr::new(v).encode_wide());
            block.push(0);
        }
        block.push(0);
        block
    }

    fn create_hardened_job_object() -> Result<OwnedHandle, String> {
        let raw = unsafe { CreateJobObjectW(ptr::null_mut(), ptr::null()) };
        let job = OwnedHandle::new(raw).ok_or_else(|| {
            format!("CreateJobObjectW failed (err={})", unsafe { GetLastError() })
        })?;

        let mut ext: JobObjectExtendedLimitInformation = unsafe { zeroed() };
        ext.basic_limit_information.limit_flags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE
            | JOB_OBJECT_LIMIT_DIE_ON_UNHANDLED_EXCEPTION
            | JOB_OBJECT_LIMIT_ACTIVE_PROCESS;
        ext.basic_limit_information.active_process_limit = 4;

        let ok = unsafe {
            SetInformationJobObject(
                job.raw(),
                JOB_OBJECT_EXTENDED_LIMIT_INFORMATION,
                (&ext as *const JobObjectExtendedLimitInformation).cast(),
                size_of::<JobObjectExtendedLimitInformation>() as Dword,
            )
        };
        if ok == 0 {
            return Err(format!(
                "SetInformationJobObject(ExtendedLimit) failed (err={})",
                unsafe { GetLastError() }
            ));
        }

        let ui = JobObjectBasicUiRestrictions {
            ui_restrictions_class: JOB_OBJECT_UILIMIT_ALL,
        };
        let ok_ui = unsafe {
            SetInformationJobObject(
                job.raw(),
                JOB_OBJECT_BASIC_UI_RESTRICTIONS,
                (&ui as *const JobObjectBasicUiRestrictions).cast(),
                size_of::<JobObjectBasicUiRestrictions>() as Dword,
            )
        };
        if ok_ui == 0 {
            return Err(format!(
                "SetInformationJobObject(BasicUIRestrictions) failed (err={})",
                unsafe { GetLastError() }
            ));
        }

        Ok(job)
    }

    fn drain_pipe_buffered(handle: OwnedHandle, max_bytes: usize) -> Vec<u8> {
        let mut out = Vec::new();
        let mut buf = [0u8; 8192];
        loop {
            let mut n: Dword = 0;
            let ok = unsafe {
                ReadFile(
                    handle.raw(),
                    buf.as_mut_ptr().cast(),
                    buf.len() as Dword,
                    &mut n,
                    ptr::null_mut(),
                )
            };
            if ok == 0 {
                let err = unsafe { GetLastError() };
                if err == ERROR_BROKEN_PIPE {
                    break;
                }
                break;
            }
            if n == 0 {
                break;
            }
            let chunk = &buf[..n as usize];
            if out.len() < max_bytes {
                let take = (max_bytes - out.len()).min(chunk.len());
                out.extend_from_slice(&chunk[..take]);
            }
        }
        out
    }

    fn drain_stdout_lines<F>(
        handle: OwnedHandle,
        max_bytes: usize,
        mut on_stdout_line: F,
    ) -> (Vec<u8>, bool)
    where
        F: FnMut(&str),
    {
        let mut collected = Vec::new();
        let mut truncated = false;
        let mut pending_line = Vec::new();
        let mut buf = [0u8; 8192];

        loop {
            let mut n: Dword = 0;
            let ok = unsafe {
                ReadFile(
                    handle.raw(),
                    buf.as_mut_ptr().cast(),
                    buf.len() as Dword,
                    &mut n,
                    ptr::null_mut(),
                )
            };
            if ok == 0 || n == 0 {
                break;
            }
            let chunk = &buf[..n as usize];
            if collected.len() < max_bytes {
                let remaining = max_bytes - collected.len();
                if chunk.len() > remaining {
                    collected.extend_from_slice(&chunk[..remaining]);
                    truncated = true;
                } else {
                    collected.extend_from_slice(chunk);
                }
            } else {
                truncated = true;
            }

            for &b in chunk {
                if b == b'\n' {
                    if pending_line.last() == Some(&b'\r') {
                        pending_line.pop();
                    }
                    let line = String::from_utf8_lossy(&pending_line);
                    on_stdout_line(&line);
                    pending_line.clear();
                } else if pending_line.len() < 64 * 1024 {
                    pending_line.push(b);
                }
            }
        }

        if !pending_line.is_empty() {
            if pending_line.last() == Some(&b'\r') {
                pending_line.pop();
            }
            let line = String::from_utf8_lossy(&pending_line);
            on_stdout_line(&line);
        }

        (collected, truncated)
    }

    fn norm_key(p: &Path) -> String {
        p.to_string_lossy()
            .trim_end_matches(['\\', '/'])
            .to_ascii_lowercase()
    }

    #[cfg(test)]
    pub(super) struct TestLockGuard(#[allow(dead_code)] OwnedHandle);

    #[cfg(test)]
    pub(super) fn lock_and_verify_for_test(
        exe_path: &Path,
        expected_sha256: &str,
    ) -> Result<TestLockGuard, String> {
        lock_and_verify_executable(exe_path, expected_sha256).map(TestLockGuard)
    }

    pub(super) fn run_sandboxed_process_impl<F>(
        cfg: &SandboxedSpawnConfig<'_>,
        on_stdout_line: F,
    ) -> Result<SandboxedOutput, String>
    where
        F: FnMut(&str),
    {
        run_sandboxed_process_mode(cfg, on_stdout_line, false)
    }

    pub(super) fn run_sandboxed_process_mode<F>(
        cfg: &SandboxedSpawnConfig<'_>,
        on_stdout_line: F,
        force_low_integrity: bool,
    ) -> Result<SandboxedOutput, String>
    where
        F: FnMut(&str),
    {
        if !cfg.work_dir.is_dir() {
            return Err(format!(
                "Sandbox work_dir does not exist or is not a directory: {}",
                cfg.work_dir.display()
            ));
        }

        // 1. Zero-TOCTOU binary lock + streaming SHA-256 verification.
        // Held open until AFTER CreateProcessW succeeds.
        let _exe_lock = lock_and_verify_executable(cfg.exe_path, cfg.expected_sha256)?;

        // 2. Deterministic zero-capability AppContainer SID.
        let app_sid = get_or_create_appcontainer_sid()?;
        let all_app_sid = get_all_app_packages_sid()?;

        // 3. Scoped temporary DACLs with RAII revocation on drop.
        // If an Admin-owned read-only game directory (e.g. C:\YostarGames\...) lacks
        // ALL APPLICATION PACKAGES and denies SetNamedSecurityInfoW (err=5), fall back
        // seamlessly to a Windows Low-Integrity Token (S-1-16-4096) + Hardened Job Object
        // with Low-Integrity SACL strictly on Hub-owned `rw_paths` (zero writes outside staging).
        let mut acl_guard = if force_low_integrity { None } else { Some(AclGuard::new(app_sid.raw())) };
        let mut use_low_integrity = force_low_integrity;
        if let Some(guard) = acl_guard.as_mut() {
            let mut seen_rw: Vec<String> = Vec::new();
            for p in cfg.rw_paths {
                let key = norm_key(p);
                if !seen_rw.contains(&key) {
                    guard.grant(
                        p,
                        all_app_sid.raw(),
                        FILE_RWXD,
                        SUB_CONTAINERS_AND_OBJECTS_INHERIT,
                    )?;
                    seen_rw.push(key);
                }
            }
            let mut seen_ro: Vec<String> = seen_rw.clone();
            for p in cfg.ro_paths {
                let key = norm_key(p);
                if !seen_ro.contains(&key) {
                    if let Err(e) = guard.grant(
                        p,
                        all_app_sid.raw(),
                        FILE_RX,
                        SUB_CONTAINERS_AND_OBJECTS_INHERIT,
                    ) {
                        if e.contains("(err=5)") {
                            use_low_integrity = true;
                            break;
                        }
                        return Err(e);
                    }
                    seen_ro.push(key);
                }
            }
            if !use_low_integrity {
                if let Some(parent) = cfg.exe_path.parent() {
                    let key = norm_key(parent);
                    if !seen_ro.contains(&key) {
                        if let Err(e) = guard.grant(
                            parent,
                            all_app_sid.raw(),
                            FILE_RX,
                            SUB_CONTAINERS_AND_OBJECTS_INHERIT,
                        ) {
                            if e.contains("(err=5)") {
                                use_low_integrity = true;
                            } else {
                                return Err(e);
                            }
                        }
                        seen_ro.push(key);
                    }
                }
            }
            // Ensure work_dir itself can be entered as CWD without exposing siblings/children if unlisted.
            if !use_low_integrity {
                let wd_key = norm_key(cfg.work_dir);
                if !seen_ro.contains(&wd_key) {
                    if let Err(e) = guard.grant(
                        cfg.work_dir,
                        all_app_sid.raw(),
                        FILE_RX,
                        NO_INHERITANCE,
                    ) {
                        if e.contains("(err=5)") {
                            use_low_integrity = true;
                        } else {
                            return Err(e);
                        }
                    }
                }
            }
        }

        let mut _low_label_guard: Option<LowIntegrityLabelGuard> = None;
        let low_token = if use_low_integrity {
            // Revoke any partial AppContainer ACEs before switching to Low-Integrity mode.
            drop(acl_guard.take());
            let mut lg = LowIntegrityLabelGuard::new();
            let mut labeled_rw: Vec<String> = Vec::new();
            for p in cfg.rw_paths {
                let key = norm_key(p);
                if !labeled_rw.contains(&key) {
                    lg.label_low(p)?;
                    labeled_rw.push(key);
                }
            }
            _low_label_guard = Some(lg);
            Some(create_low_integrity_primary_token()?)
        } else {
            None
        };

        // 4. Pipes, NUL stdin, ProcThreadAttributeList, suspended CreateProcessW/AsUserW, hardened Job.
        let (stdout_read, stdout_write) = create_inheritable_pipe()?;
        let (stderr_read, stderr_write) = create_inheritable_pipe()?;
        let stdin_handle = open_nul_stdin()?;

        let mut sec_caps = SecurityCapabilities {
            app_container_sid: app_sid.raw(),
            capabilities: ptr::null_mut(),
            capability_count: 0,
            reserved: 0,
        };
        let mut handle_list: [Handle; 3] = [
            stdin_handle.raw(),
            stdout_write.raw(),
            stderr_write.raw(),
        ];

        let mut attr_list = ProcThreadAttrList::new(if use_low_integrity { 1 } else { 2 })?;
        if !use_low_integrity {
            attr_list.update(
                PROC_THREAD_ATTRIBUTE_SECURITY_CAPABILITIES,
                (&mut sec_caps as *mut SecurityCapabilities).cast(),
                size_of::<SecurityCapabilities>(),
            )?;
        }
        attr_list.update(
            PROC_THREAD_ATTRIBUTE_HANDLE_LIST,
            handle_list.as_mut_ptr().cast(),
            size_of_val(&handle_list),
        )?;

        let mut si_ex: StartupInfoExW = unsafe { zeroed() };
        si_ex.startup_info.cb = size_of::<StartupInfoExW>() as Dword;
        si_ex.startup_info.dw_flags = STARTF_USESTDHANDLES;
        si_ex.startup_info.h_std_input = stdin_handle.raw();
        si_ex.startup_info.h_std_output = stdout_write.raw();
        si_ex.startup_info.h_std_error = stderr_write.raw();
        si_ex.lp_attribute_list = attr_list.ptr;

        let exe_w = to_wide_null(cfg.exe_path.as_os_str());
        let mut cmd_w = build_command_line(cfg.exe_path, cfg.args);
        let work_dir_w = to_wide_null(cfg.work_dir.as_os_str());
        let mut env_block = build_environment_block(cfg.work_dir, cfg.envs);

        let mut pi: ProcessInformation = unsafe { zeroed() };
        let flags = CREATE_SUSPENDED
            | CREATE_NO_WINDOW
            | EXTENDED_STARTUPINFO_PRESENT
            | CREATE_UNICODE_ENVIRONMENT;
        let created = if let Some(ref tok) = low_token {
            unsafe {
                CreateProcessAsUserW(
                    tok.raw(),
                    exe_w.as_ptr(),
                    cmd_w.as_mut_ptr(),
                    ptr::null_mut(),
                    ptr::null_mut(),
                    1,
                    flags,
                    env_block.as_mut_ptr().cast(),
                    work_dir_w.as_ptr(),
                    &mut si_ex.startup_info,
                    &mut pi,
                )
            }
        } else {
            unsafe {
                CreateProcessW(
                    exe_w.as_ptr(),
                    cmd_w.as_mut_ptr(),
                    ptr::null_mut(),
                    ptr::null_mut(),
                    1,
                    flags,
                    env_block.as_mut_ptr().cast(),
                    work_dir_w.as_ptr(),
                    &mut si_ex.startup_info,
                    &mut pi,
                )
            }
        };
        if created == 0 {
            let mode = if use_low_integrity { "LowIntegrity" } else { "AppContainer" };
            return Err(format!(
                "CreateProcess({mode}) failed for '{}' (err={})",
                cfg.exe_path.display(),
                unsafe { GetLastError() }
            ));
        }

        // Close parent copies of child stdio handles immediately so pipes reach EOF on exit.
        drop(stdin_handle);
        drop(stdout_write);
        drop(stderr_write);

        let proc_handle = OwnedHandle::new(pi.h_process)
            .ok_or_else(|| "CreateProcessW returned null process handle".to_string())?;
        let thread_handle = OwnedHandle::new(pi.h_thread)
            .ok_or_else(|| "CreateProcessW returned null thread handle".to_string())?;

        // Attach pre-resume hardened Job Object; terminate immediately on any failure.
        let job = match create_hardened_job_object() {
            Ok(j) => j,
            Err(e) => {
                unsafe {
                    TerminateProcess(proc_handle.raw(), 1);
                }
                return Err(e);
            }
        };
        if unsafe { AssignProcessToJobObject(job.raw(), proc_handle.raw()) } == 0 {
            let err = unsafe { GetLastError() };
            unsafe {
                TerminateProcess(proc_handle.raw(), 1);
            }
            return Err(format!("AssignProcessToJobObject failed (err={err})"));
        }

        if unsafe { ResumeThread(thread_handle.raw()) } == u32::MAX {
            let err = unsafe { GetLastError() };
            unsafe {
                TerminateProcess(proc_handle.raw(), 1);
            }
            return Err(format!("ResumeThread failed (err={err})"));
        }

        // Drain stderr concurrently so the child can never deadlock on a full pipe buffer.
        let max_stderr = cfg.max_stderr_bytes;
        let stderr_raw = stderr_read.into_raw();
        let stderr_thread = std::thread::spawn(move || {
            let h = OwnedHandle(stderr_raw);
            drain_pipe_buffered(h, max_stderr)
        });

        let (stdout_bytes, stdout_truncated) =
            drain_stdout_lines(stdout_read, cfg.max_stdout_bytes, on_stdout_line);
        let stderr_bytes = stderr_thread.join().unwrap_or_default();

        unsafe {
            WaitForSingleObject(proc_handle.raw(), INFINITE);
        }
        let mut exit_code: Dword = 1;
        unsafe {
            GetExitCodeProcess(proc_handle.raw(), &mut exit_code);
        }

        // Explicitly drop job first to reap any surviving descendants, then revoke temp ACLs.
        drop(job);
        drop(thread_handle);
        drop(proc_handle);
        drop(_exe_lock);
        drop(acl_guard);

        Ok(SandboxedOutput {
            status_code: exit_code as i32,
            stdout: String::from_utf8_lossy(&stdout_bytes).into_owned(),
            stderr: String::from_utf8_lossy(&stderr_bytes).into_owned(),
            stdout_truncated,
        })
    }
}

#[cfg(all(test, windows))]
pub(crate) fn test_lock_and_verify(
    exe_path: &Path,
    expected_sha256: &str,
) -> Result<TestLockGuardHandle, String> {
    win_impl::lock_and_verify_for_test(exe_path, expected_sha256).map(TestLockGuardHandle)
}

#[cfg(all(test, windows))]
pub(crate) struct TestLockGuardHandle(#[allow(dead_code)] win_impl::TestLockGuard);

#[cfg(all(test, windows))]
mod tests {
    use super::*;
    use sha2::{Digest, Sha256};
    use std::fs;
    use std::io::Read;
    use std::net::TcpListener;
    use std::sync::atomic::{AtomicU64, Ordering};
    use std::time::{Duration, SystemTime, UNIX_EPOCH};

    static NEXT_ID: AtomicU64 = AtomicU64::new(1);

    fn temp_test_dir(tag: &str) -> PathBuf {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos();
        let seq = NEXT_ID.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!("imugi_sandbox_test_{tag}_{nanos}_{seq}"));
        fs::create_dir_all(&dir).expect("create temp test dir");
        dir
    }

    fn sha256_file_hex(path: &Path) -> String {
        let mut f = fs::File::open(path).expect("open file for sha256");
        let mut hasher = Sha256::new();
        let mut buf = [0u8; 64 * 1024];
        loop {
            let n = f.read(&mut buf).expect("read file");
            if n == 0 {
                break;
            }
            hasher.update(&buf[..n]);
        }
        let mut s = String::with_capacity(64);
        for b in hasher.finalize() {
            s.push_str(&format!("{b:02x}"));
        }
        s
    }

    fn system32(name: &str) -> PathBuf {
        let root = std::env::var("SystemRoot")
            .or_else(|_| std::env::var("WINDIR"))
            .unwrap_or_else(|_| r"C:\Windows".to_string());
        PathBuf::from(root).join("System32").join(name)
    }

    #[test]
    fn appcontainer_allows_ro_read_and_rw_write() {
        let base = temp_test_dir("ro_rw_ok");
        let ro_dir = base.join("ro");
        let rw_dir = base.join("rw");
        fs::create_dir_all(&ro_dir).unwrap();
        fs::create_dir_all(&rw_dir).unwrap();

        let src_file = ro_dir.join("input.txt");
        let dst_file = rw_dir.join("output.txt");
        fs::write(&src_file, "HELLO_APPCONTAINER").unwrap();

        let cmd_exe = system32("cmd.exe");
        let sha = sha256_file_hex(&cmd_exe);
        let src_str = src_file.to_string_lossy().to_string();
        let dst_str = dst_file.to_string_lossy().to_string();
        let args = vec![
            "/C".to_string(),
            "type %IMUGI_SRC% > %IMUGI_DST% && type %IMUGI_DST% && echo %IMUGI_TEST_ENV%".to_string(),
        ];
        let mut streamed_lines = Vec::new();

        let cfg = SandboxedSpawnConfig {
            exe_path: &cmd_exe,
            expected_sha256: &sha,
            args: &args,
            work_dir: &rw_dir,
            envs: &[
                ("IMUGI_TEST_ENV", "SANDBOX_OK"),
                ("IMUGI_SRC", &src_str),
                ("IMUGI_DST", &dst_str),
            ],
            ro_paths: std::slice::from_ref(&ro_dir),
            rw_paths: std::slice::from_ref(&rw_dir),
            max_stdout_bytes: 64 * 1024,
            max_stderr_bytes: 64 * 1024,
        };

        let out = run_sandboxed_process(&cfg, |line| streamed_lines.push(line.to_string()))
            .expect("sandboxed cmd.exe should succeed");

        assert_eq!(out.status_code, 0, "stderr={}", out.stderr);
        assert!(out.stdout.contains("HELLO_APPCONTAINER"), "stdout={}", out.stdout);
        assert!(out.stdout.contains("SANDBOX_OK"), "stdout={}", out.stdout);
        assert!(streamed_lines.iter().any(|l| l.contains("HELLO_APPCONTAINER")));
        assert_eq!(
            fs::read_to_string(&dst_file).unwrap().trim(),
            "HELLO_APPCONTAINER"
        );

        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn appcontainer_blocks_write_to_ro_path() {
        let base = temp_test_dir("ro_write_deny");
        let ro_dir = base.join("ro");
        let rw_dir = base.join("rw");
        fs::create_dir_all(&ro_dir).unwrap();
        fs::create_dir_all(&rw_dir).unwrap();

        let target = ro_dir.join("tamper.txt");
        let target_str = target.to_string_lossy().to_string();
        let cmd_exe = system32("cmd.exe");
        let sha = sha256_file_hex(&cmd_exe);
        let args = vec!["/C".to_string(), "echo PWNED > %IMUGI_TARGET%".to_string()];

        let cfg = SandboxedSpawnConfig {
            exe_path: &cmd_exe,
            expected_sha256: &sha,
            args: &args,
            work_dir: &rw_dir,
            envs: &[("IMUGI_TARGET", &target_str)],
            ro_paths: std::slice::from_ref(&ro_dir),
            rw_paths: std::slice::from_ref(&rw_dir),
            max_stdout_bytes: 64 * 1024,
            max_stderr_bytes: 64 * 1024,
        };

        let out = run_sandboxed_process_buffered(&cfg).expect("process invocation should complete");
        assert_ne!(out.status_code, 0, "write to ro_path must fail");
        assert!(
            out.stderr.to_ascii_lowercase().contains("access is denied"),
            "expected Access is denied, got stderr={}",
            out.stderr
        );
        assert!(!target.exists(), "file in ro_path must not be created");

        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn appcontainer_blocks_reading_outside_canary() {
        let base = temp_test_dir("canary_deny");
        let secret_dir = base.join("secret");
        let rw_dir = base.join("rw");
        fs::create_dir_all(&secret_dir).unwrap();
        fs::create_dir_all(&rw_dir).unwrap();

        let canary = secret_dir.join("canary.txt");
        fs::write(&canary, "TOP_SECRET_CANARY_VALUE").unwrap();
        let canary_str = canary.to_string_lossy().to_string();

        let cmd_exe = system32("cmd.exe");
        let sha = sha256_file_hex(&cmd_exe);
        let args = vec!["/C".to_string(), "type %IMUGI_CANARY%".to_string()];

        let cfg = SandboxedSpawnConfig {
            exe_path: &cmd_exe,
            expected_sha256: &sha,
            args: &args,
            work_dir: &rw_dir,
            envs: &[("IMUGI_CANARY", &canary_str)],
            ro_paths: &[],
            rw_paths: std::slice::from_ref(&rw_dir),
            max_stdout_bytes: 64 * 1024,
            max_stderr_bytes: 64 * 1024,
        };

        let out = run_sandboxed_process_buffered(&cfg).expect("process invocation should complete");
        assert_ne!(out.status_code, 0, "canary read must fail");
        assert!(
            out.stderr.to_ascii_lowercase().contains("access is denied"),
            "expected Access is denied, got stderr={}",
            out.stderr
        );
        assert!(
            !out.stdout.contains("TOP_SECRET_CANARY_VALUE"),
            "canary content must not leak into stdout"
        );

        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn appcontainer_blocks_outbound_tcp_under_zero_capabilities() {
        let base = temp_test_dir("net_deny");
        let rw_dir = base.join("rw");
        fs::create_dir_all(&rw_dir).unwrap();

        let listener = TcpListener::bind("127.0.0.1:0").expect("bind loopback listener");
        let addr = listener.local_addr().unwrap();
        listener.set_nonblocking(true).unwrap();

        let curl_exe = system32("curl.exe");
        assert!(curl_exe.is_file(), "System32\\curl.exe must exist on Windows");
        let sha = sha256_file_hex(&curl_exe);
        let args = vec![
            "-sS".to_string(),
            "--connect-timeout".to_string(),
            "2".to_string(),
            format!("http://{addr}/"),
        ];

        let cfg = SandboxedSpawnConfig {
            exe_path: &curl_exe,
            expected_sha256: &sha,
            args: &args,
            work_dir: &rw_dir,
            envs: &[],
            ro_paths: &[],
            rw_paths: std::slice::from_ref(&rw_dir),
            max_stdout_bytes: 64 * 1024,
            max_stderr_bytes: 64 * 1024,
        };

        let out = run_sandboxed_process_buffered(&cfg).expect("curl invocation should complete");
        assert_ne!(
            out.status_code, 0,
            "outbound TCP connect must fail in zero-capability AppContainer (stdout={}, stderr={})",
            out.stdout, out.stderr
        );
        assert!(
            listener.accept().is_err(),
            "loopback listener must not receive any connection from AppContainer"
        );

        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn zero_toctou_rejects_mismatched_sha256_and_blocks_concurrent_write() {
        let base = temp_test_dir("toctou");
        let rw_dir = base.join("rw");
        fs::create_dir_all(&rw_dir).unwrap();

        let cmd_exe = system32("cmd.exe");
        let bad_sha = "0".repeat(64);
        let args = vec!["/C".to_string(), "echo SHOULD_NOT_RUN".to_string()];

        let cfg = SandboxedSpawnConfig {
            exe_path: &cmd_exe,
            expected_sha256: &bad_sha,
            args: &args,
            work_dir: &rw_dir,
            envs: &[],
            ro_paths: &[],
            rw_paths: std::slice::from_ref(&rw_dir),
            max_stdout_bytes: 64 * 1024,
            max_stderr_bytes: 64 * 1024,
        };

        let err = run_sandboxed_process_buffered(&cfg)
            .expect_err("mismatched SHA-256 must fail closed");
        assert!(err.contains("SHA-256 mismatch"), "unexpected err: {err}");

        // Verify the FILE_SHARE_READ-only lock blocks concurrent writers while held.
        let dummy = base.join("dummy.bin");
        fs::write(&dummy, b"immutable_payload").unwrap();
        let dummy_sha = sha256_file_hex(&dummy);
        let lock_handle = {
            // Exercise internal lock helper via a copied exe or direct check:
            // Open with OpenOptions::write while lock is held.
            let h = super::win_impl::lock_and_verify_for_test(&dummy, &dummy_sha)
                .expect("lock_and_verify should succeed");
            let write_attempt = fs::OpenOptions::new().write(true).open(&dummy);
            assert!(
                write_attempt.is_err(),
                "concurrent write must be blocked by FILE_SHARE_READ-only lock"
            );
            h
        };
        drop(lock_handle);
        // After lock is released, write succeeds again.
        assert!(fs::OpenOptions::new().write(true).open(&dummy).is_ok());

        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn job_object_reaps_detached_grandchild_on_close() {
        let base = temp_test_dir("job_reap");
        let rw_dir = base.join("rw");
        fs::create_dir_all(&rw_dir).unwrap();

        let marker = rw_dir.join("grandchild_survived.txt");
        let child_bat = rw_dir.join("grandchild.cmd");
        // Offline delay via waitfor (~3s), then write marker. If not killed by KILL_ON_JOB_CLOSE,
        // this batch file would create `marker`.
        fs::write(
            &child_bat,
            format!(
                "@echo off\r\nwaitfor /T 3 ImugiNoSuchSignal >NUL 2>&1\r\necho ALIVE > \"{}\"\r\n",
                marker.display()
            ),
        )
        .unwrap();

        let bat_str = child_bat.to_string_lossy().to_string();
        let cmd_exe = system32("cmd.exe");
        let sha = sha256_file_hex(&cmd_exe);

        // Spawn detached grandchild with stdio redirected to NUL so parent exits immediately.
        let args = vec![
            "/C".to_string(),
            "start /B cmd.exe /C %IMUGI_BAT% >NUL 2>&1".to_string(),
        ];

        let cfg = SandboxedSpawnConfig {
            exe_path: &cmd_exe,
            expected_sha256: &sha,
            args: &args,
            work_dir: &rw_dir,
            envs: &[("IMUGI_BAT", &bat_str)],
            ro_paths: &[],
            rw_paths: std::slice::from_ref(&rw_dir),
            max_stdout_bytes: 64 * 1024,
            max_stderr_bytes: 64 * 1024,
        };

        let started = std::time::Instant::now();
        let out = run_sandboxed_process_buffered(&cfg).expect("parent cmd should finish");
        assert_eq!(out.status_code, 0, "stderr={}", out.stderr);
        assert!(
            started.elapsed() < Duration::from_secs(2),
            "parent should exit quickly without waiting for grandchild"
        );

        std::thread::sleep(Duration::from_millis(3500));
        assert!(
            !marker.exists(),
            "grandchild process must be terminated by KILL_ON_JOB_CLOSE"
        );

        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn low_integrity_fallback_handles_admin_owned_ro_dir_and_blocks_medium_writes() {
        let base = temp_test_dir("low_int_fallback");
        let rw_dir = base.join("rw");
        let medium_dir = base.join("medium_ro");
        fs::create_dir_all(&rw_dir).unwrap();
        fs::create_dir_all(&medium_dir).unwrap();
        fs::write(medium_dir.join("game_data.txt"), b"HELLO_GAME").unwrap();
        let blocked_out = medium_dir.join("should_not_exist.txt");
        let allowed_out = rw_dir.join("allowed.txt");

        let ro_file_s = medium_dir.join("game_data.txt").to_string_lossy().to_string();
        let allowed_s = allowed_out.to_string_lossy().to_string();
        let blocked_s = blocked_out.to_string_lossy().to_string();
        let cmd_exe = system32("cmd.exe");
        let sha = sha256_file_hex(&cmd_exe);
        let args = vec![
            "/C".to_string(),
            "type %IMUGI_RO% & echo. & echo OK>%IMUGI_RW% & (echo NO>%IMUGI_MED% 2>NUL && echo WROTE_MED || echo BLOCKED_MED)".to_string(),
        ];
        let cfg = SandboxedSpawnConfig {
            exe_path: &cmd_exe,
            expected_sha256: &sha,
            args: &args,
            work_dir: &rw_dir,
            envs: &[
                ("IMUGI_RO", &ro_file_s),
                ("IMUGI_RW", &allowed_s),
                ("IMUGI_MED", &blocked_s),
            ],
            ro_paths: std::slice::from_ref(&medium_dir),
            rw_paths: std::slice::from_ref(&rw_dir),
            max_stdout_bytes: 64 * 1024,
            max_stderr_bytes: 64 * 1024,
        };
        let out = win_impl::run_sandboxed_process_mode(&cfg, |_| {}, true)
            .expect("Low-Integrity fallback must execute cleanly");
        assert!(out.stdout.contains("HELLO_GAME"), "Low-Integrity process must read RO game dir: {}", out.stdout);
        assert!(out.stdout.contains("BLOCKED_MED"), "Medium write must be blocked under Low Integrity: stdout={} stderr={}", out.stdout, out.stderr);
        assert!(allowed_out.is_file(), "Write to Low-Integrity rw_dir must succeed");
        assert!(!blocked_out.exists(), "Medium-Integrity file must NOT be created");
        let _ = fs::remove_dir_all(&base);
    }
}
