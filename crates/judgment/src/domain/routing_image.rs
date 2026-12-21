//! When a picture goes to Jev with the routing question, and which pictures Jev takes.
//!
//! On Jev 1.16 (two probes of 60 and 54 requests, 2026-12-19) a picture changed the route only
//! when the ask was written inside it: a vague prompt ("fix this") with a screenshot whose text
//! asked a hard question went to the strong model 6 of 6 times, while the same sketch with that
//! text covered, a deadlock graph and a CPU profile stayed on the mid model. Each picture costs
//! about 2,400 input tokens. So a picture is sent only with a short prompt that points at it,
//! where its words may be the whole ask, and only the first one that can be made to fit.
//! A picture larger than Jev takes, such as a Retina screenshot, is scaled down to fit first.

/// The picture formats Jev takes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ImageFormat {
    Png,
    Jpeg,
}

/// One picture ready to send with a routing question: within Jev's limits and Kael's
/// [`SENT_BYTES_MOST`]. How it is written on the wire is the transport's business.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RoutingImage {
    pub format: ImageFormat,
    pub bytes: Vec<u8>,
}

/// Jev's limits on one picture (TypeSafe's image guide, 2026-12-18): each side 280 to 1568
/// pixels, 78,400 to 2,458,624 pixels in all, and at most 16 MiB.
pub const SIDE_FEWEST: u32 = 280;
pub const SIDE_MOST: u32 = 1568;
pub const PIXELS_FEWEST: u64 = 78_400;
pub const PIXELS_MOST: u64 = 2_458_624;
pub const BYTES_MOST: u64 = 16 * 1024 * 1024;
/// Largest picture sent with a routing question, far under Jev's own limit: the upload and
/// Jev's answer share one 3-second wait (`JEV_TIMEOUT_MS`), and a turn whose judgment runs
/// out is not routed. 1 MiB is about 1.4 MB as base64, about a second on a 10 Mbit/s uplink.
/// A larger picture is re-encoded as a JPEG; a 1568-pixel screenshot comes out well under.
pub const SENT_BYTES_MOST: u64 = 1024 * 1024;

/// Most words a prompt may have and still be sent with its picture.
const WORDS_MOST: usize = 12;
/// A prompt this short is vague whatever its words ("help", "fix", "what now").
const WORDS_ALWAYS: usize = 4;
/// Words that point at something shown rather than say what it is.
const POINTING: [&str; 15] =
    ["this", "that", "these", "those", "here", "it", "above", "shown", "attached", "screenshot", "screen", "picture", "image", "pic", "see"];

/// Whether `prompt` is short and vague enough that a picture attached to it may hold the ask:
/// at most [`WORDS_MOST`] words, not counting `[image: …]` marks, and either at most
/// [`WORDS_ALWAYS`] or with a word that points at the picture. A prompt that says what it
/// wants is routed on its words alone.
pub fn points_at_picture(prompt: &str) -> bool {
    let words: Vec<String> = without_image_marks(prompt)
        .split_whitespace()
        .map(|w| w.trim_matches(|c: char| !c.is_alphanumeric()).to_lowercase())
        .filter(|w| !w.is_empty())
        .collect();
    if words.is_empty() || words.len() > WORDS_MOST {
        return false;
    }
    words.len() <= WORDS_ALWAYS || words.iter().any(|w| POINTING.contains(&w.as_str()) || w.strip_suffix("'s").or_else(|| w.strip_suffix("\u{2019}s")).is_some_and(|w| POINTING.contains(&w)))
}

/// `prompt` with each `[image: …]` mark left out: the mark names a file, not the ask.
fn without_image_marks(prompt: &str) -> String {
    let mut out = String::with_capacity(prompt.len());
    let mut rest = prompt;
    while let Some(at) = rest.find("[image: ") {
        out.push_str(&rest[..at]);
        match rest[at..].find(']') {
            Some(end) => rest = &rest[at + end + 1..],
            None => {
                rest = "";
            }
        }
    }
    out.push_str(rest);
    out
}

/// Why a picture was not sent.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LeftOut {
    /// Not a PNG or JPEG, or its size could not be read.
    NotPngOrJpeg,
    /// Outside Jev's limits on sides, pixels or bytes.
    OutsideLimits { width: u32, height: u32, bytes: u64 },
    /// Too small for Jev, or so long and thin that scaling it to fit leaves a side under
    /// [`SIDE_FEWEST`]: scaling down cannot fix it.
    CannotFit { width: u32, height: u32 },
    /// Too big to decode safely: over [`BYTES_MOST`], or over [`DECODED_PIXELS_MOST`] pixels.
    TooBigToShrink { width: u32, height: u32, bytes: u64 },
    /// The header was readable but the picture itself was not, or its shrunk copy was still
    /// over [`SENT_BYTES_MOST`].
    Unreadable,
}

