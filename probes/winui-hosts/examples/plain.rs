//! `plain <library> <runtime folder> <route> <sessions>`: the same in a
//! program of ours without a manifest, to tell what is a host's doing.

#[cfg(target_os = "windows")]
fn main() {
    use std::ffi::{c_char, CString};
    use windows::core::{s, HSTRING};
    use windows::Win32::System::LibraryLoader::{GetProcAddress, LoadLibraryW};

    type Run = unsafe extern "C" fn(*const c_char, *const c_char, u32) -> i32;
    type End = unsafe extern "C" fn(*const c_char, *const c_char) -> i32;
    let args: Vec<String> = std::env::args().skip(1).collect();
    let text = |i: usize| CString::new(args[i].as_str()).unwrap();
    let (runtime, route) = (text(1), text(2));
    let mut failed = 0;
    // SAFETY: the library's two functions, by their signatures.
    unsafe {
        let library = LoadLibraryW(&HSTRING::from(args[0].as_str())).unwrap();
        let run: Run = std::mem::transmute(GetProcAddress(library, s!("wh1_run")).unwrap());
        let end: End = std::mem::transmute(GetProcAddress(library, s!("wh1_end")).unwrap());
        for n in 1..=args[3].parse().unwrap() {
            failed += run(runtime.as_ptr(), route.as_ptr(), n);
        }
        if args[2].contains("-keep") && !args[2].contains("-noend") {
            failed += end(runtime.as_ptr(), route.as_ptr());
        }
    }
    println!("RESULT failed: {failed}");
    std::process::exit(i32::from(failed != 0));
}

#[cfg(not(target_os = "windows"))]
fn main() {}
