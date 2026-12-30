use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows::Win32::Graphics::Dxgi::Common::{DXGI_FORMAT_R8G8B8A8_UNORM, DXGI_SAMPLE_DESC};
use windows::Win32::Graphics::Dxgi::{
    DXGI_SWAP_CHAIN_DESC1, DXGI_SWAP_CHAIN_FLAG_ALLOW_TEARING, DXGI_SWAP_EFFECT_FLIP_DISCARD,
    DXGI_USAGE_RENDER_TARGET_OUTPUT,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::WindowsAndMessaging::{
    AdjustWindowRect, CreateWindowExW, DefWindowProcW, DispatchMessageW, MSG, PM_REMOVE,
    PeekMessageW, PostQuitMessage, RegisterClassW, TranslateMessage, WINDOW_EX_STYLE, WM_DESTROY,
    WM_QUIT, WNDCLASSW, WS_OVERLAPPEDWINDOW, WS_VISIBLE,
};
use windows::core::{Result, w};

pub(crate) struct Window {
    pub(crate) handle: HWND,
    width: u32,
    height: u32,
}

extern "system" fn answer(window: HWND, message: u32, word: WPARAM, long: LPARAM) -> LRESULT {
    if message == WM_DESTROY {
        unsafe { PostQuitMessage(0) };
        return LRESULT(0);
    }
    unsafe { DefWindowProcW(window, message, word, long) }
}

impl Window {
    pub(crate) fn open(width: u32, height: u32) -> Result<Self> {
        let class = w!("nt-frames");
        let handle = unsafe {
            let module = GetModuleHandleW(None)?;
            RegisterClassW(&WNDCLASSW {
                lpfnWndProc: Some(answer),
                hInstance: module.into(),
                lpszClassName: class,
                ..Default::default()
            });
            let mut area = RECT {
                right: width as i32,
                bottom: height as i32,
                ..Default::default()
            };
            AdjustWindowRect(&mut area, WS_OVERLAPPEDWINDOW, false)?;
            CreateWindowExW(
                WINDOW_EX_STYLE::default(),
                class,
                class,
                WS_OVERLAPPEDWINDOW | WS_VISIBLE,
                0,
                0,
                area.right - area.left,
                area.bottom - area.top,
                None,
                None,
                Some(module.into()),
                None,
            )?
        };
        Ok(Self {
            handle,
            width,
            height,
        })
    }

    pub(crate) fn chain(&self, count: u32) -> DXGI_SWAP_CHAIN_DESC1 {
        DXGI_SWAP_CHAIN_DESC1 {
            Width: self.width,
            Height: self.height,
            Format: DXGI_FORMAT_R8G8B8A8_UNORM,
            SampleDesc: DXGI_SAMPLE_DESC {
                Count: 1,
                Quality: 0,
            },
            BufferUsage: DXGI_USAGE_RENDER_TARGET_OUTPUT,
            BufferCount: count,
            SwapEffect: DXGI_SWAP_EFFECT_FLIP_DISCARD,
            Flags: DXGI_SWAP_CHAIN_FLAG_ALLOW_TEARING.0 as u32,
            ..Default::default()
        }
    }

    pub(crate) fn serve(&self) -> bool {
        let mut message = MSG::default();
        while unsafe { PeekMessageW(&mut message, None, 0, 0, PM_REMOVE) }.as_bool() {
            if message.message == WM_QUIT {
                return false;
            }
            unsafe {
                let _ = TranslateMessage(&message);
                DispatchMessageW(&message);
            }
        }
        true
    }
}
