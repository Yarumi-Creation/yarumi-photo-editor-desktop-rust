//! Moving pictures: GIF, animated WebP, numbered PNG files, sprite sheets, and video through an installed FFmpeg.

use image::codecs::{gif, png, webp};
use image::{Delay, ExtendedColorType, Frame, ImageEncoder, RgbaImage};
use std::io::{Cursor, Read, Write};
use std::path::Path;
use std::process::{Command, Stdio};

type Result<T> = std::result::Result<T, String>;

/// Frames are made one at a time, so a long film never has to fit into memory.
pub struct Movie<'a> {
    pub width: u32,
    pub height: u32,
    pub fps: f64,
    pub count: u32,
    /// Straight RGBA bytes in sRGB. Also the place to report progress, and to stop by returning an error.
    pub frame: &'a mut dyn FnMut(u32) -> Result<Vec<u8>>,
}

fn text(e: impl std::fmt::Display) -> String {
    e.to_string()
}

impl Movie<'_> {
    fn picture(&mut self, i: u32) -> Result<Vec<u8>> {
        let v = (self.frame)(i)?;
        if v.len() != self.width as usize * self.height as usize * 4 {
            return Err("A frame has the wrong size".into());
        }
        Ok(v)
    }
    /// How long a frame lasts in units of `per` a second. Rounding never adds up over the film.
    fn lasts(&self, i: u32, per: f64) -> u32 {
        let at = |i: u32| (i as f64 * per / self.fps).round();
        (at(i + 1) - at(i)).max(1.0) as u32
    }
}

/// At most 256 colours a frame and hundredths of a second, as the format has it.
pub fn write_gif(m: &mut Movie, looped: bool, out: impl Write) -> Result<()> {
    if m.width > 65535 || m.height > 65535 {
        return Err("GIF pictures can be at most 65535 pixels wide and high".into());
    }
    let mut e = gif::GifEncoder::new_with_speed(out, 10);
    if looped {
        e.set_repeat(gif::Repeat::Infinite).map_err(text)?;
    }
    for i in 0..m.count {
        let mut px = m.picture(i)?;
        // Transparency is all or nothing here.
        px.as_chunks_mut::<4>().0.iter_mut().for_each(|p| {
            if p[3] < 128 {
                p.fill(0);
            } else {
                p[3] = 255;
            }
        });
        let img = RgbaImage::from_raw(m.width, m.height, px).ok_or("A frame has the wrong size")?;
        let d = Delay::from_numer_denom_ms(m.lasts(i, 100.0) * 10, 1);
        e.encode_frame(Frame::from_parts(img, 0, 0, d)).map_err(text)?;
    }
    Ok(())
}

/// Lossless, with full transparency.
pub fn write_webp(m: &mut Movie, looped: bool) -> Result<Vec<u8>> {
    if m.width > 16384 || m.height > 16384 {
        return Err("WebP pictures can be at most 16384 pixels wide and high".into());
    }
    let three = |v: u32| v.to_le_bytes()[..3].to_vec();
    fn chunk(out: &mut Vec<u8>, id: &[u8; 4], body: &[u8]) {
        out.extend(id);
        out.extend((body.len() as u32).to_le_bytes());
        out.extend(body);
        if body.len() % 2 == 1 {
            out.push(0);
        }
    }
    let mut out = b"RIFF\0\0\0\0WEBP".to_vec();
    // Animated, with transparency.
    let size = [vec![0x12, 0, 0, 0], three(m.width - 1), three(m.height - 1)].concat();
    chunk(&mut out, b"VP8X", &size);
    let times: u16 = if looped { 0 } else { 1 };
    chunk(&mut out, b"ANIM", &[&[0; 4][..], &times.to_le_bytes()].concat());
    for i in 0..m.count {
        let px = m.picture(i)?;
        let mut one = Cursor::new(Vec::new());
        webp::WebPEncoder::new_lossless(&mut one)
            .write_image(&px, m.width, m.height, ExtendedColorType::Rgba8)
            .map_err(text)?;
        let one = one.into_inner();
        let data = find(&one, b"VP8L").ok_or("The WebP encoder gave something unexpected")?;
        // Replaces the frame before it instead of being laid over it.
        let mut body = [three(0), three(0), three(m.width - 1), three(m.height - 1)].concat();
        body.extend(three(m.lasts(i, 1000.0)));
        body.push(2);
        chunk(&mut body, b"VP8L", data);
        chunk(&mut out, b"ANMF", &body);
    }
    let len = u32::try_from(out.len() - 8).map_err(|_| "The animation is too large for WebP")?;
    out[4..8].copy_from_slice(&len.to_le_bytes());
    Ok(out)
}
fn find<'a>(riff: &'a [u8], id: &[u8; 4]) -> Option<&'a [u8]> {
    let mut at = 12;
    while let Some(head) = riff.get(at..at + 8) {
        let len = u32::from_le_bytes([head[4], head[5], head[6], head[7]]) as usize;
        let body = riff.get(at + 8..at + 8 + len)?;
        if &head[..4] == id {
            return Some(body);
        }
        at += 8 + len + len % 2;
    }
    None
}

