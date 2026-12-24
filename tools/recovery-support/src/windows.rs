//! Create with a protected, single-user DACL and recheck the open handle on every use.
#![allow(unsafe_code)]
use crate::Result;
use std::{
    ffi::{CStr, CString, c_void},
    fs::File,
    io,
    mem::size_of,
    os::windows::{
        ffi::OsStrExt,
        io::{AsRawHandle, FromRawHandle, OwnedHandle},
    },
    path::Path,
    ptr::null_mut,
};
use windows_sys::Win32::{
    Foundation::{GENERIC_READ, GENERIC_WRITE, INVALID_HANDLE_VALUE, LocalFree},
    Security::{
        Authorization::{
            ConvertSecurityDescriptorToStringSecurityDescriptorA, ConvertSidToStringSidA,
            ConvertStringSecurityDescriptorToSecurityDescriptorA, GetSecurityInfo, SDDL_REVISION_1,
            SE_FILE_OBJECT,
        },
        DACL_SECURITY_INFORMATION, GetTokenInformation, OWNER_SECURITY_INFORMATION,
        SECURITY_ATTRIBUTES, TOKEN_QUERY, TOKEN_USER, TokenUser,
    },
    Storage::FileSystem::{CREATE_NEW, CreateFileW, FILE_FLAG_OPEN_REPARSE_POINT, OPEN_EXISTING},
    System::Threading::{GetCurrentProcess, OpenProcessToken},
};

struct Local(*mut c_void);
impl Drop for Local {
    fn drop(&mut self) {
        // SAFETY: Each instance owns one LocalAlloc result from the security APIs.
        unsafe {
            LocalFree(self.0);
        }
    }
}

fn user_descriptor() -> Result<Local> {
    let mut token = null_mut();
    // SAFETY: The process pseudo-handle is valid; transfer the returned token once.
    let token = unsafe {
        if OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token) == 0 {
            return Err(io::Error::last_os_error().into());
        }
        OwnedHandle::from_raw_handle(token)
    };
    // Aligned space for TOKEN_USER plus its variable-length SID (maximum 68 bytes).
    let mut buf = [0usize; 32];
    let mut length = 0;
    let mut sid = null_mut();
    // SAFETY: The token and aligned buffer live through SID conversion. The SID
    // pointer is read only on success, and Windows returns a terminated ASCII SID.
    let text = unsafe {
        if GetTokenInformation(
            token.as_raw_handle(),
            TokenUser,
            buf.as_mut_ptr().cast(),
            u32::try_from(size_of_val(&buf))?,
            &mut length,
        ) == 0
            || ConvertSidToStringSidA((*buf.as_ptr().cast::<TOKEN_USER>()).User.Sid, &mut sid) == 0
        {
            return Err(io::Error::last_os_error().into());
        }
        let _owned = Local(sid.cast());
        CStr::from_ptr(sid.cast()).to_str()?.to_owned()
    };
    let sddl = CString::new(format!("O:{text}D:P(A;;FA;;;{text})"))?;
    let mut descriptor = null_mut();
    // SAFETY: NUL-terminated SDDL and writable output pointer; ownership passes to Local.
    if unsafe {
        ConvertStringSecurityDescriptorToSecurityDescriptorA(
            sddl.as_ptr().cast(),
            SDDL_REVISION_1,
            &mut descriptor,
            null_mut(),
        )
    } == 0
    {
        return Err(io::Error::last_os_error().into());
    }
    Ok(Local(descriptor))
}

const INFO: u32 = OWNER_SECURITY_INFORMATION | DACL_SECURITY_INFORMATION;
fn describe(descriptor: &Local) -> Result<Vec<u8>> {
    let mut text = null_mut();
    // SAFETY: Both descriptor sources are Win32 security APIs. Copy the returned
    // terminated string before releasing the allocation.
    unsafe {
        if ConvertSecurityDescriptorToStringSecurityDescriptorA(
            descriptor.0,
            SDDL_REVISION_1,
            INFO,
            &mut text,
            null_mut(),
        ) == 0
        {
            return Err(io::Error::last_os_error().into());
        }
        let _owned = Local(text.cast());
        Ok(CStr::from_ptr(text.cast()).to_bytes().to_vec())
    }
}

pub fn open(path: &Path, generate: bool) -> Result<File> {
    let mut name: Vec<_> = path.as_os_str().encode_wide().collect();
    if name.contains(&0) {
        return Err("Invalid key path".into());
    }
    name.push(0);
    let expected = user_descriptor()?;
    let attributes = SECURITY_ATTRIBUTES {
        nLength: size_of::<SECURITY_ATTRIBUTES>().try_into()?,
        lpSecurityDescriptor: expected.0,
        bInheritHandle: 0,
    };
    let (access, mode) = if generate {
        (GENERIC_READ | GENERIC_WRITE, CREATE_NEW)
    } else {
        (GENERIC_READ, OPEN_EXISTING)
    };
    // SAFETY: The terminated name, descriptor and attributes outlive CreateFileW.
    // File takes sole ownership of the successful, non-shared handle.
    let file = unsafe {
        let handle = CreateFileW(
            name.as_ptr(),
            access,
            0,
            &attributes,
            mode,
            FILE_FLAG_OPEN_REPARSE_POINT,
            null_mut(),
        );
        if handle == INVALID_HANDLE_VALUE {
            return Err(io::Error::last_os_error().into());
        }
        File::from_raw_handle(handle)
    };
    let mut actual = null_mut();
    // SAFETY: Query the same live handle used for I/O. Only the descriptor output
    // is requested; it owns all of the returned security information.
    let status = unsafe {
        GetSecurityInfo(
            file.as_raw_handle(),
            SE_FILE_OBJECT,
            INFO,
            null_mut(),
            null_mut(),
            null_mut(),
            null_mut(),
            &mut actual,
        )
    };
    if status != 0 {
        return Err(io::Error::from_raw_os_error(i32::from_ne_bytes(status.to_ne_bytes())).into());
    }
    let actual = Local(actual);
    if !file.metadata()?.is_file() || describe(&actual)? != describe(&expected)? {
        return Err("Key must be an owner-only regular file".into());
    }
    Ok(file)
}
