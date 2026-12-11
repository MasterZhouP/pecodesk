//! 绘制层：Direct2D + DirectWrite + GDI 32bpp DIB + UpdateLayeredWindow
//! 全部坐标使用逻辑像素（DIP）：RT 的 DPI 设为 96*scale，因此 1 单位 = 1 逻辑像素。

use std::collections::HashMap;

use windows::core::{Interface, PCWSTR, Result};
use windows::Win32::Foundation::{COLORREF, HWND, POINT, RECT, SIZE};
use windows::Win32::Graphics::Direct2D::Common::*;
use windows::Win32::Graphics::Direct2D::*;
use windows::Win32::Graphics::DirectWrite::*;
use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM;
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::Graphics::Imaging::*;
use windows::Win32::System::Com::*;
use windows::Win32::UI::Shell::{
    IShellItemImageFactory, SIIGBF_BIGGERSIZEOK, SIIGBF_ICONONLY, SHCreateItemFromParsingName,
};
use windows::Win32::UI::WindowsAndMessaging::*;

pub fn color(r: f32, g: f32, b: f32, a: f32) -> D2D1_COLOR_F {
    D2D1_COLOR_F { r, g, b, a }
}

/// 0xRRGGBBAA
pub fn rgba(hex: u32) -> D2D1_COLOR_F {
    D2D1_COLOR_F {
        r: ((hex >> 24) & 0xFF) as f32 / 255.0,
        g: ((hex >> 16) & 0xFF) as f32 / 255.0,
        b: ((hex >> 8) & 0xFF) as f32 / 255.0,
        a: (hex & 0xFF) as f32 / 255.0,
    }
}

pub fn rect(l: f32, t: f32, r: f32, b: f32) -> D2D_RECT_F {
    D2D_RECT_F { left: l, top: t, right: r, bottom: b }
}

pub fn round_rect(l: f32, t: f32, r: f32, b: f32, radius: f32) -> D2D1_ROUNDED_RECT {
    D2D1_ROUNDED_RECT { rect: rect(l, t, r, b), radiusX: radius, radiusY: radius }
}

fn pixel_format() -> D2D1_PIXEL_FORMAT {
    D2D1_PIXEL_FORMAT {
        format: DXGI_FORMAT_B8G8R8A8_UNORM,
        alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED,
    }
}

/// 屏幕底图：抓一次屏、降采样、模糊，作为各面板的毛玻璃底
pub struct Glass {
    pub div: u32,
    pub w: u32,
    pub h: u32,
    pub data: Vec<u8>,
}

impl Glass {
    /// 抓当前屏幕，按 div 降采样后做三遍箱式模糊
    pub unsafe fn capture(div: u32, radius: usize) -> Option<Glass> {
        let div = div.max(1);
        let sw = GetSystemMetrics(SM_CXSCREEN);
        let sh = GetSystemMetrics(SM_CYSCREEN);
        if sw <= 0 || sh <= 0 {
            return None;
        }
        let tw = (sw as u32 / div).max(1);
        let th = (sh as u32 / div).max(1);

        let sdc = GetDC(None);
        let mdc = CreateCompatibleDC(Some(sdc));
        let mut bmi = BITMAPINFO::default();
        bmi.bmiHeader.biSize = std::mem::size_of::<BITMAPINFOHEADER>() as u32;
        bmi.bmiHeader.biWidth = tw as i32;
        bmi.bmiHeader.biHeight = -(th as i32);
        bmi.bmiHeader.biPlanes = 1;
        bmi.bmiHeader.biBitCount = 32;
        bmi.bmiHeader.biCompression = 0;
        let mut bits: *mut core::ffi::c_void = std::ptr::null_mut();
        let dib = CreateDIBSection(Some(mdc), &bmi, DIB_RGB_COLORS, &mut bits, None, 0).ok()?;
        let old = SelectObject(mdc, HGDIOBJ(dib.0));
        let _ = SetStretchBltMode(mdc, HALFTONE);
        let _ = StretchBlt(mdc, 0, 0, tw as i32, th as i32, Some(sdc), 0, 0, sw, sh, SRCCOPY);
        let size = (tw * th * 4) as usize;
        let mut data = vec![0u8; size];
        if !bits.is_null() {
            std::ptr::copy_nonoverlapping(bits as *const u8, data.as_mut_ptr(), size);
        }
        let _ = SelectObject(mdc, old);
        let _ = DeleteObject(HGDIOBJ(dib.0));
        let _ = DeleteDC(mdc);
        ReleaseDC(None, sdc);

        if radius > 0 {
            box_blur(&mut data, tw as usize, th as usize, radius);
            box_blur(&mut data, tw as usize, th as usize, radius);
            box_blur(&mut data, tw as usize, th as usize, radius);
        }
        Some(Glass { div, w: tw, h: th, data })
    }
}

