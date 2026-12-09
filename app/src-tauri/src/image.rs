//! Tiny image helpers so previews can be handed to the webview without any
//! image library: 24-bit BMP, base64 `data:` URLs.

use lumagraft_core::math::Vec3;

const B64: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";

pub fn base64(data: &[u8]) -> String {
    let mut out = String::with_capacity(data.len().div_ceil(3) * 4);
    for chunk in data.chunks(3) {
        let b = [chunk[0], *chunk.get(1).unwrap_or(&0), *chunk.get(2).unwrap_or(&0)];
        let n = (b[0] as u32) << 16 | (b[1] as u32) << 8 | b[2] as u32;
        out.push(B64[(n >> 18) as usize & 63] as char);
        out.push(B64[(n >> 12) as usize & 63] as char);
        out.push(if chunk.len() > 1 { B64[(n >> 6) as usize & 63] as char } else { '=' });
        out.push(if chunk.len() > 2 { B64[n as usize & 63] as char } else { '=' });
    }
    out
}

/// Encode RGB pixels in `[0, 1]` as an uncompressed 24-bit BMP.
pub fn bmp(width: usize, height: usize, pixels: &[Vec3]) -> Vec<u8> {
    let row = (width * 3).div_ceil(4) * 4;
    let size = 54 + row * height;
    let mut b = Vec::with_capacity(size);
    b.extend_from_slice(b"BM");
    b.extend_from_slice(&(size as u32).to_le_bytes());
    b.extend_from_slice(&[0; 4]);
    b.extend_from_slice(&54u32.to_le_bytes());
    b.extend_from_slice(&40u32.to_le_bytes());
    b.extend_from_slice(&(width as i32).to_le_bytes());
    b.extend_from_slice(&(-(height as i32)).to_le_bytes()); // top-down
    b.extend_from_slice(&1u16.to_le_bytes());
    b.extend_from_slice(&24u16.to_le_bytes());
    b.extend_from_slice(&[0; 24]);
    let q = |v: f64| (v.clamp(0.0, 1.0) * 255.0 + 0.5) as u8;
    for y in 0..height {
        for x in 0..width {
            let p = pixels[y * width + x];
            b.extend_from_slice(&[q(p[2]), q(p[1]), q(p[0])]);
        }
        b.resize(b.len() + row - width * 3, 0);
    }
    b
}

pub fn data_url(width: usize, height: usize, pixels: &[Vec3]) -> String {
    format!("data:image/bmp;base64,{}", base64(&bmp(width, height, pixels)))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn base64_known_values() {
        assert_eq!(base64(b""), "");
        assert_eq!(base64(b"f"), "Zg==");
        assert_eq!(base64(b"fo"), "Zm8=");
        assert_eq!(base64(b"foobar"), "Zm9vYmFy");
    }
    #[test]
    fn bmp_layout() {
        let b = bmp(3, 2, &[[1.0, 0.0, 0.0]; 6]);
        assert_eq!(&b[..2], b"BM");
        assert_eq!(b.len(), 54 + 12 * 2);
        assert_eq!(&b[54..57], &[0, 0, 255]); // BGR
    }
}
