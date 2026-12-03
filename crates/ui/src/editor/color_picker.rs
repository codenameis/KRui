//! HSVA + `#RRGGBB` / `#RRGGBBAA` 상호 변환 `ColorPickerController`.

use krui_signals::{batch, Signal};

/// HSVA + `#RRGGBB` / `#RRGGBBAA` 상호 변환 `ColorPickerController`.
#[derive(Clone)]
pub struct ColorPickerController {
    /// 색상(Hue, `0.0..360.0`).
    pub hue: Signal<f32>,
    /// 채도(Saturation, `0.0..=1.0`).
    pub saturation: Signal<f32>,
    /// 명도(Value, `0.0..=1.0`).
    pub value: Signal<f32>,
    /// 불투명도(`0.0..=1.0`).
    pub alpha: Signal<f32>,
    /// 동기화된 16진수 색상 문자열.
    pub hex: Signal<String>,
}

impl ColorPickerController {
    /// RGBA8 배열로 `ColorPickerController`를 생성합니다.
    pub fn from_rgba_u8(rgba: [u8; 4]) -> Self {
        let (h, s, v) = rgb_to_hsv(rgba[0], rgba[1], rgba[2]);
        let a = rgba[3] as f32 / 255.0;
        let hex_str = format_hex_rgba(rgba);
        Self {
            hue: Signal::new(h),
            saturation: Signal::new(s),
            value: Signal::new(v),
            alpha: Signal::new(a),
            hex: Signal::new(hex_str),
        }
    }

    /// 2D 채도·명도 패드 좌표(`0..=1`)를 갱신합니다.
    pub fn set_sv(&self, s: f32, v: f32) {
        let s = s.clamp(0.0, 1.0);
        let v = v.clamp(0.0, 1.0);
        let h = self.hue.get_untracked();
        let a = self.alpha.get_untracked();
        self.commit_hsva(h, s, v, a);
    }

    /// 색상 각도(`0..360`)를 갱신합니다.
    pub fn set_hue(&self, h: f32) {
        let h = h.rem_euclid(360.0);
        self.commit_hsva(
            h,
            self.saturation.get_untracked(),
            self.value.get_untracked(),
            self.alpha.get_untracked(),
        );
    }

    /// 알파(`0..=1`)를 갱신합니다.
    pub fn set_alpha(&self, a: f32) {
        self.commit_hsva(
            self.hue.get_untracked(),
            self.saturation.get_untracked(),
            self.value.get_untracked(),
            a.clamp(0.0, 1.0),
        );
    }

    /// `#RGB`, `#RRGGBB`, `#RRGGBBAA` 문자열을 파싱해 HSVA와 Hex를 동기화합니다.
    pub fn set_hex(&self, input: &str) -> bool {
        let Some(rgba) = parse_hex_rgba(input) else {
            return false;
        };
        let (h, s, v) = rgb_to_hsv(rgba[0], rgba[1], rgba[2]);
        let a = rgba[3] as f32 / 255.0;
        self.commit_hsva(h, s, v, a);
        true
    }

    /// 현재 RGBA8 배열을 반환합니다.
    pub fn rgba_u8(&self) -> [u8; 4] {
        let (r, g, b) = hsv_to_rgb(
            self.hue.get_untracked(),
            self.saturation.get_untracked(),
            self.value.get_untracked(),
        );
        let a = (self.alpha.get_untracked().clamp(0.0, 1.0) * 255.0).round() as u8;
        [r, g, b, a]
    }

    /// 정규화된 `[f32; 4]` RGBA 배열을 반환합니다.
    pub fn rgba_f32(&self) -> [f32; 4] {
        let [r, g, b, a] = self.rgba_u8();
        [
            r as f32 / 255.0,
            g as f32 / 255.0,
            b as f32 / 255.0,
            a as f32 / 255.0,
        ]
    }

    fn commit_hsva(&self, h: f32, s: f32, v: f32, a: f32) {
        let (r, g, b) = hsv_to_rgb(h, s, v);
        let a8 = (a.clamp(0.0, 1.0) * 255.0).round() as u8;
        let hex_str = format_hex_rgba([r, g, b, a8]);
        let (hs, ss, vs, al, hx) = (self.hue, self.saturation, self.value, self.alpha, self.hex);
        batch(move || {
            hs.set(h);
            ss.set(s);
            vs.set(v);
            al.set(a);
            hx.set(hex_str);
        });
    }
}

fn format_hex_rgba(rgba: [u8; 4]) -> String {
    if rgba[3] == 255 {
        format!("#{:02X}{:02X}{:02X}", rgba[0], rgba[1], rgba[2])
    } else {
        format!(
            "#{:02X}{:02X}{:02X}{:02X}",
            rgba[0], rgba[1], rgba[2], rgba[3]
        )
    }
}

fn parse_hex_rgba(input: &str) -> Option<[u8; 4]> {
    let hex = input.trim().strip_prefix('#').unwrap_or(input.trim());
    if !hex.is_ascii() {
        return None;
    }
    let byte = |s: &str| u8::from_str_radix(s, 16).ok();
    match hex.len() {
        3 => {
            let b = hex.as_bytes();
            let dup = |idx: usize| -> Option<u8> {
                let d = (b[idx] as char).to_digit(16)? as u8;
                Some((d << 4) | d)
            };
            Some([dup(0)?, dup(1)?, dup(2)?, 255])
        }
        6 => Some([byte(&hex[0..2])?, byte(&hex[2..4])?, byte(&hex[4..6])?, 255]),
        8 => Some([
            byte(&hex[0..2])?,
            byte(&hex[2..4])?,
            byte(&hex[4..6])?,
            byte(&hex[6..8])?,
        ]),
        _ => None,
    }
}

fn rgb_to_hsv(r: u8, g: u8, b: u8) -> (f32, f32, f32) {
    let (rf, gf, bf) = (r as f32 / 255.0, g as f32 / 255.0, b as f32 / 255.0);
    let max = rf.max(gf).max(bf);
    let min = rf.min(gf).min(bf);
    let delta = max - min;
    let h = if delta <= 1e-6 {
        0.0
    } else if (max - rf).abs() <= 1e-6 {
        60.0 * (((gf - bf) / delta).rem_euclid(6.0))
    } else if (max - gf).abs() <= 1e-6 {
        60.0 * (((bf - rf) / delta) + 2.0)
    } else {
        60.0 * (((rf - gf) / delta) + 4.0)
    };
    let s = if max <= 1e-6 { 0.0 } else { delta / max };
    (h.rem_euclid(360.0), s, max)
}

fn hsv_to_rgb(h: f32, s: f32, v: f32) -> (u8, u8, u8) {
    let h = h.rem_euclid(360.0) / 60.0;
    let c = v.clamp(0.0, 1.0) * s.clamp(0.0, 1.0);
    let x = c * (1.0 - ((h % 2.0) - 1.0).abs());
    let m = v.clamp(0.0, 1.0) - c;
    let (r1, g1, b1) = match h as u32 {
        0 => (c, x, 0.0),
        1 => (x, c, 0.0),
        2 => (0.0, c, x),
        3 => (0.0, x, c),
        4 => (x, 0.0, c),
        _ => (c, 0.0, x),
    };
    (
        ((r1 + m) * 255.0).round().clamp(0.0, 255.0) as u8,
        ((g1 + m) * 255.0).round().clamp(0.0, 255.0) as u8,
        ((b1 + m) * 255.0).round().clamp(0.0, 255.0) as u8,
    )
}