/// 单通道盒式模糊（滑动窗口，一遍同时处理横竖）
fn box_blur(data: &mut [u8], w: usize, h: usize, radius: usize) {
    if w < 2 || h < 2 || radius == 0 {
        return;
    }
    let mut tmp = vec![0u8; data.len()];
    let win = radius * 2 + 1;
    for y in 0..h {
        let row = y * w * 4;
        for ch in 0..4 {
            let mut sum: u32 = 0;
            for x in 0..=radius.min(w - 1) {
                sum += data[row + x * 4 + ch] as u32;
            }
            let mut count = radius.min(w - 1) + 1;
            for x in 0..w {
                tmp[row + x * 4 + ch] = (sum / count as u32) as u8;
                let out = x.saturating_sub(radius);
                let add = x + radius + 1;
                if x >= radius {
                    sum -= data[row + out * 4 + ch] as u32;
                    count -= 1;
                }
                if add < w {
                    sum += data[row + add * 4 + ch] as u32;
                    count += 1;
                }
            }
        }
    }
    for x in 0..w {
        for ch in 0..4 {
            let mut sum: u32 = 0;
            for y in 0..=radius.min(h - 1) {
                sum += tmp[(y * w + x) * 4 + ch] as u32;
            }
            let mut count = radius.min(h - 1) + 1;
            for y in 0..h {
                data[(y * w + x) * 4 + ch] = (sum / count as u32) as u8;
                let out = y.saturating_sub(radius);
                let add = y + radius + 1;
                if y >= radius {
                    sum -= tmp[(out * w + x) * 4 + ch] as u32;
                    count -= 1;
                }
                if add < h {
                    sum += tmp[(add * w + x) * 4 + ch] as u32;
                    count += 1;
                }
            }
        }
    }
    let _ = win;
}

pub struct Gfx {
    pub d2d: ID2D1Factory,
    pub dwrite: IDWriteFactory,
    pub wic: IWICImagingFactory,
    formats: HashMap<(u32, i32), IDWriteTextFormat>,
    /// 缓存的是已缩放到目标物理像素的原始 BGRA 像素（设备无关）。
    /// 只存小图，不再挂着 256px 的 WIC 源，131 个图标也只是几 MB。
    icons: HashMap<String, Option<(u32, std::sync::Arc<Vec<u8>>)>>,
}

