/// Tanner Helland's algorithm: Kelvin (1000K..12000K) -> normalized RGB multipliers [0.0..1.0].
pub fn kelvin_to_rgb(kelvin: u32) -> (f32, f32, f32) {
    let temp = (kelvin.clamp(1000, 12000) as f32) / 100.0;
    let r = if temp <= 66.0 {
        255.0
    } else {
        let x = temp - 60.0;
        (329.698727446 * x.powf(-0.1332047592)).clamp(0.0, 255.0)
    };
    let g = if temp <= 66.0 {
        (99.4708025861 * temp.ln() - 161.1195681661).clamp(0.0, 255.0)
    } else {
        let x = temp - 60.0;
        (288.1221695283 * x.powf(-0.0755148492)).clamp(0.0, 255.0)
    };
    let b = if temp >= 66.0 {
        255.0
    } else if temp <= 19.0 {
        0.0
    } else {
        let x = temp - 10.0;
        (138.5177312231 * x.ln() - 305.0447927307).clamp(0.0, 255.0)
    };
    (r / 255.0, g / 255.0, b / 255.0)
}

/// Build a 3x256 Win32 GDI gamma ramp (`[u16; 768]`) for Kelvin, brightness (10..100), and invert.
pub fn build_gamma_ramp(kelvin: u32, brightness_pct: u8, invert: bool) -> [u16; 768] {
    let (mr, mg, mb) = kelvin_to_rgb(kelvin);
    let bright = (brightness_pct.clamp(10, 100) as f32) / 100.0;
    let mut ramp = [0u16; 768];
    for i in 0..256 {
        let base = if invert { 255 - i } else { i } as f32 / 255.0;
        ramp[i] = ((base * mr * bright) * 65535.0).clamp(0.0, 65535.0) as u16;
        ramp[256 + i] = ((base * mg * bright) * 65535.0).clamp(0.0, 65535.0) as u16;
        ramp[512 + i] = ((base * mb * bright) * 65535.0).clamp(0.0, 65535.0) as u16;
    }
    ramp
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn test_gamma_ramp_bounds() {
        let (r, g, b) = kelvin_to_rgb(6500);
        assert!(r > 0.9 && g > 0.9 && b > 0.9);
        let (wr, _, wb) = kelvin_to_rgb(2700);
        assert!(wr > wb);
        let ramp = build_gamma_ramp(4100, 80, false);
        assert_eq!(ramp[0], 0);
        assert!(ramp[255] > ramp[512 + 255]);
    }
}
