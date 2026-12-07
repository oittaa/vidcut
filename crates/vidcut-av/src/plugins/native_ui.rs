use super::vst3::Vst3View;

pub(crate) struct NativeEditor {
    #[cfg(windows)]
    inner: win::WinEditor,
}

impl NativeEditor {
    pub(crate) fn open_vst3(view: Vst3View, title: &str) -> Result<Self, String> {
        #[cfg(windows)]
        {
            win::WinEditor::open(view, title).map(|inner| Self { inner })
        }
        #[cfg(not(windows))]
        {
            let _ = (view, title);
            Err("native plugin view is not supported on this platform yet".into())
        }
    }

    pub(crate) fn pump(&mut self) -> bool {
        #[cfg(windows)]
        {
            self.inner.pump()
        }
        #[cfg(not(windows))]
        {
            false
        }
    }
}

#[cfg(windows)]
mod win {
    use std::ffi::c_void;
    use std::ptr;

    use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, RECT, WPARAM};
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        AdjustWindowRectEx, CW_USEDEFAULT, CreateWindowExW, DefWindowProcW, DestroyWindow,
        DispatchMessageW, GWLP_USERDATA, GetWindowLongPtrW, IsWindow, MSG, PM_REMOVE, PeekMessageW,
        RegisterClassExW, SW_SHOW, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOZORDER, SetWindowLongPtrW,
        SetWindowPos, ShowWindow, TranslateMessage, WM_CLOSE, WM_DESTROY, WM_SIZE, WNDCLASSEXW,
        WS_CAPTION, WS_CLIPCHILDREN, WS_OVERLAPPED, WS_SYSMENU, WS_THICKFRAME,
    };

    use super::super::vst3::{PlugFrame, ViewRect, Vst3View, com_release};

    static CLASS_REGISTERED: std::sync::Once = std::sync::Once::new();

    fn wide(s: &str) -> Vec<u16> {
        s.encode_utf16().chain([0]).collect()
    }

    unsafe extern "system" fn wnd_proc(
        hwnd: HWND,
        msg: u32,
        wparam: WPARAM,
        lparam: LPARAM,
    ) -> LRESULT {
        if msg == WM_CLOSE {
            // SAFETY: destroying our own top-level plugin window on close.
            unsafe { DestroyWindow(hwnd) };
            return 0;
        }
        if msg == WM_SIZE {
            // SAFETY: reading stored `Vst3View` pointer from `GWLP_USERDATA`.
            let view_ptr = unsafe { GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *const Vst3View };
            if !view_ptr.is_null() {
                let w = (lparam & 0xFFFF) as i32;
                let h = ((lparam >> 16) & 0xFFFF) as i32;
                if w > 0 && h > 0 {
                    // SAFETY: `view_ptr` lives until `WM_DESTROY` clears `GWLP_USERDATA`.
                    unsafe {
                        (*view_ptr).on_size(ViewRect {
                            left: 0,
                            top: 0,
                            right: w,
                            bottom: h,
                        });
                    }
                }
            }
            return 0;
        }
        if msg == WM_DESTROY {
            // SAFETY: clearing `GWLP_USERDATA` before window teardown.
            unsafe { SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0) };
            return 0;
        }
        // SAFETY: forwarding unhandled window messages to `DefWindowProcW`.
        unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
    }

    pub(super) struct WinEditor {
        hwnd: HWND,
        view: Box<Vst3View>,
        frame: *mut c_void,
    }

    impl WinEditor {
        pub(super) fn open(view: Vst3View, title: &str) -> Result<Self, String> {
            if !view.is_platform_supported(c"HWND") {
                return Err("plugin editor does not support HWND".into());
            }
            let class_name = wide("vidcut_plugin_host_window");
            CLASS_REGISTERED.call_once(|| {
                let wc = WNDCLASSEXW {
                    cbSize: size_of::<WNDCLASSEXW>() as u32,
                    style: 0,
                    lpfnWndProc: Some(wnd_proc),
                    cbClsExtra: 0,
                    cbWndExtra: 0,
                    hInstance: ptr::null_mut(),
                    hIcon: ptr::null_mut(),
                    hCursor: ptr::null_mut(),
                    hbrBackground: ptr::null_mut(),
                    lpszMenuName: ptr::null(),
                    lpszClassName: class_name.as_ptr(),
                    hIconSm: ptr::null_mut(),
                };
                // SAFETY: registering a process-local Win32 window class once.
                unsafe { RegisterClassExW(&wc) };
            });
            let rect = view.get_size();
            let cw = (rect.right - rect.left).clamp(240, 1920);
            let ch = (rect.bottom - rect.top).clamp(160, 1200);
            let style = WS_OVERLAPPED | WS_CAPTION | WS_SYSMENU | WS_THICKFRAME | WS_CLIPCHILDREN;
            let mut wr = RECT {
                left: 0,
                top: 0,
                right: cw,
                bottom: ch,
            };
            // SAFETY: adjusting client rect to window rect.
            unsafe { AdjustWindowRectEx(&mut wr, style, 0, 0) };
            let title_w = wide(title);
            // SAFETY: creating a top-level Win32 window for the plugin view.
            let hwnd = unsafe {
                CreateWindowExW(
                    0,
                    class_name.as_ptr(),
                    title_w.as_ptr(),
                    style,
                    CW_USEDEFAULT,
                    CW_USEDEFAULT,
                    wr.right - wr.left,
                    wr.bottom - wr.top,
                    ptr::null_mut(),
                    ptr::null_mut(),
                    ptr::null_mut(),
                    ptr::null(),
                )
            };
            if hwnd.is_null() {
                return Err("failed to create plugin window".into());
            }
            let view = Box::new(view);
            let frame_hwnd = hwnd as usize;
            let frame = PlugFrame::create(move |w, h| {
                let hwnd = frame_hwnd as HWND;
                // SAFETY: checking window validity before resizing from `IPlugFrame::resizeView`.
                if unsafe { IsWindow(hwnd) } == 0 {
                    return;
                }
                let mut r = RECT {
                    left: 0,
                    top: 0,
                    right: w.clamp(120, 2560),
                    bottom: h.clamp(80, 1600),
                };
                // SAFETY: resizing our own live window from `IPlugFrame::resizeView`.
                unsafe {
                    AdjustWindowRectEx(&mut r, style, 0, 0);
                    SetWindowPos(
                        hwnd,
                        ptr::null_mut(),
                        0,
                        0,
                        r.right - r.left,
                        r.bottom - r.top,
                        SWP_NOMOVE | SWP_NOZORDER | SWP_NOACTIVATE,
                    );
                }
            });
            view.set_frame(frame);
            if !view.attached(hwnd, c"HWND") {
                view.set_frame(ptr::null_mut());
                // SAFETY: destroying window and releasing `IPlugFrame` when `attached` fails.
                unsafe {
                    DestroyWindow(hwnd);
                    com_release(frame);
                }
                return Err("plugin view refused to attach to HWND".into());
            }
            // SAFETY: storing boxed `Vst3View` pointer in window user data.
            unsafe {
                SetWindowLongPtrW(
                    hwnd,
                    GWLP_USERDATA,
                    view.as_ref() as *const Vst3View as isize,
                );
                ShowWindow(hwnd, SW_SHOW);
            }
            Ok(Self { hwnd, view, frame })
        }

        pub(super) fn pump(&mut self) -> bool {
            // SAFETY: draining pending Win32 messages for our plugin window without blocking.
            unsafe {
                let mut msg: MSG = std::mem::zeroed();
                while PeekMessageW(&mut msg, ptr::null_mut(), 0, 0, PM_REMOVE) != 0 {
                    TranslateMessage(&msg);
                    DispatchMessageW(&msg);
                }
                IsWindow(self.hwnd) != 0
            }
        }
    }

    impl Drop for WinEditor {
        fn drop(&mut self) {
            self.view.set_frame(ptr::null_mut());
            self.view.removed();
            // SAFETY: detaching user data, destroying the window, and releasing `IPlugFrame`.
            unsafe {
                if IsWindow(self.hwnd) != 0 {
                    SetWindowLongPtrW(self.hwnd, GWLP_USERDATA, 0);
                    DestroyWindow(self.hwnd);
                }
                com_release(self.frame);
            }
        }
    }
}