impl Gfx {
    pub unsafe fn new(scale: f32) -> Result<Gfx> {
        let d2d: ID2D1Factory = D2D1CreateFactory(D2D1_FACTORY_TYPE_SINGLE_THREADED, None)?;
        let dwrite: IDWriteFactory = DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED)?;
        let wic: IWICImagingFactory =
            CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER)?;

        // 图标位图源按设备无关方式缓存；D2D 位图在各自画布上惰性创建
        Ok(Gfx {
            d2d,
            dwrite,
            wic,
            formats: HashMap::new(),
            icons: HashMap::new(),
        })
    }

    pub fn text_format(&mut self, size: f32, weight: DWRITE_FONT_WEIGHT) -> Result<IDWriteTextFormat> {
        let key = (size.to_bits(), weight.0);
        if let Some(f) = self.formats.get(&key) {
            return Ok(f.clone());
        }
        let family = wide("Microsoft YaHei UI");
        let locale = wide("zh-cn");
        let fmt = unsafe {
            self.dwrite.CreateTextFormat(
                PCWSTR(family.as_ptr()),
                None,
                weight,
                DWRITE_FONT_STYLE_NORMAL,
                DWRITE_FONT_STRETCH_NORMAL,
                size,
                PCWSTR(locale.as_ptr()),
            )?
        };
        unsafe {
            let _ = fmt.SetTextAlignment(DWRITE_TEXT_ALIGNMENT_LEADING);
            let _ = fmt.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_NEAR);
            let _ = fmt.SetWordWrapping(DWRITE_WORD_WRAPPING_WRAP);
        }
        self.formats.insert(key, fmt.clone());
        Ok(fmt)
    }

    /// 系统图标：取 256px 源，用 WIC Fant（三次卷积）预缩放到物理像素，
    /// 只返回设备无关的 WIC 源，由各画布按自身设备创建 D2D 位图。
    pub unsafe fn icon(&mut self, path: &str, phys: u32) -> Option<(u32, std::sync::Arc<Vec<u8>>)> {
        let key = format!("{}|{}", path, phys);
        if let Some(v) = self.icons.get(&key) {
            return v.clone();
        }
        let src = self.load_icon_inner(path, phys);
        self.icons.insert(key, src.clone());
        src
    }

    unsafe fn load_icon_inner(&mut self, path: &str, phys: u32) -> Option<(u32, std::sync::Arc<Vec<u8>>)> {
        let w = wide(path);
        let factory: IShellItemImageFactory = SHCreateItemFromParsingName(PCWSTR(w.as_ptr()), None).ok()?;
        let hbmp = factory
            .GetImage(SIZE { cx: 256, cy: 256 }, SIIGBF_ICONONLY | SIIGBF_BIGGERSIZEOK)
            .ok()?;
        let src = self
            .wic
            .CreateBitmapFromHBITMAP(hbmp, HPALETTE::default(), WICBitmapUsePremultipliedAlpha)
            .ok()?;
        let _ = DeleteObject(HGDIOBJ(hbmp.0));

        let scaler = self.wic.CreateBitmapScaler().ok()?;
        let target = phys.clamp(8, 512);
        scaler
            .Initialize(&src, target, target, WICBitmapInterpolationModeFant)
            .ok()?;

        let out: IWICBitmapSource = scaler.cast().ok()?;
        let n = target;
        let stride = n * 4;
        let mut buf = vec![0u8; (stride * n) as usize];
        out.CopyPixels(std::ptr::null(), stride, &mut buf).ok()?;
        Some((n, std::sync::Arc::new(buf)))
    }
}

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

pub struct Canvas {
    hwnd: HWND,
    pub scale: f32,
    pub w: i32,
    pub h: i32,
    mem_dc: HDC,
    _old: HGDIOBJ,
    _dib: HBITMAP,
    bits: *mut core::ffi::c_void,
    screen_dc: HDC,
    rt: ID2D1DCRenderTarget,
    drawing: bool,
    icons: HashMap<String, ID2D1Bitmap>,
    glass: Option<ID2D1Bitmap>,
}

impl Drop for Canvas {
    fn drop(&mut self) {
        unsafe {
            let _ = ReleaseDC(None, self.screen_dc);
            let _ = DeleteDC(self.mem_dc);
            let _ = DeleteObject(HGDIOBJ(self._dib.0));
        }
    }
}