/// Most pixels a picture may have to be decoded and shrunk: about 8K by 6K, enough for any
/// screenshot, while a picture claiming more (a decompression bomb, a photo of a poster) is
/// passed over rather than decoded into hundreds of megabytes.
pub const DECODED_PIXELS_MOST: u64 = 50_000_000;
/// Memory the decoder may use for one picture.
const DECODE_ALLOC_MOST: u64 = 256 * 1024 * 1024;
/// JPEG quality of a shrunk picture: text in a screenshot stays readable, and a 1568-pixel
/// copy stays well under [`SENT_BYTES_MOST`].
const SHRUNK_QUALITY: u8 = 85;

/// `data` as Jev takes it: as is when it fits, else scaled down (keeping its shape) until
/// each side is at most [`SIDE_MOST`], and sent as a JPEG. A picture that fits but is over
/// [`SENT_BYTES_MOST`] is re-encoded as a JPEG at its own size.
pub fn prepare(data: &[u8]) -> Result<RoutingImage, LeftOut> {
    let (format, width, height) = read_header(data).ok_or(LeftOut::NotPngOrJpeg)?;
    let bytes = data.len() as u64;
    if check(data).is_ok() && bytes <= SENT_BYTES_MOST {
        return Ok(RoutingImage { format, bytes: data.to_vec() });
    }
    let (to_width, to_height) = fitted(width, height).ok_or(LeftOut::CannotFit { width, height })?;
    if bytes > BYTES_MOST || u64::from(width) * u64::from(height) > DECODED_PIXELS_MOST {
        return Err(LeftOut::TooBigToShrink { width, height, bytes });
    }
    let jpeg = shrink(data, to_width, to_height).ok_or(LeftOut::Unreadable)?;
    if jpeg.len() as u64 > SENT_BYTES_MOST {
        return Err(LeftOut::Unreadable);
    }
    Ok(RoutingImage { format: ImageFormat::Jpeg, bytes: jpeg })
}

/// The size a `width` by `height` picture is sent at: the same when it fits Jev's sides, else
/// scaled down by one factor so the longer side is [`SIDE_MOST`], each side rounded to the
/// nearest pixel. `None` when a side is, or
/// would end up, under [`SIDE_FEWEST`]. Within those sides the pixel limits always hold,
/// since 280² and 1568² are exactly Jev's fewest and most pixels.
fn fitted(width: u32, height: u32) -> Option<(u32, u32)> {
    let longer = width.max(height);
    let (to_width, to_height) = if longer <= SIDE_MOST {
        (width, height)
    } else {
        let scale = |side: u32| ((u64::from(side) * u64::from(SIDE_MOST) + u64::from(longer) / 2) / u64::from(longer)) as u32;
        (scale(width), scale(height))
    };
    (to_width.min(to_height) >= SIDE_FEWEST).then_some((to_width, to_height))
}

/// `data` decoded, turned upright by its EXIF orientation, resized to fit `width` by `height`
/// (swapped when turning it upright swaps its sides) and encoded as a JPEG; `None` when it
/// cannot be decoded within [`DECODE_ALLOC_MOST`]. The copy carries no EXIF, so it must be
/// upright already: a phone photo stored sideways would otherwise reach Jev sideways.
fn shrink(data: &[u8], width: u32, height: u32) -> Option<Vec<u8>> {
    use image::ImageDecoder;
    let mut reader = image::ImageReader::new(std::io::Cursor::new(data)).with_guessed_format().ok()?;
    let mut limits = image::Limits::default();
    limits.max_alloc = Some(DECODE_ALLOC_MOST);
    reader.limits(limits);
    let mut decoder = reader.into_decoder().ok()?;
    let orientation = decoder.orientation().unwrap_or(image::metadata::Orientation::NoTransforms);
    let mut picture = image::DynamicImage::from_decoder(decoder).ok()?;
    picture.apply_orientation(orientation);
    let (width, height) = if picture.width() > picture.height() && width < height || picture.width() < picture.height() && width > height {
        (height, width)
    } else {
        (width, height)
    };
    let resized = if (picture.width(), picture.height()) == (width, height) {
        picture
    } else {
        picture.resize_exact(width, height, image::imageops::FilterType::Triangle)
    };
    let mut out = Vec::new();
    let encoder = image::codecs::jpeg::JpegEncoder::new_with_quality(&mut out, SHRUNK_QUALITY);
    image::DynamicImage::ImageRgb8(resized.to_rgb8()).write_with_encoder(encoder).ok()?;
    Some(out)
}

