//! Visual-diff and image-probe harness tests.

use arrolio::error::ModelError;
use arrolio::harness::image_probe::{image_dimensions, image_mime};
use arrolio::harness::visual_diff::{
    compare_png_bytes, compare_rasters, diff_mask, diff_mask_png, RasterImage, VisualDiffOptions,
    MAX_SIDE,
};

fn solid_image(width: u32, height: u32, rgba: [u8; 4]) -> RasterImage {
    let mut pixels = Vec::with_capacity(width as usize * height as usize * 4);
    for _ in 0..(width as usize * height as usize) {
        pixels.extend_from_slice(&rgba);
    }
    RasterImage::new(width, height, pixels).expect("valid raster")
}

fn set_pixel(image: &RasterImage, x: u32, y: u32, rgba: [u8; 4]) -> RasterImage {
    let mut pixels = image.pixels().to_vec();
    let offset = (y as usize * image.width() as usize + x as usize) * 4;
    pixels[offset..offset + 4].copy_from_slice(&rgba);
    RasterImage::new(image.width(), image.height(), pixels).expect("valid raster")
}

fn encode_with_color(color: png::ColorType, width: u32, height: u32, data: &[u8]) -> Vec<u8> {
    let mut bytes = Vec::new();
    {
        let mut encoder = png::Encoder::new(&mut bytes, width, height);
        encoder.set_color(color);
        encoder.set_depth(png::BitDepth::Eight);
        let mut writer = encoder.write_header().expect("png header");
        writer.write_image_data(data).expect("png data");
    }
    bytes
}

#[test]
fn png_round_trip_and_deterministic_export() {
    let image = solid_image(3, 2, [10, 20, 30, 255]);
    let first = image.to_png_bytes().expect("PNG encodes");
    let second = image.to_png_bytes().expect("PNG encodes again");
    assert_eq!(first, second, "PNG export is deterministic");
    assert_eq!(image_mime(&first), "image/png");
    assert_eq!(image_dimensions(&first), Some((3, 2)));

    let decoded = RasterImage::from_png_bytes(&first).expect("PNG decodes");
    assert_eq!(decoded, image);

    // RGB, grayscale and grayscale-alpha PNGs expand to RGBA8.
    let rgb = encode_with_color(png::ColorType::Rgb, 2, 1, &[1, 2, 3, 4, 5, 6]);
    assert_eq!(
        RasterImage::from_png_bytes(&rgb)
            .expect("RGB decodes")
            .pixels(),
        &[1, 2, 3, 255, 4, 5, 6, 255]
    );
    let gray = encode_with_color(png::ColorType::Grayscale, 2, 1, &[7, 9]);
    assert_eq!(
        RasterImage::from_png_bytes(&gray)
            .expect("gray decodes")
            .pixels(),
        &[7, 7, 7, 255, 9, 9, 9, 255]
    );
    let gray_alpha = encode_with_color(png::ColorType::GrayscaleAlpha, 1, 1, &[8, 128]);
    assert_eq!(
        RasterImage::from_png_bytes(&gray_alpha)
            .expect("gray+alpha decodes")
            .pixels(),
        &[8, 8, 8, 128]
    );
}

#[test]
fn composites_and_gray_export() {
    let image = RasterImage::new(2, 1, vec![255, 0, 0, 128, 0, 0, 0, 0]).expect("raster");
    // Half-opaque red over white; fully transparent pixel becomes white.
    assert_eq!(image.to_rgb_on_white(), vec![255, 127, 127, 255, 255, 255]);
    let gray = image.to_gray();
    assert_eq!(gray.len(), 2);
    assert!(gray[1] == 255);
    assert!(gray[0] > 150 && gray[0] < 220);
}