impl Canvas {
    pub unsafe fn new(gfx: &Gfx, hwnd: HWND, scale: f32, w: i32, h: i32) -> Result<Canvas> {
        let mem_dc = CreateCompatibleDC(None);
        let mut bmi = BITMAPINFO::default();
        bmi.bmiHeader.biSize = std::mem::size_of::<BITMAPINFOHEADER>() as u32;
        bmi.bmiHeader.biWidth = w;
        bmi.bmiHeader.biHeight = -h;
        bmi.bmiHeader.biPlanes = 1;
        bmi.bmiHeader.biBitCount = 32;
        bmi.bmiHeader.biCompression = 0;
        let mut bits: *mut core::ffi::c_void = std::ptr::null_mut();
        let dib = CreateDIBSection(Some(mem_dc), &bmi, DIB_RGB_COLORS, &mut bits, None, 0)?;
        let old = SelectObject(mem_dc, HGDIOBJ(dib.0));

        let props = D2D1_RENDER_TARGET_PROPERTIES {
            r#type: D2D1_RENDER_TARGET_TYPE_DEFAULT,
            pixelFormat: pixel_format(),
            dpiX: 96.0 * scale,
            dpiY: 96.0 * scale,
            usage: D2D1_RENDER_TARGET_USAGE_NONE,
            minLevel: D2D1_FEATURE_LEVEL_DEFAULT,
        };
        let rt = gfx.d2d.CreateDCRenderTarget(&props)?;
        let screen_dc = GetDC(None);

        Ok(Canvas { hwnd, scale, w, h, mem_dc, _old: old, _dib: dib, bits, screen_dc, rt, drawing: false, icons: HashMap::new(), glass: None })
    }

    /// 把窗口对应的模糊底图裁一块进来，画的时候直接拉伸铺满
    pub fn set_glass_region(&mut self, glass: &Glass, l: i32, t: i32, w: i32, h: i32) {
        let d = glass.div as i32;
        let x0 = (l / d).clamp(0, glass.w as i32 - 1) as u32;
        let y0 = (t / d).clamp(0, glass.h as i32 - 1) as u32;
        let x1 = (((l + w) / d) as u32).min(glass.w).max(x0 + 1);
        let y1 = (((t + h) / d) as u32).min(glass.h).max(y0 + 1);
        let cw = (x1 - x0).min(glass.w - x0);
        let ch = (y1 - y0).min(glass.h - y0);
        if cw == 0 || ch == 0 {
            self.glass = None;
            return;
        }
        let mut buf = vec![0u8; (cw * ch * 4) as usize];
        for y in 0..ch {
            let src = (((y0 + y) * glass.w + x0) * 4) as usize;
            let dst = (y * cw * 4) as usize;
            buf[dst..dst + (cw * 4) as usize].copy_from_slice(&glass.data[src..src + (cw * 4) as usize]);
        }
        unsafe {
            let props = D2D1_BITMAP_PROPERTIES { pixelFormat: pixel_format(), dpiX: 96.0, dpiY: 96.0 };
            if let Ok(b) = self.rt.CreateBitmap(
                D2D_SIZE_U { width: cw, height: ch },
                Some(buf.as_ptr() as *const core::ffi::c_void),
                cw * 4,
                &props,
            ) {
                self.glass = Some(b);
            }
        }
    }

    /// 圆角范围内铺一层模糊底（毛玻璃），再叠色
    pub fn draw_glass(&mut self, gfx: &Gfx, l: f32, t: f32, r: f32, b: f32, radius: f32) {
        let Some(bmp) = self.glass.clone() else { return };
        unsafe {
            let Ok(geo) = gfx.d2d.CreateRoundedRectangleGeometry(&round_rect(l, t, r, b, radius)) else { return };
            let Ok(geo) = geo.cast::<ID2D1Geometry>() else { return };
            let params = D2D1_LAYER_PARAMETERS {
                contentBounds: rect(l - 2.0, t - 2.0, r + 2.0, b + 2.0),
                geometricMask: std::mem::ManuallyDrop::new(Some(geo)),
                maskAntialiasMode: D2D1_ANTIALIAS_MODE_PER_PRIMITIVE,
                maskTransform: windows_numerics::Matrix3x2 { m11: 1.0, m12: 0.0, m21: 0.0, m22: 1.0, m31: 0.0, m32: 0.0 },
                opacity: 1.0,
                opacityBrush: std::mem::ManuallyDrop::new(None),
                layerOptions: D2D1_LAYER_OPTIONS_NONE,
            };
            let Ok(layer) = self.rt.CreateLayer(None) else { return };
            self.rt.PushLayer(&params, &layer);
            // 底图按整块画布 1:1 铺，圆角遮罩负责裁形，避免动画中拉伸错位
            let full = rect(0.0, 0.0, self.w as f32 / self.scale, self.h as f32 / self.scale);
            let _ = self.rt.DrawBitmap(&bmp, Some(&full), 1.0, D2D1_BITMAP_INTERPOLATION_MODE_LINEAR, None);
            self.rt.PopLayer();
        }
    }

