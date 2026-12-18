use std::fs::File;
use std::io;
use std::mem::{size_of, size_of_val};
use std::os::windows::ffi::OsStrExt;
use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
use std::path::Path;
use std::ptr::{from_mut, null_mut};

use windows_sys::Win32::{
    Foundation::{GENERIC_WRITE, INVALID_HANDLE_VALUE},
    Security::{
        ACCESS_ALLOWED_ACE, ACL, ACL_REVISION, AddAccessAllowedAce, GetTokenInformation, InitializeAcl, InitializeSecurityDescriptor, SE_DACL_PROTECTED, SECURITY_ATTRIBUTES, SECURITY_DESCRIPTOR, SECURITY_MAX_SID_SIZE,
        SetSecurityDescriptorControl, SetSecurityDescriptorDacl, SetSecurityDescriptorOwner, TOKEN_QUERY, TOKEN_USER, TokenUser,
    },
    Storage::FileSystem::{CREATE_NEW, CreateFileW, DELETE, FILE_ATTRIBUTE_NORMAL, FILE_GENERIC_READ, FILE_GENERIC_WRITE, GetVolumeInformationByHandleW, MOVEFILE_REPLACE_EXISTING, MOVEFILE_WRITE_THROUGH, MoveFileExW},
    System::{
        SystemServices::{FILE_PERSISTENT_ACLS, SECURITY_DESCRIPTOR_REVISION},
        Threading::{GetCurrentProcess, OpenProcessToken},
    },
};

use crate::KeystoreError;

#[repr(C)]
#[derive(Default)]
struct UserBuffer {
    user: TOKEN_USER,
    sid: [u32; SECURITY_MAX_SID_SIZE as usize / 4],
}

fn wide_path(path: &Path) -> io::Result<Vec<u16>> {
    let mut name: Vec<_> = path.as_os_str().encode_wide().collect();
    if name.contains(&0) {
        return Err(io::ErrorKind::InvalidInput.into());
    }
    name.push(0);
    Ok(name)
}

pub(in crate::storage) fn create_secret_file(path: &Path) -> Result<File, KeystoreError> {
    let name = wide_path(path)?;
    let mut token = null_mut();
    let mut user = UserBuffer::default();
    let mut length = 0;
    let mut acl = [0u32; (size_of::<ACL>() + size_of::<ACCESS_ALLOWED_ACE>() + SECURITY_MAX_SID_SIZE as usize) / 4];
    let dacl = acl.as_mut_ptr().cast();
    let mut descriptor = SECURITY_DESCRIPTOR::default();
    let security = from_mut(&mut descriptor).cast();
    let attributes = SECURITY_ATTRIBUTES {
        nLength: size_of::<SECURITY_ATTRIBUTES>() as u32,
        lpSecurityDescriptor: security,
        bInheritHandle: 0,
    };
    unsafe {
        if OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token) == 0 {
            return Err(io::Error::last_os_error().into());
        }
        let token = OwnedHandle::from_raw_handle(token);
        if GetTokenInformation(token.as_raw_handle(), TokenUser, from_mut(&mut user).cast(), size_of::<UserBuffer>() as u32, &mut length) == 0
            || InitializeAcl(dacl, size_of_val(&acl) as u32, ACL_REVISION) == 0
            || AddAccessAllowedAce(dacl, ACL_REVISION, FILE_GENERIC_READ | FILE_GENERIC_WRITE | DELETE, user.user.User.Sid) == 0
            || InitializeSecurityDescriptor(security, SECURITY_DESCRIPTOR_REVISION) == 0
            || SetSecurityDescriptorOwner(security, user.user.User.Sid, 0) == 0
            || SetSecurityDescriptorDacl(security, 1, dacl, 0) == 0
            || SetSecurityDescriptorControl(security, SE_DACL_PROTECTED, SE_DACL_PROTECTED) == 0
        {
            return Err(io::Error::last_os_error().into());
        }
        let handle = CreateFileW(name.as_ptr(), GENERIC_WRITE, 0, &attributes, CREATE_NEW, FILE_ATTRIBUTE_NORMAL, null_mut());
        if handle == INVALID_HANDLE_VALUE {
            return Err(io::Error::last_os_error().into());
        }
        Ok(File::from_raw_handle(handle))
    }
}

pub(in crate::storage) fn prepare_secret_file(file: &File) -> Result<(), KeystoreError> {
    let mut flags = 0;
    if unsafe { GetVolumeInformationByHandleW(file.as_raw_handle(), null_mut(), 0, null_mut(), null_mut(), &mut flags, null_mut(), 0) } == 0 {
        return Err(io::Error::last_os_error().into());
    }
    if flags & FILE_PERSISTENT_ACLS == 0 {
        return Err(KeystoreError::unsupported("owner-only secret files on this volume"));
    }
    Ok(())
}

pub(in crate::storage) fn publish_secret_file(temp: &Path, path: &Path) -> Result<(), KeystoreError> {
    let temp = wide_path(temp)?;
    let path = wide_path(path)?;
    if unsafe { MoveFileExW(temp.as_ptr(), path.as_ptr(), MOVEFILE_REPLACE_EXISTING | MOVEFILE_WRITE_THROUGH) } == 0 {
        return Err(io::Error::last_os_error().into());
    }
    Ok(())
}

#[test]
fn test_published_secret_grants_only_owner_access() {
    use crate::FileKeystore;
    use windows_sys::Win32::Security::{DACL_SECURITY_INFORMATION, EqualSid, GetAce, GetFileSecurityW, GetSecurityDescriptorControl, GetSecurityDescriptorDacl, GetSecurityDescriptorOwner, OWNER_SECURITY_INFORMATION};

    let (dir, _) = FileKeystore::mock();
    let temp = dir.path().join("temporary");
    let path = dir.path().join("published");
    let file = create_secret_file(&temp).unwrap();
    prepare_secret_file(&file).unwrap();
    drop(file);
    publish_secret_file(&temp, &path).unwrap();
    let name = wide_path(&path).unwrap();
    let mut buffer = [0u64; 128];
    let descriptor = buffer.as_mut_ptr().cast();
    let mut length = 0;
    let mut control = 0;
    let mut owner = null_mut();
    let mut defaulted = 0;
    let mut present = 0;
    let mut acl = null_mut();
    let mut entry = null_mut();
    unsafe {
        assert_ne!(GetFileSecurityW(name.as_ptr(), OWNER_SECURITY_INFORMATION | DACL_SECURITY_INFORMATION, descriptor, size_of_val(&buffer) as u32, &mut length), 0);
        assert_ne!(GetSecurityDescriptorControl(descriptor, &mut control, &mut length), 0);
        assert_ne!(control & SE_DACL_PROTECTED, 0);
        assert_ne!(GetSecurityDescriptorOwner(descriptor, &mut owner, &mut defaulted), 0);
        assert_ne!(GetSecurityDescriptorDacl(descriptor, &mut present, &mut acl, &mut defaulted), 0);
        assert!(present != 0 && !acl.is_null() && !owner.is_null());
        assert_eq!((*acl).AceCount, 1);
        assert_ne!(GetAce(acl, 0, &mut entry), 0);
        let ace = entry.cast::<ACCESS_ALLOWED_ACE>();
        assert_eq!((*ace).Mask, FILE_GENERIC_READ | FILE_GENERIC_WRITE | DELETE);
        assert_ne!(EqualSid(owner, (&raw mut (*ace).SidStart).cast()), 0);
    }
}