#[test]
fn image_mime_and_dimension_probes() {
    assert_eq!(
        image_mime(&[0x89, b'P', b'N', b'G', 13, 10, 26, 10]),
        "image/png"
    );

    let jpeg = [
        0xFF, 0xD8, 0xFF, 0xC0, 0x00, 0x11, 0x08, 0x00, 0x10, 0x00, 0x20, 0x03, 0x01, 0x11, 0x00,
        0x02, 0x11, 0x01, 0x03, 0x11, 0x01, 0xFF, 0xD9,
    ];
    assert_eq!(image_mime(&jpeg), "image/jpeg");
    assert_eq!(image_dimensions(&jpeg), Some((32, 16)));

    let gif = [
        b'G', b'I', b'F', b'8', b'9', b'a', 0x40, 0x01, 0xC8, 0x00, 0x00,
    ];
    assert_eq!(image_mime(&gif), "image/gif");
    assert_eq!(image_dimensions(&gif), Some((320, 200)));

    let mut bmp = vec![0u8; 54];
    bmp[..2].copy_from_slice(b"BM");
    bmp[18..22].copy_from_slice(&64i32.to_le_bytes());
    bmp[22..26].copy_from_slice(&(-32i32).to_le_bytes());
    assert_eq!(image_mime(&bmp), "image/bmp");
    assert_eq!(image_dimensions(&bmp), Some((64, 32)));

    let mut vp8x = vec![0u8; 30];
    vp8x[..4].copy_from_slice(b"RIFF");
    vp8x[8..12].copy_from_slice(b"WEBP");
    vp8x[12..16].copy_from_slice(b"VP8X");
    vp8x[24..27].copy_from_slice(&[0x63, 0x00, 0x00]); // 100 - 1
    vp8x[27..30].copy_from_slice(&[0x31, 0x00, 0x00]); // 50 - 1
    assert_eq!(image_mime(&vp8x), "image/webp");
    assert_eq!(image_dimensions(&vp8x), Some((100, 50)));

    let mut vp8 = vec![0u8; 30];
    vp8[..4].copy_from_slice(b"RIFF");
    vp8[8..12].copy_from_slice(b"WEBP");
    vp8[12..16].copy_from_slice(b"VP8 ");
    vp8[23..26].copy_from_slice(&[0x9D, 0x01, 0x2A]);
    vp8[26..28].copy_from_slice(&123u16.to_le_bytes());
    vp8[28..30].copy_from_slice(&45u16.to_le_bytes());
    assert_eq!(image_dimensions(&vp8), Some((123, 45)));

    let mut vp8l = vec![0u8; 25];
    vp8l[..4].copy_from_slice(b"RIFF");
    vp8l[8..12].copy_from_slice(b"WEBP");
    vp8l[12..16].copy_from_slice(b"VP8L");
    vp8l[20] = 0x2F;
    let bits: u32 = (99 - 1) | ((50 - 1) << 14);
    vp8l[21..25].copy_from_slice(&bits.to_le_bytes());
    assert_eq!(image_dimensions(&vp8l), Some((99, 50)));

    assert_eq!(image_mime(b"II*\0rest"), "image/tiff");
    assert_eq!(image_mime(b"%PDF-1.7\n"), "application/pdf");
    assert_eq!(image_mime(b"%!PS-Adobe-3.0\n"), "application/postscript");
    assert_eq!(
        image_mime(b"<?xml version=\"1.0\"?><svg xmlns=\"http://www.w3.org/2000/svg\"/>"),
        "image/svg+xml"
    );
    assert_eq!(image_mime(b"plain bytes"), "application/octet-stream");
    assert_eq!(image_dimensions(b"plain bytes"), None);
    assert_eq!(image_dimensions(&jpeg[..10]), None);
    assert_eq!(image_dimensions(&gif[..8]), None);
    assert_eq!(image_dimensions(&vp8[..24]), None);
}

