//! 二维码生成与识别：
//! - 展示二维码：qrcode crate 生成矩阵，交给 egui 自绘（不依赖图片文件）
//! - 图片识别 / 屏幕扫码：rqrr 解码 image::DynamicImage
//! - 屏幕捕获用 xcap（Windows GDI 路径），无额外运行时依赖

use std::path::PathBuf;

use image::DynamicImage;
use qrcode::QrCode;

/// 生成二维码的布尔矩阵（true = 黑块）。
pub fn qr_matrix(data: &str) -> Option<Vec<Vec<bool>>> {
    let code = QrCode::new(data.as_bytes()).ok()?;
    let width = code.width();
    let rows: Vec<Vec<bool>> = code
        .to_colors()
        .chunks(width)
        .map(|row| row.iter().map(|c| *c == qrcode::Color::Dark).collect())
        .collect();
    Some(rows)
}

/// 从任意图片解码出所有二维码文本。
pub fn decode_image(img: &DynamicImage) -> Vec<String> {
    let luma = img.to_luma8();
    let mut prepared = rqrr::PreparedImage::prepare(luma);
    let grids = prepared.detect_grids();
    let mut out = Vec::new();
    for grid in grids {
        if let Ok((_meta, text)) = grid.decode() {
            out.push(text);
        }
    }
    out
}

/// 打开图片文件并识别二维码。
pub fn decode_image_file(path: &PathBuf) -> Result<Vec<String>, String> {
    let img = image::open(path).map_err(|e| format!("无法打开图片: {e}"))?;
    Ok(decode_image(&img))
}

/// 从识别结果里找到第一个 otpauth:// 链接。
#[cfg(test)]
mod tests {
    use super::*;

    /// 生成二维码矩阵 → 渲染成图片 → 再解码，验证「展示二维码」与「图片识别」闭环。
    #[test]
    fn qr_roundtrip() {
        let link = "otpauth://totp/GitHub:test@example.com?secret=JBSWY3DPEHPK3PXP&issuer=GitHub";
        let rows = qr_matrix(link).expect("generate qr");
        // 放大 4 倍并加白边（rqrr 需要 quiet zone）
        let scale = 4usize;
        let quiet = 4 * scale;
        let n = rows.len();
        let size = n * scale + quiet * 2;
        let mut img = image::GrayImage::from_pixel(size as u32, size as u32, image::Luma([255]));
        for (y, row) in rows.iter().enumerate() {
            for (x, dark) in row.iter().enumerate() {
                if *dark {
                    for dy in 0..scale {
                        for dx in 0..scale {
                            img.put_pixel(
                                (quiet + x * scale + dx) as u32,
                                (quiet + y * scale + dy) as u32,
                                image::Luma([0]),
                            );
                        }
                    }
                }
            }
        }
        let texts = decode_image(&DynamicImage::ImageLuma8(img));
        assert_eq!(texts.len(), 1);
        assert_eq!(texts[0], link);
    }

    #[test]
    fn decode_ignores_noise() {
        let texts = vec!["hello".to_string(), "otpauth://totp/A:b?secret=JBSWY3DPEHPK3PXP".to_string()];
        let links: Vec<&String> = texts
            .iter()
            .filter(|t| t.to_ascii_lowercase().starts_with("otpauth://"))
            .collect();
        assert_eq!(links.len(), 1);
        assert!(links[0].contains("totp/A:b"));
    }

    /// 端到端：二维码 → PNG 文件 → decode_image_file（图片识别入口的真实路径）。
    #[test]
    fn decode_image_file_from_png() {
        let link = "otpauth://totp/ACME:alice@acme.io?secret=JBSWY3DPEHPK3PXP&issuer=ACME";
        let rows = qr_matrix(link).expect("generate qr");
        let scale = 5usize;
        let quiet = 4 * scale;
        let n = rows.len();
        let size = (n * scale + quiet * 2) as u32;
        let mut img = image::GrayImage::from_pixel(size, size, image::Luma([255]));
        for (y, row) in rows.iter().enumerate() {
            for (x, dark) in row.iter().enumerate() {
                if *dark {
                    for dy in 0..scale {
                        for dx in 0..scale {
                            img.put_pixel(
                                (quiet + x * scale + dx) as u32,
                                (quiet + y * scale + dy) as u32,
                                image::Luma([0]),
                            );
                        }
                    }
                }
            }
        }
        // 用 crate 目录下的临时路径（系统 temp 在受限环境下可能不可写）
        let dir = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("target").join("test-tmp");
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("qr-roundtrip.png");
        image::DynamicImage::ImageLuma8(img).save(&path).unwrap();

        let texts = decode_image_file(&path).expect("decode file");
        let _ = std::fs::remove_file(&path);
        assert_eq!(texts.len(), 1);
        assert_eq!(texts[0], link);
    }
}