pub fn write_png(w: u32, h: u32, rgba: &[u8]) -> Result<Vec<u8>> {
    let mut out = Cursor::new(Vec::new());
    png::PngEncoder::new(&mut out)
        .write_image(rgba, w, h, ExtendedColorType::Rgba8)
        .map_err(text)?;
    Ok(out.into_inner())
}

/// With 16 bits.
pub fn write_png16(r: &yarumi_document::Raster) -> Result<Vec<u8>> {
    let px: Vec<u8> = r
        .data
        .iter()
        .flat_map(|p| p.map(|v| (v.clamp(0.0, 1.0) * 65535.0 + 0.5) as u16))
        .flat_map(u16::to_ne_bytes)
        .collect();
    let mut out = Cursor::new(Vec::new());
    png::PngEncoder::new(&mut out)
        .write_image(&px, r.width, r.height, ExtendedColorType::Rgba16)
        .map_err(text)?;
    Ok(out.into_inner())
}

/// All frames in one picture, row by row, and where each lies as JSON.
pub fn sheet(m: &mut Movie, cols: u32, gap: u32) -> Result<(u32, u32, Vec<u8>, String)> {
    let cols = cols.clamp(1, m.count.max(1));
    let rows = m.count.div_ceil(cols).max(1);
    let (sw, sh) = (m.width as u64 + gap as u64, m.height as u64 + gap as u64);
    let (w, h) = (cols as u64 * sw - gap as u64, rows as u64 * sh - gap as u64);
    if w > 65536 || h > 65536 || w * h > 1 << 29 {
        return Err("The sheet would be too large. Use more columns, fewer frames or a smaller size".into());
    }
    let mut out = vec![0u8; (w * h * 4) as usize];
    let mut list = Vec::new();
    for i in 0..m.count {
        let px = m.picture(i)?;
        let (x, y) = ((i % cols) as u64 * sw, (i / cols) as u64 * sh);
        for (row, line) in px.chunks_exact(m.width as usize * 4).enumerate() {
            let at = ((y + row as u64) * w + x) as usize * 4;
            out[at..at + line.len()].copy_from_slice(line);
        }
        list.push(format!(
            "    {{ \"frame\": {i}, \"x\": {x}, \"y\": {y}, \"w\": {}, \"h\": {}, \"ms\": {} }}",
            m.width,
            m.height,
            m.lasts(i, 1000.0)
        ));
    }
    let json = format!(
        "{{\n  \"width\": {w},\n  \"height\": {h},\n  \"fps\": {},\n  \"frames\": [\n{}\n  ]\n}}\n",
        m.fps,
        list.join(",\n")
    );
    Ok((w as u32, h as u32, out, json))
}

pub fn has_ffmpeg() -> bool {
    quiet("ffmpeg")
        .arg("-version")
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .is_ok_and(|s| s.success())
}
fn quiet(program: &str) -> Command {
    #[allow(unused_mut)]
    let mut c = Command::new(program);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        // No console window flashing up.
        c.creation_flags(0x0800_0000);
    }
    c
}