    pub unsafe fn begin(&mut self) {
        let rc = RECT { left: 0, top: 0, right: self.w, bottom: self.h };
        if self.rt.BindDC(self.mem_dc, &rc).is_err() {
            return;
        }
        self.rt.BeginDraw();
        self.rt.Clear(Some(&D2D1_COLOR_F { r: 0.0, g: 0.0, b: 0.0, a: 0.0 }));
        let _ = self.rt.SetTextAntialiasMode(D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE);
        let _ = self.rt.SetAntialiasMode(D2D1_ANTIALIAS_MODE_PER_PRIMITIVE);
        self.drawing = true;
    }

    pub unsafe fn end(&mut self) {
        if !self.drawing {
            return;
        }
        self.drawing = false;
        let ed = self.rt.EndDraw(None, None);
        unsafe { crate::log(&format!("EndDraw err={:?}", ed.err())); }

        let mut wr = RECT::default();
        let _ = GetWindowRect(self.hwnd, &mut wr);
        let pt = POINT { x: wr.left, y: wr.top };
        let size = SIZE { cx: self.w, cy: self.h };
        let src = POINT { x: 0, y: 0 };
        let blend = BLENDFUNCTION { BlendOp: 0, BlendFlags: 0, SourceConstantAlpha: 255, AlphaFormat: 1 };
        let r = UpdateLayeredWindow(
            self.hwnd,
            Some(self.screen_dc),
            Some(&pt),
            Some(&size),
            Some(self.mem_dc),
            Some(&src),
            COLORREF(0),
            Some(&blend),
            ULW_ALPHA,
        );
        unsafe { crate::log(&format!("ULW {:?} size={}x{} pt=({},{}) visible={} err={:?}", self.hwnd, self.w, self.h, pt.x, pt.y, IsWindowVisible(self.hwnd).as_bool(), r.err())); }
    }

    fn brush(&self, c: D2D1_COLOR_F) -> Result<ID2D1SolidColorBrush> {
        unsafe { self.rt.CreateSolidColorBrush(&c, None) }
    }

    /// 把画布内容存成 32 位 BMP（调试用，方便离线看排版）
    pub fn save_bmp(&self, path: &str) {
        use std::io::Write;
        if self.bits.is_null() {
            return;
        }
        let stride = self.w as usize * 4;
        let size = stride * self.h as usize;
        let mut f = match std::fs::File::create(path) {
            Ok(f) => f,
            Err(_) => return,
        };
        let mut head = Vec::with_capacity(54);
        head.extend_from_slice(b"BM");
        head.extend_from_slice(&((54 + size) as u32).to_le_bytes());
        head.extend_from_slice(&0u32.to_le_bytes());
        head.extend_from_slice(&54u32.to_le_bytes());
        head.extend_from_slice(&40u32.to_le_bytes());
        head.extend_from_slice(&(self.w as i32).to_le_bytes());
        head.extend_from_slice(&(-self.h as i32).to_le_bytes());
        head.extend_from_slice(&1u16.to_le_bytes());
        head.extend_from_slice(&32u16.to_le_bytes());
        head.extend_from_slice(&0u32.to_le_bytes());
        head.extend_from_slice(&(size as u32).to_le_bytes());
        for _ in 0..4 { head.extend_from_slice(&0u32.to_le_bytes()); }
        let _ = f.write_all(&head);
        let px = unsafe { std::slice::from_raw_parts(self.bits as *const u8, size) };
        let _ = f.write_all(px);
    }
    pub fn set_offset(&self, x: f32, y: f32) {
        let m = windows_numerics::Matrix3x2 { m11: 1.0, m12: 0.0, m21: 0.0, m22: 1.0, m31: x, m32: y };
        unsafe { let _ = self.rt.SetTransform(&m); }
    }