#[test]
fn compare_rasters_tolerance_and_diff_mask() {
    let base = solid_image(2, 2, [10, 20, 30, 255]);
    let identical = compare_rasters(&base, &base, VisualDiffOptions::default()).expect("compare");
    assert_eq!(identical.similarity, 1.0);
    assert_eq!(identical.differing_pixels, 0);
    assert_eq!(identical.mean_absolute_error, 0.0);
    assert_eq!(identical.max_channel_difference, 0);

    // Difference within tolerance still counts as a matching pixel.
    let within = set_pixel(&base, 0, 0, [20, 20, 30, 255]);
    let result = compare_rasters(
        &base,
        &within,
        VisualDiffOptions {
            channel_tolerance: 16,
        },
    )
    .expect("cmp");
    assert_eq!(result.similarity, 1.0);
    assert_eq!(result.max_channel_difference, 10);
    assert!(result.mean_absolute_error > 0.0);

    // Beyond tolerance counts as a differing pixel and turns the mask red.
    let beyond = set_pixel(&base, 1, 1, [200, 20, 30, 255]);
    let options = VisualDiffOptions {
        channel_tolerance: 16,
    };
    let result = compare_rasters(&base, &beyond, options).expect("compare");
    assert_eq!(result.differing_pixels, 1);
    assert_eq!(result.total_pixels, 4);
    assert!((result.similarity - 0.75).abs() < 1e-12);
    assert_eq!(result.max_channel_difference, 190);

    let mask = diff_mask(&base, &beyond, options).expect("mask");
    assert_eq!(mask.width(), 2);
    assert_eq!(mask.height(), 2);
    assert_eq!(&mask.pixels()[..4], &[255, 255, 255, 255]);
    assert_eq!(&mask.pixels()[12..16], &[255, 0, 0, 255]);

    // Deterministic PNG round-trip through the diff helpers.
    let base_png = base.to_png_bytes().expect("png");
    let beyond_png = beyond.to_png_bytes().expect("png");
    let via_png = compare_png_bytes(&base_png, &beyond_png, options).expect("compare png");
    assert_eq!(via_png, result);
    let mask_one = diff_mask_png(&base_png, &beyond_png, options).expect("mask png");
    let mask_two = diff_mask_png(&base_png, &beyond_png, options).expect("mask png again");
    assert_eq!(mask_one, mask_two, "diff mask PNG is deterministic");
    assert_eq!(
        RasterImage::from_png_bytes(&mask_one).expect("mask decodes"),
        mask
    );

    // Transparent pixels are compared as composited over white.
    let transparent = solid_image(1, 1, [12, 34, 56, 0]);
    let white = solid_image(1, 1, [255, 255, 255, 255]);
    let result = compare_rasters(
        &transparent,
        &white,
        VisualDiffOptions {
            channel_tolerance: 0,
        },
    )
    .expect("compare transparent");
    assert_eq!(result.max_channel_difference, 0);
}

#[test]
fn bounds_crops_and_typed_errors() {
    assert!(matches!(
        RasterImage::new(0, 1, vec![]),
        Err(ModelError::Validation(_))
    ));
    assert!(matches!(
        RasterImage::new(MAX_SIDE + 1, 1, vec![]),
        Err(ModelError::Validation(_))
    ));
    assert!(matches!(
        RasterImage::new(1, 1, vec![0; 3]),
        Err(ModelError::Validation(_))
    ));
    assert!(matches!(
        RasterImage::from_png_bytes(b"not a png"),
        Err(ModelError::Validation(_))
    ));

    let image = solid_image(3, 3, [5, 6, 7, 255]);
    let cropped = image.crop(1, 1, 2, 2).expect("crop");
    assert_eq!((cropped.width(), cropped.height()), (2, 2));
    assert!(matches!(
        image.crop(2, 0, 2, 1),
        Err(ModelError::Validation(_))
    ));
    assert!(matches!(
        image.crop(0, 0, 0, 1),
        Err(ModelError::Validation(_))
    ));

    let other = solid_image(2, 2, [5, 6, 7, 255]);
    assert!(matches!(
        compare_rasters(&image, &other, VisualDiffOptions::default()),
        Err(ModelError::Validation(_))
    ));
    assert!(matches!(
        diff_mask(&image, &other, VisualDiffOptions::default()),
        Err(ModelError::Validation(_))
    ));
}

#[test]
fn probes_never_panic_on_truncated_headers() {
    let jpeg = [
        0xFF, 0xD8, 0xFF, 0xC0, 0x00, 0x11, 0x08, 0x00, 0x10, 0x00, 0x20, 0x03, 0x01, 0x11, 0x00,
        0x02, 0x11, 0x01, 0x03, 0x11, 0x01, 0xFF, 0xD9,
    ];
    for length in 0..jpeg.len() {
        let _ = image_mime(&jpeg[..length]);
        let _ = image_dimensions(&jpeg[..length]);
    }
    let mut vp8x = vec![0u8; 30];
    vp8x[..4].copy_from_slice(b"RIFF");
    vp8x[8..12].copy_from_slice(b"WEBP");
    vp8x[12..16].copy_from_slice(b"VP8X");
    for length in 0..vp8x.len() {
        let _ = image_dimensions(&vp8x[..length]);
    }
    let mut gif = vec![0u8; 10];
    gif[..6].copy_from_slice(b"GIF89a");
    gif[6] = 1;
    gif[8] = 1;
    for length in 0..gif.len() {
        let _ = image_dimensions(&gif[..length]);
    }
}