/// The format, width and height from the file's own header.
fn read_header(data: &[u8]) -> Option<(ImageFormat, u32, u32)> {
    png_size(data).map(|(w, h)| (ImageFormat::Png, w, h)).or_else(|| jpeg_size(data).map(|(w, h)| (ImageFormat::Jpeg, w, h)))
}

/// The format of `data` and whether Jev takes it, read from the file's own header.
pub fn check(data: &[u8]) -> Result<ImageFormat, LeftOut> {
    let (format, width, height) = read_header(data).ok_or(LeftOut::NotPngOrJpeg)?;
    let bytes = data.len() as u64;
    let pixels = u64::from(width) * u64::from(height);
    let sides = (SIDE_FEWEST..=SIDE_MOST).contains(&width) && (SIDE_FEWEST..=SIDE_MOST).contains(&height);
    if sides && (PIXELS_FEWEST..=PIXELS_MOST).contains(&pixels) && bytes <= BYTES_MOST {
        Ok(format)
    } else {
        Err(LeftOut::OutsideLimits { width, height, bytes })
    }
}

/// Width and height from a PNG's IHDR chunk.
fn png_size(data: &[u8]) -> Option<(u32, u32)> {
    if !data.starts_with(b"\x89PNG\r\n\x1a\n") || data.get(12..16)? != b"IHDR" {
        return None;
    }
    let width = u32::from_be_bytes(data.get(16..20)?.try_into().ok()?);
    let height = u32::from_be_bytes(data.get(20..24)?.try_into().ok()?);
    Some((width, height))
}