    pub fn fill_round(&self, l: f32, t: f32, r: f32, b: f32, radius: f32, c: D2D1_COLOR_F) {
        if let Ok(br) = self.brush(c) {
            unsafe { self.rt.FillRoundedRectangle(&round_rect(l, t, r, b, radius), &br); }
        }
    }

    pub fn fill_rect(&self, l: f32, t: f32, r: f32, b: f32, c: D2D1_COLOR_F) {
        if let Ok(br) = self.brush(c) {
            unsafe { let _ = self.rt.FillRectangle(&rect(l, t, r, b), &br); }
        }
    }

    pub fn stroke_round(&self, l: f32, t: f32, r: f32, b: f32, radius: f32, c: D2D1_COLOR_F, w: f32) {
        if let Ok(br) = self.brush(c) {
            unsafe { self.rt.DrawRoundedRectangle(&round_rect(l, t, r, b, radius), &br, w, None); }
        }
    }

    pub fn ellipse(&self, cx: f32, cy: f32, rx: f32, ry: f32, c: D2D1_COLOR_F) {
        if let Ok(br) = self.brush(c) {
            unsafe {
                let e = D2D1_ELLIPSE { point: v2(cx, cy), radiusX: rx, radiusY: ry };
                self.rt.FillEllipse(&e, &br);
            }
        }
    }

    fn draw_text(&self, gfx: &mut Gfx, s: &str, r: D2D_RECT_F, size: f32, weight: DWRITE_FONT_WEIGHT, c: D2D1_COLOR_F) {
        let Ok(fmt) = gfx.text_format(size, weight) else { return };
        let Ok(br) = self.brush(c) else { return };
        let w: Vec<u16> = s.encode_utf16().collect();
        unsafe {
            let _ = self.rt.DrawText(
                &w,
                &fmt,
                &r,
                &br,
                D2D1_DRAW_TEXT_OPTIONS_NONE,
                DWRITE_MEASURING_MODE_NATURAL,
            );
        }
    }

    pub fn text(&self, gfx: &mut Gfx, s: &str, l: f32, t: f32, r: f32, b: f32, size: f32, weight: DWRITE_FONT_WEIGHT, c: D2D1_COLOR_F) {
        if s.is_empty() {
            return;
        }
        let _ = self.set_align(gfx, size, weight, DWRITE_TEXT_ALIGNMENT_LEADING, DWRITE_PARAGRAPH_ALIGNMENT_NEAR, true);
        self.draw_text(gfx, s, rect(l, t, r, b), size, weight, c);
    }

    pub fn text_nowrap(&self, gfx: &mut Gfx, s: &str, l: f32, t: f32, r: f32, b: f32, size: f32, weight: DWRITE_FONT_WEIGHT, c: D2D1_COLOR_F) {
        if s.is_empty() {
            return;
        }
        let _ = self.set_align(gfx, size, weight, DWRITE_TEXT_ALIGNMENT_LEADING, DWRITE_PARAGRAPH_ALIGNMENT_NEAR, false);
        self.draw_text(gfx, s, rect(l, t, r, b), size, weight, c);
    }

    pub fn text_center(&self, gfx: &mut Gfx, s: &str, l: f32, t: f32, r: f32, b: f32, size: f32, weight: DWRITE_FONT_WEIGHT, c: D2D1_COLOR_F) {
        if s.is_empty() {
            return;
        }
        let _ = self.set_align(gfx, size, weight, DWRITE_TEXT_ALIGNMENT_CENTER, DWRITE_PARAGRAPH_ALIGNMENT_CENTER, false);
        self.draw_text(gfx, s, rect(l, t, r, b), size, weight, c);
    }

    pub fn text_right(&self, gfx: &mut Gfx, s: &str, l: f32, t: f32, r: f32, b: f32, size: f32, weight: DWRITE_FONT_WEIGHT, c: D2D1_COLOR_F) {
        if s.is_empty() {
            return;
        }
        let _ = self.set_align(gfx, size, weight, DWRITE_TEXT_ALIGNMENT_TRAILING, DWRITE_PARAGRAPH_ALIGNMENT_CENTER, false);
        self.draw_text(gfx, s, rect(l, t, r, b), size, weight, c);
    }

