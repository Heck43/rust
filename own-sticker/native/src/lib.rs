//! Minimal Windows native library for the OwnSticker Sunbird plugin.
//!
//! Does NOT hook, patch, or read Discord memory.
//! Exports only `sunbird_native_init` and `pick_file` (opens Win32 OpenFileDialog
//! and returns the selected file's raw bytes to the WASM plugin).

use std::{
   ffi::c_void,
   panic::catch_unwind,
   ptr,
};

pub type Reply = unsafe extern "C" fn(slot: *mut c_void, bytes: *const u8, len: usize);

#[unsafe(no_mangle)]
pub unsafe extern "C" fn sunbird_native_init(_api: *const c_void) -> i32 {
   0
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn pick_file(
   _arg: *const u8,
   _len: usize,
   reply: Reply,
   slot: *mut c_void,
) {
   let result = catch_unwind(|| {
      #[cfg(target_os = "windows")]
      {
         win::open_and_read_file()
      }
      #[cfg(not(target_os = "windows"))]
      {
         None
      }
   });

   if let Ok(Some(bytes)) = result {
      // SAFETY: `reply` and `slot` are provided by Sunbird for the duration of this call.
      unsafe {
         reply(slot, bytes.as_ptr(), bytes.len());
      }
   }
}

#[cfg(target_os = "windows")]
mod win {
   use std::{
      ffi::OsString,
      fs,
      os::windows::ffi::OsStringExt,
      path::PathBuf,
      ptr,
   };

   const OFN_FILEMUSTEXIST: u32 = 0x0000_1000;
   const OFN_PATHMUSTEXIST: u32 = 0x0000_0800;
   const OFN_NOCHANGEDIR: u32 = 0x0000_0008;
   const OFN_EXPLORER: u32 = 0x0008_0000;
   const MAX_INPUT_BYTES: u64 = 20 * 1024 * 1024;

   #[repr(C)]
   struct OpenFileNameW {
      l_struct_size:       u32,
      hwnd_owner:          *mut core::ffi::c_void,
      h_instance:          *mut core::ffi::c_void,
      lpstr_filter:        *const u16,
      lpstr_custom_filter: *mut u16,
      n_max_cust_filter:   u32,
      n_filter_index:      u32,
      lpstr_file:          *mut u16,
      n_max_file:          u32,
      lpstr_file_title:    *mut u16,
      n_max_file_title:    u32,
      lpstr_initial_dir:   *const u16,
      lpstr_title:         *const u16,
      flags:               u32,
      n_file_offset:       u16,
      n_file_extension:    u16,
      lpstr_def_ext:       *const u16,
      l_cust_data:         isize,
      lpfn_hook:           *mut core::ffi::c_void,
      lp_template_name:    *const u16,
      pv_reserved:         *mut core::ffi::c_void,
      dw_reserved:         u32,
      flags_ex:            u32,
   }

   #[link(name = "comdlg32")]
   unsafe extern "system" {
      fn GetOpenFileNameW(lpofn: *mut OpenFileNameW) -> i32;
   }

   #[link(name = "user32")]
   unsafe extern "system" {
      fn GetForegroundWindow() -> *mut core::ffi::c_void;
   }

   fn to_wide_null(s: &str) -> Vec<u16> {
      s.encode_utf16().chain(std::iter::once(0)).collect()
   }

   pub fn open_and_read_file() -> Option<Vec<u8>> {
      let mut file_buf = vec![0u16; 32768];
      let filter: Vec<u16> = "Изображения\0*.png;*.jpg;*.jpeg;*.webp;*.gif;*.bmp\0Все файлы\0*.*\0\0"
         .encode_utf16()
         .collect();
      let title = to_wide_null("Выбери фото для отправки как стикер");

      let mut ofn = OpenFileNameW {
         l_struct_size:       std::mem::size_of::<OpenFileNameW>() as u32,
         // SAFETY: returns current foreground HWND or null.
         hwnd_owner:          unsafe { GetForegroundWindow() },
         h_instance:          ptr::null_mut(),
         lpstr_filter:        filter.as_ptr(),
         lpstr_custom_filter: ptr::null_mut(),
         n_max_cust_filter:   0,
         n_filter_index:      1,
         lpstr_file:          file_buf.as_mut_ptr(),
         n_max_file:          file_buf.len() as u32,
         lpstr_file_title:    ptr::null_mut(),
         n_max_file_title:    0,
         lpstr_initial_dir:   ptr::null(),
         lpstr_title:         title.as_ptr(),
         flags:               OFN_EXPLORER | OFN_FILEMUSTEXIST | OFN_PATHMUSTEXIST | OFN_NOCHANGEDIR,
         n_file_offset:       0,
         n_file_extension:    0,
         lpstr_def_ext:       ptr::null(),
         l_cust_data:         0,
         lpfn_hook:           ptr::null_mut(),
         lp_template_name:    ptr::null(),
         pv_reserved:         ptr::null_mut(),
         dw_reserved:         0,
         flags_ex:            0,
      };

      // SAFETY: `ofn` and all referenced buffers live for the duration of the call.
      let ok = unsafe { GetOpenFileNameW(&mut ofn) };
      if ok == 0 {
         return None;
      }

      let end = file_buf.iter().position(|&c| c == 0).unwrap_or(file_buf.len());
      let path = PathBuf::from(OsString::from_wide(&file_buf[..end]));
      let meta = fs::metadata(&path).ok()?;
      if meta.len() == 0 || meta.len() > MAX_INPUT_BYTES {
         return None;
      }
      fs::read(path).ok()
   }
}

#[allow(dead_code)]
fn _check_ptr() -> *const c_void {
   ptr::null()
}