/// MP4 or WebM by the file's ending. Transparent parts become `matte` in MP4 and stay in WebM.
pub fn video(m: &mut Movie, path: &Path, matte: [u8; 3]) -> Result<()> {
    let webm = path.extension().is_some_and(|e| e.eq_ignore_ascii_case("webm"));
    let part = path.with_extension(if webm { "part.webm" } else { "part.mp4" });
    let mut c = quiet("ffmpeg");
    c.args([
        "-hide_banner",
        "-loglevel",
        "error",
        "-y",
        "-f",
        "rawvideo",
        "-pix_fmt",
        "rgba",
    ])
    .args(["-s", &format!("{}x{}", m.width, m.height)])
    .args(["-r", &m.fps.to_string(), "-i", "-", "-an"])
    // These codecs want even sizes; the colours are those of HD video.
    .args([
        "-vf",
        "pad=ceil(iw/2)*2:ceil(ih/2)*2,scale=out_color_matrix=bt709:out_range=tv",
    ])
    .args([
        "-colorspace",
        "bt709",
        "-color_primaries",
        "bt709",
        "-color_trc",
        "iec61966-2-1",
    ]);
    if webm {
        c.args([
            "-c:v",
            "libvpx-vp9",
            "-crf",
            "20",
            "-b:v",
            "0",
            "-pix_fmt",
            "yuva420p",
            "-row-mt",
            "1",
        ]);
    } else {
        c.args([
            "-c:v", "libx264", "-crf", "16", "-preset", "medium", "-pix_fmt", "yuv420p",
        ])
        .args(["-movflags", "+faststart"]);
    }
    let mut child = c
        .arg(&part)
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| format!("FFmpeg could not be started ({e}). Install it and make sure it is on the PATH"))?;
    let mut err = child.stderr.take();
    // Read aside, or a talkative FFmpeg would block on a full pipe.
    let said = std::thread::spawn(move || {
        let mut t = String::new();
        if let Some(e) = &mut err {
            let _ = e.read_to_string(&mut t);
        }
        t
    });
    let mut go = || -> Result<()> {
        let mut pipe = child.stdin.take().ok_or("FFmpeg does not listen")?;
        for i in 0..m.count {
            let mut px = m.picture(i)?;
            if !webm {
                for p in px.as_chunks_mut::<4>().0 {
                    let a = p[3] as u32;
                    (0..3).for_each(|k| p[k] = ((p[k] as u32 * a + matte[k] as u32 * (255 - a) + 127) / 255) as u8);
                    p[3] = 255;
                }
            }
            if pipe.write_all(&px).is_err() {
                // FFmpeg gave up; its own words say why.
                break;
            }
        }
        Ok(())
    };
    let fed = go();
    if fed.is_err() {
        let _ = child.kill();
    }
    let status = child.wait().map_err(text)?;
    let said = said.join().unwrap_or_default();
    let done = fed.and_then(|()| {
        if status.success() {
            std::fs::rename(&part, path).map_err(text)
        } else {
            Err(format!("FFmpeg could not make the video: {}", said.trim()))
        }
    });
    if done.is_err() {
        let _ = std::fs::remove_file(&part);
    }
    done
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::AnimationDecoder;

    /// A white square walking right on transparent ground.
    fn walk(i: u32) -> Vec<u8> {
        (0..40 * 30)
            .flat_map(|k| {
                let on = k % 40 / 8 == i && k / 40 < 8;
                if on { [255, 255, 255, 255] } else { [0; 4] }
            })
            .collect()
    }
    fn movie(f: &mut dyn FnMut(u32) -> Result<Vec<u8>>) -> Movie<'_> {
        Movie {
            width: 40,
            height: 30,
            fps: 12.0,
            count: 5,
            frame: f,
        }
    }

    #[test]
    fn animations_keep_frames_and_times() {
        let mut f = |i| Ok(walk(i));
        let mut gif = Vec::new();
        write_gif(&mut movie(&mut f), true, &mut gif).unwrap();
        let webp = write_webp(&mut movie(&mut f), true).unwrap();
        let g = image::codecs::gif::GifDecoder::new(Cursor::new(gif))
            .unwrap()
            .into_frames();
        let w = image::codecs::webp::WebPDecoder::new(Cursor::new(webp))
            .unwrap()
            .into_frames();
        for (name, frames, total) in [("gif", g, 420), ("webp", w, 417)] {
            let v = frames.collect_frames().unwrap();
            assert_eq!(v.len(), 5, "{name}");
            for (i, f) in v.iter().enumerate() {
                assert_eq!(f.buffer().as_raw(), &walk(i as u32), "{name} frame {i}");
            }
            let ms: u32 = v.iter().map(|f| f.delay().numer_denom_ms()).map(|(n, d)| n / d).sum();
            assert_eq!(ms, total, "{name}");
        }
    }

    #[test]
    fn sheets_say_where_every_frame_is() {
        let mut f = |i| Ok(walk(i));
        let (w, h, px, json) = sheet(&mut movie(&mut f), 3, 2).unwrap();
        assert_eq!((w, h), (124, 62));
        // Frame 4 lies in the second row and column; its square begins at 32.
        assert_eq!(px[((32 * 124 + 42 + 33) * 4) as usize], 255);
        assert!(json.contains("\"frame\": 4, \"x\": 42, \"y\": 32"), "{json}");
        let mut bad = |_| Err("Stopped".to_string());
        assert_eq!(sheet(&mut movie(&mut bad), 3, 0).unwrap_err(), "Stopped");
    }

    #[test]
    fn video_has_every_frame() {
        if !has_ffmpeg() {
            eprintln!("skipped: FFmpeg is not installed");
            return;
        }
        let dir = tempfile::tempdir().unwrap();
        for name in ["a.mp4", "a.webm"] {
            let p = dir.path().join(name);
            let mut f = |i| Ok(walk(i));
            video(&mut movie(&mut f), &p, [0; 3]).unwrap();
            let out = quiet("ffmpeg")
                .args(["-loglevel", "error", "-i"])
                .arg(&p)
                .args(["-f", "rawvideo", "-pix_fmt", "gray", "-"])
                .output()
                .unwrap();
            assert_eq!(out.stdout.len(), 5 * 40 * 30, "{name}");
            for i in 0..5 {
                let at = |x: usize| out.stdout[i * 1200 + 4 * 40 + x];
                assert!(at(i * 8 + 4) > 200 && at((i * 8 + 20) % 40) < 60, "{name} frame {i}");
            }
            let mut stop = |i| {
                if i == 2 {
                    Err("Stopped".to_string())
                } else {
                    Ok(walk(i))
                }
            };
            let q = dir.path().join(format!("b-{name}"));
            assert_eq!(video(&mut movie(&mut stop), &q, [0; 3]).unwrap_err(), "Stopped");
            assert!(!q.exists());
        }
        assert_eq!(
            std::fs::read_dir(dir.path()).unwrap().count(),
            2,
            "nothing half done is left"
        );
    }
}