    /// 每次绘制前把缓存的 format 复位为目标对齐方式
    fn set_align(
        &self,
        gfx: &mut Gfx,
        size: f32,
        weight: DWRITE_FONT_WEIGHT,
        ta: DWRITE_TEXT_ALIGNMENT,
        pa: DWRITE_PARAGRAPH_ALIGNMENT,
        wrap: bool,
    ) -> Result<()> {
        let fmt = gfx.text_format(size, weight)?;
        unsafe {
            let _ = fmt.SetTextAlignment(ta);
            let _ = fmt.SetParagraphAlignment(pa);
            let _ = fmt.SetWordWrapping(if wrap { DWRITE_WORD_WRAPPING_WRAP } else { DWRITE_WORD_WRAPPING_NO_WRAP });
        }
        Ok(())
    }

    /// 轴对齐裁剪，用于面板生长过程的裁切
    pub fn push_clip(&self, l: f32, t: f32, r: f32, b: f32) {
        unsafe {
            let rect = windows::Win32::Graphics::Direct2D::Common::D2D_RECT_F { left: l, top: t, right: r, bottom: b };
            self.rt.PushAxisAlignedClip(&rect, windows::Win32::Graphics::Direct2D::D2D1_ANTIALIAS_MODE_ALIASED);
        }
    }

    pub fn pop_clip(&self) {
        unsafe {
            self.rt.PopAxisAlignedClip();
        }
    }

    pub fn icon_at(&mut self, gfx: &mut Gfx, path: &str, l: f32, t: f32, size: f32, fallback: &str) {
        self.icon_at_a(gfx, path, l, t, size, fallback, 1.0);
    }

    /// 带不透明度的图标绘制：opacity 只影响绘制，不触发任何重新解码
    pub fn icon_at_a(&mut self, gfx: &mut Gfx, path: &str, l: f32, t: f32, size: f32, fallback: &str, alpha: f32) {
        let alpha = alpha.clamp(0.0, 1.0);
        if alpha <= 0.003 {
            return;
        }
        let _ = &alpha;
        let phys = (size * self.scale).round().max(8.0) as u32;
        let key = format!("{}|{}", path, phys);
        let mut bmp = self.icons.get(&key).cloned();
        if bmp.is_none() {
            if let Some((n, buf)) = unsafe { gfx.icon(path, phys) } {
                let props = D2D1_BITMAP_PROPERTIES { pixelFormat: pixel_format(), dpiX: 96.0, dpiY: 96.0 };
                let created = unsafe {
                    self.rt
                        .CreateBitmap(
                            D2D_SIZE_U { width: n, height: n },
                            Some(buf.as_ptr() as *const core::ffi::c_void),
                            n * 4,
                            &props,
                        )
                        .ok()
                };
                if let Some(b) = &created {
                    self.icons.insert(key, b.clone());
                }
                bmp = created;
            }
        }
        match bmp {
            Some(b) => unsafe {
                let dest = rect(l, t, l + size, t + size);
                let _ = self.rt.DrawBitmap(
                    &b,
                    Some(&dest),
                    alpha,
                    D2D1_BITMAP_INTERPOLATION_MODE_LINEAR,
                    None,
                );
            },
            None => {
                let ch = fallback.chars().next().unwrap_or('?').to_string();
                self.fill_round(l, t, l + size, t + size, size * 0.28, color(0.48, 0.64, 1.0, 0.2 * alpha));
                self.text_center(gfx, &ch, l, t, l + size, t + size, size * 0.46, DWRITE_FONT_WEIGHT_SEMI_BOLD, color(0.86, 0.9, 1.0, alpha));
            }
        }
    }
}

fn v2(x: f32, y: f32) -> windows_numerics::Vector2 {
    windows_numerics::Vector2 { x, y }
}