/// Width and height from a JPEG's first start-of-frame segment.
fn jpeg_size(data: &[u8]) -> Option<(u32, u32)> {
    if !data.starts_with(&[0xff, 0xd8]) {
        return None;
    }
    let mut at = 2;
    loop {
        while *data.get(at)? != 0xff {
            at += 1;
        }
        while *data.get(at)? == 0xff {
            at += 1;
        }
        let marker = *data.get(at)?;
        at += 1;
        if marker == 0xd8 || marker == 0x01 || (0xd0..=0xd7).contains(&marker) {
            continue;
        }
        if marker == 0xd9 || marker == 0xda {
            return None;
        }
        let len = usize::from(u16::from_be_bytes(data.get(at..at + 2)?.try_into().ok()?));
        let frame = matches!(marker, 0xc0..=0xcf) && !matches!(marker, 0xc4 | 0xc8 | 0xcc);
        if frame {
            let height = u16::from_be_bytes(data.get(at + 3..at + 5)?.try_into().ok()?);
            let width = u16::from_be_bytes(data.get(at + 5..at + 7)?.try_into().ok()?);
            return Some((u32::from(width), u32::from(height)));
        }
        if len < 2 {
            return None;
        }
        at += len;
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// The first bytes of a PNG `width` by `height`; enough for [`check`].
    pub(crate) fn png_head(width: u32, height: u32) -> Vec<u8> {
        let mut data = b"\x89PNG\r\n\x1a\n\x00\x00\x00\x0dIHDR".to_vec();
        data.extend_from_slice(&width.to_be_bytes());
        data.extend_from_slice(&height.to_be_bytes());
        data.extend_from_slice(&[8, 6, 0, 0, 0]);
        data
    }

    /// The first bytes of a JPEG `width` by `height`, with an APP0 segment before its frame.
    fn jpeg_head(width: u16, height: u16, marker: u8) -> Vec<u8> {
        let mut data = vec![0xff, 0xd8, 0xff, 0xe0, 0x00, 0x10];
        data.extend_from_slice(b"JFIF\0\x01\x01\0\0\x01\0\x01\0\0");
        data.extend_from_slice(&[0xff, marker, 0x00, 0x11, 0x08]);
        data.extend_from_slice(&height.to_be_bytes());
        data.extend_from_slice(&width.to_be_bytes());
        data.extend_from_slice(&[0x03, 0x01, 0x22, 0x00, 0x02, 0x11, 0x01, 0x03, 0x11, 0x01]);
        data
    }

    #[test]
    fn a_short_prompt_that_points_at_its_picture_sends_it() {
        for prompt in [
            "fix this",
            "fix this [image: /Users/r/Desktop/Screen Shot 2026-12-19.png]",
            "[image: /tmp/a.png] what is wrong here, and how should I fix it?",
            "what's this?",
            "help",
            "why",
            "see screenshot",
            "can you explain the error in the attached one",
            "Why does it look like THAT?",
            "it\u{2019}s broken again",
        ] {
            assert!(points_at_picture(prompt), "{prompt}");
        }
    }

    #[test]
    fn a_prompt_that_says_what_it_wants_is_routed_on_its_words() {
        for prompt in [
            "",
            "   ",
            "[image: /tmp/a.png]",
            "rename the helper to parse_header and update callers",
            "add a retry with backoff to the upload client",
            "this is a long prompt that explains in detail what the screenshot shows and what to change",
        ] {
            assert!(!points_at_picture(prompt), "{prompt}");
        }
    }

    #[test]
    fn an_unclosed_image_mark_drops_the_rest_rather_than_counting_a_path() {
        assert!(points_at_picture("fix this [image: /a/b c d e f g h i j k l m n o p"));
    }

    /// A real PNG `width` by `height`. `noisy` fills it with pixels that barely compress.
    fn real_png(width: u32, height: u32, noisy: bool) -> Vec<u8> {
        let mut seed = 0x2545_f491_u32;
        let picture = image::RgbImage::from_fn(width, height, |x, y| {
            if noisy {
                seed ^= seed << 13;
                seed ^= seed >> 17;
                seed ^= seed << 5;
                let [a, b, c, _] = seed.to_le_bytes();
                image::Rgb([a, b, c])
            } else {
                image::Rgb([(x % 251) as u8, (y % 241) as u8, 90])
            }
        });
        let mut out = std::io::Cursor::new(Vec::new());
        picture.write_to(&mut out, image::ImageFormat::Png).unwrap();
        out.into_inner()
    }

    /// The format and decoded size of what [`prepare`] sends for `data`, and whether Jev takes it.
    fn sent_as(data: &[u8]) -> (ImageFormat, (u32, u32), bool) {
        let sent = prepare(data).unwrap();
        let picture = image::load_from_memory(&sent.bytes).unwrap();
        (sent.format, (picture.width(), picture.height()), check(&sent.bytes).is_ok() && sent.bytes.len() as u64 <= SENT_BYTES_MOST)
    }

    /// A real JPEG `width` by `height`, its left half dark and its right half light, with an
    /// EXIF orientation when `orientation` is not 1.
    fn real_jpeg(width: u32, height: u32, orientation: u16) -> Vec<u8> {
        use image::ImageEncoder;
        let picture = image::RgbImage::from_fn(width, height, |x, _| if x < width / 2 { image::Rgb([20, 20, 20]) } else { image::Rgb([235, 235, 235]) });
        let mut out = Vec::new();
        let mut encoder = image::codecs::jpeg::JpegEncoder::new_with_quality(&mut out, 90);
        if orientation != 1 {
            let mut exif = b"II*\0\x08\0\0\0\x01\0\x12\x01\x03\0\x01\0\0\0".to_vec();
            exif.extend_from_slice(&orientation.to_le_bytes());
            exif.extend_from_slice(&[0, 0, 0, 0, 0, 0]);
            encoder.set_exif_metadata(exif).unwrap();
        }
        encoder.write_image(&picture, width, height, image::ExtendedColorType::Rgb8).unwrap();
        out
    }

    #[test]
    fn a_large_jpeg_is_scaled_down_and_turned_upright_by_its_exif_orientation() {
        assert_eq!(sent_as(&real_jpeg(2400, 1600, 1)), (ImageFormat::Jpeg, (1568, 1045), true));
        let sideways = real_jpeg(2400, 1600, 6);
        let sent = prepare(&sideways).unwrap();
        let picture = image::load_from_memory(&sent.bytes).unwrap().to_rgb8();
        assert_eq!((picture.width(), picture.height()), (1045, 1568), "stored landscape, shown portrait");
        let (top, bottom) = (picture.get_pixel(500, 100)[0], picture.get_pixel(500, 1450)[0]);
        assert!(top < 80 && bottom > 180, "orientation 6 turns it a quarter clockwise, so the dark left half ends on top: {top} {bottom}");
    }

    #[test]
    fn a_large_picture_keeps_its_shape_and_its_longer_side_becomes_1568() {
        assert_eq!(fitted(2880, 1800), Some((1568, 980)), "a Retina screenshot");
        assert_eq!(fitted(1800, 2880), Some((980, 1568)), "standing up");
        assert_eq!(fitted(1200, 720), Some((1200, 720)), "already fits");
        assert_eq!(fitted(1568, 1568), Some((1568, 1568)));
        assert_eq!(fitted(4000, 300), None, "so thin its short side would be 117");
        assert_eq!(fitted(1800, 300), None, "261 after scaling");
        assert_eq!(fitted(3136, 559), Some((1568, 280)), "279.5 rounds to 280");
        assert_eq!(fitted(200, 900), None, "too small to start with");
        assert_eq!(fitted(0, 0), None, "no pixels");
    }

    #[test]
    fn a_picture_that_fits_goes_as_is_and_a_large_one_is_scaled_down_to_a_jpeg() {
        let small = real_png(1200, 720, false);
        let sent = prepare(&small).unwrap();
        assert_eq!(sent, RoutingImage { format: ImageFormat::Png, bytes: small });

        assert_eq!(sent_as(&real_png(2000, 1250, false)), (ImageFormat::Jpeg, (1568, 980), true));
    }

    #[test]
    fn a_picture_that_fits_jev_but_is_too_heavy_to_send_is_reencoded_at_its_own_size() {
        let heavy = real_png(700, 600, true);
        assert!(heavy.len() as u64 > SENT_BYTES_MOST, "noise barely compresses: {} bytes", heavy.len());
        assert_eq!(sent_as(&heavy), (ImageFormat::Jpeg, (700, 600), true));
    }

    #[test]
    fn what_cannot_be_made_to_fit_or_safely_decoded_is_left_out() {
        assert_eq!(prepare(b"GIF89a"), Err(LeftOut::NotPngOrJpeg));
        assert_eq!(prepare(&png_head(200, 200)), Err(LeftOut::CannotFit { width: 200, height: 200 }));
        assert_eq!(prepare(&png_head(20_000, 20_000)), Err(LeftOut::TooBigToShrink { width: 20_000, height: 20_000, bytes: 29 }), "a bomb is not decoded");
        assert_eq!(prepare(&png_head(2000, 1250)), Err(LeftOut::Unreadable), "a header with no picture behind it");
        let mut cut = real_png(2000, 1250, false);
        cut.truncate(cut.len() / 2);
        assert_eq!(prepare(&cut), Err(LeftOut::Unreadable), "a file cut short");
    }

    #[test]
    fn png_and_jpeg_sizes_are_read_from_their_headers() {
        assert_eq!(png_size(&png_head(1200, 720)), Some((1200, 720)));
        assert_eq!(jpeg_size(&jpeg_head(1024, 768, 0xc0)), Some((1024, 768)));
        assert_eq!(jpeg_size(&jpeg_head(800, 600, 0xc2)), Some((800, 600)), "progressive JPEG");
        assert_eq!(jpeg_size(&jpeg_head(800, 600, 0xc4)), None, "a Huffman table is not a frame");
        assert_eq!(png_size(b"\x89PNG\r\n\x1a\n"), None, "cut short");
        assert_eq!(jpeg_size(&[0xff, 0xd8, 0xff]), None, "cut short");
        assert_eq!(jpeg_size(&[0xff, 0xd8, 0xff, 0xe0, 0x00, 0x00]), None, "a segment length under 2 cannot loop forever");
        let mut filled = jpeg_head(640, 480, 0xc0);
        filled.splice(2..2, [0xff, 0xff, 0xff, 0xd0]);
        assert_eq!(jpeg_size(&filled), Some((640, 480)), "fill bytes and a standalone restart marker are skipped");
    }

    #[test]
    fn jev_takes_png_and_jpeg_within_its_limits_only() {
        assert_eq!(check(&png_head(1200, 720)), Ok(ImageFormat::Png));
        assert_eq!(check(&jpeg_head(1568, 1568, 0xc0)), Ok(ImageFormat::Jpeg));
        assert_eq!(check(&png_head(280, 280)), Ok(ImageFormat::Png), "the smallest it takes");
        assert!(matches!(check(&png_head(2880, 1800)), Err(LeftOut::OutsideLimits { width: 2880, height: 1800, .. })), "a Retina screenshot");
        assert!(matches!(check(&png_head(279, 900)), Err(LeftOut::OutsideLimits { .. })));
        assert_eq!(check(&png_head(1568, 1568)), Ok(ImageFormat::Png), "the largest it takes: 2,458,624 pixels");
        assert!(matches!(check(&png_head(1569, 400)), Err(LeftOut::OutsideLimits { .. })));
        assert_eq!(check(b"GIF89a....."), Err(LeftOut::NotPngOrJpeg));
        assert_eq!(check(b""), Err(LeftOut::NotPngOrJpeg));
        assert_eq!(check(&png_head(0, 0)), Err(LeftOut::OutsideLimits { width: 0, height: 0, bytes: 29 }));
    }
}
