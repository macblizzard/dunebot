//! A very small RFB (VNC) client — enough to take one frame and to send one event.
//!
//! The bot's computer has exactly two jobs that need the screen's pixels or its input queue, and
//! both are things noVNC does in the app: read a framebuffer, and put a pointer or a key into it.
//! Serving those from the daemon itself means the *host* can do them too — the thumbnail on a host
//! with no engine, and the `input` route an agent or a script uses to press a button — without a
//! screenshot binary (`import`, `scrot`) and without an X client library.
//!
//! So this speaks RFB 3.8 (and, minimally, 3.3) over a loopback TCP socket: version, security type
//! `None`, `ClientInit`, `ServerInit`, then either raw `FramebufferUpdate` reads or `PointerEvent` /
//! `KeyEvent` writes. That is the whole protocol surface used here; `SetPixelFormat` is never sent,
//! so the pixels arrive in the server's own format and are converted with the masks `ServerInit`
//! reported. Anything the server sends that is not asked for (Bell, ServerCutText, SetColourMap) is
//! read and dropped rather than treated as an error.
//!
//! It is deliberately blocking: callers run it on `spawn_blocking`. A display is a handful of these
//! a second at most, and a blocking socket with a read timeout is far easier to get right than a
//! state machine split across a select loop.

use std::io::{Read, Write};
use std::net::TcpStream;
use std::time::Duration;

/// How long a frame may take. A 1440×900 raw frame is 5 MB; a slow loopback is still far under this.
const FRAME_TIMEOUT: Duration = Duration::from_secs(10);

/// The one pixel format `ServerInit` described.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct PixelFormat {
    bytes_per_pixel: usize,
    big_endian: bool,
    true_colour: bool,
    red_max: u16,
    green_max: u16,
    blue_max: u16,
    red_shift: u8,
    green_shift: u8,
    blue_shift: u8,
}

/// One frame, already converted to 8-bit RGB (3 bytes per pixel, row-major).
#[derive(Clone, Debug)]
pub struct Frame {
    pub width: u16,
    pub height: u16,
    pub rgb: Vec<u8>,
}

impl Frame {
    /// A PNG of this frame. Real PNG (zlib IDAT, CRC per chunk) so the apps' `NSImage`/`UIImage`
    /// and a browser's `<img>` both read it without a decoder of ours in the path.
    pub fn png(&self) -> Vec<u8> {
        let w = self.width as usize;
        let h = self.height as usize;
        let mut raw = Vec::with_capacity((w * 3 + 1) * h);
        for row in 0..h {
            raw.push(0); // filter: none
            raw.extend_from_slice(&self.rgb[row * w * 3..(row + 1) * w * 3]);
        }
        let mut compressed = Vec::new();
        {
            let mut encoder =
                flate2::write::ZlibEncoder::new(&mut compressed, flate2::Compression::fast());
            let _ = encoder.write_all(&raw);
            let _ = encoder.finish();
        }
        let mut ihdr = Vec::with_capacity(13);
        ihdr.extend_from_slice(&(self.width as u32).to_be_bytes());
        ihdr.extend_from_slice(&(self.height as u32).to_be_bytes());
        ihdr.extend_from_slice(&[8, 2, 0, 0, 0]); // 8-bit RGB, deflate, no filter, no interlace
        let mut out = Vec::with_capacity(compressed.len() + 64);
        out.extend_from_slice(&[0x89, b'P', b'N', b'G', 0x0d, 0x0a, 0x1a, 0x0a]);
        chunk(&mut out, b"IHDR", &ihdr);
        chunk(&mut out, b"IDAT", &compressed);
        chunk(&mut out, b"IEND", &[]);
        out
    }

    /// The frame as a JPEG is not offered: encoding JPEG without a codec crate is a second encoder
    /// to get wrong, and every consumer of this data URL (Swift's `NSImage`, `UIImage`, browsers)
    /// reads PNG. `image/png` is what `thumbnail()` states.
    pub fn data_url(&self) -> String {
        format!(
            "data:image/png;base64,{}",
            base64::Engine::encode(&base64::engine::general_purpose::STANDARD, self.png())
        )
    }
}

fn chunk(out: &mut Vec<u8>, tag: &[u8; 4], data: &[u8]) {
    out.extend_from_slice(&(data.len() as u32).to_be_bytes());
    out.extend_from_slice(tag);
    out.extend_from_slice(data);
    let mut crc = 0xffff_ffffu32;
    for byte in tag.iter().chain(data.iter()) {
        crc ^= *byte as u32;
        for _ in 0..8 {
            crc = if crc & 1 != 0 { (crc >> 1) ^ 0xedb8_8320 } else { crc >> 1 };
        }
    }
    out.extend_from_slice(&(crc ^ 0xffff_ffff).to_be_bytes());
}

/// A handshaked connection. Holds the pixels' format so a capture can convert without a second
/// `ServerInit`.
pub struct Viewer {
    stream: TcpStream,
    format: PixelFormat,
    width: u16,
    height: u16,
}

fn read_exact(stream: &mut TcpStream, buffer: &mut [u8]) -> Result<(), String> {
    stream
        .read_exact(buffer)
        .map_err(|e| format!("the screen closed the connection: {e}"))
}

fn read_u16(stream: &mut TcpStream) -> Result<u16, String> {
    let mut buf = [0u8; 2];
    read_exact(stream, &mut buf)?;
    Ok(u16::from_be_bytes(buf))
}

fn read_u32(stream: &mut TcpStream) -> Result<u32, String> {
    let mut buf = [0u8; 4];
    read_exact(stream, &mut buf)?;
    Ok(u32::from_be_bytes(buf))
}

impl Viewer {
    /// Dial the screen and complete the handshake. No credential is sent: the display's RFB server
    /// is started with `-nopw` and bound to loopback, and it is reachable only from this process.
    pub fn connect(port: u16) -> Result<Self, String> {
        let mut stream = TcpStream::connect(("127.0.0.1", port))
            .map_err(|e| format!("the screen at 127.0.0.1:{port} is not answering: {e}"))?;
        let _ = stream.set_read_timeout(Some(FRAME_TIMEOUT));
        let _ = stream.set_write_timeout(Some(FRAME_TIMEOUT));
        let _ = stream.set_nodelay(true);

        let mut version = [0u8; 12];
        read_exact(&mut stream, &mut version)?;
        if &version[..4] != b"RFB " {
            return Err("the screen did not greet with RFB".to_string());
        }
        // Always answer 3.8: a 3.3 or 3.7 server accepts it and then speaks its own dialect, which
        // the two branches below already handle.
        stream
            .write_all(b"RFB 003.008\n")
            .map_err(|e| format!("the screen stopped reading: {e}"))?;

        let minor = &version[8..11];
        let legacy = minor == b"003";
        if legacy {
            // 3.3: a bare u32 security type follows.
            let kind = read_u32(&mut stream)?;
            if kind != 1 {
                return Err(format!("the screen asks for authentication (type {kind}); duned starts it with none"));
            }
        } else {
            let count = {
                let mut one = [0u8; 1];
                read_exact(&mut stream, &mut one)?;
                one[0]
            };
            let mut types = vec![0u8; count as usize];
            if count > 0 {
                read_exact(&mut stream, &mut types)?;
            }
            if !types.contains(&1) {
                let reason = if count == 0 {
                    let len = read_u32(&mut stream)? as usize;
                    let mut text = vec![0u8; len.min(512)];
                    read_exact(&mut stream, &mut text)?;
                    String::from_utf8_lossy(&text).trim().to_string()
                } else {
                    format!("security types {types:?}")
                };
                return Err(format!("the screen refused the connection: {reason}"));
            }
            stream
                .write_all(&[1])
                .map_err(|e| format!("the screen stopped reading: {e}"))?;
        }

        // SecurityResult. 3.3 sends it only for VNC auth, but x11vnc sends 0 for `None` in both
        // dialects, and a stray u32 of 0 would otherwise be read as the start of ServerInit — so it
        // is read here whenever the version is not 3.3-with-None.
        if !legacy {
            let result = read_u32(&mut stream)?;
            if result != 0 {
                let reason = match read_u32(&mut stream) {
                    Ok(len) => {
                        let mut text = vec![0u8; (len as usize).min(512)];
                        let _ = read_exact(&mut stream, &mut text);
                        String::from_utf8_lossy(&text).trim().to_string()
                    }
                    Err(_) => String::new(),
                };
                return Err(format!("the screen rejected the session ({result}) {reason}").trim().to_string());
            }
        }

        // ClientInit: shared, so the owner's viewer and a thumbnail can be on at the same time.
        stream
            .write_all(&[1])
            .map_err(|e| format!("the screen stopped reading: {e}"))?;

        let width = read_u16(&mut stream)?;
        let height = read_u16(&mut stream)?;
        let mut pf = [0u8; 16];
        read_exact(&mut stream, &mut pf)?;
        let name_len = read_u32(&mut stream)? as usize;
        if name_len > 0 {
            let mut name = vec![0u8; name_len.min(4096)];
            read_exact(&mut stream, &mut name)?;
        }
        let bytes_per_pixel = match pf[0] {
            8 | 16 | 32 => (pf[0] / 8) as usize,
            other => return Err(format!("the screen uses a {other}-bit pixel, which this client does not read")),
        };
        let format = PixelFormat {
            bytes_per_pixel,
            big_endian: pf[2] != 0,
            true_colour: pf[3] != 0,
            red_max: u16::from_be_bytes([pf[4], pf[5]]),
            green_max: u16::from_be_bytes([pf[6], pf[7]]),
            blue_max: u16::from_be_bytes([pf[8], pf[9]]),
            red_shift: pf[10],
            green_shift: pf[11],
            blue_shift: pf[12],
        };
        if !format.true_colour {
            return Err("the screen uses a colour map, which this client does not read".to_string());
        }
        Ok(Self { stream, format, width, height })
    }

    pub fn size(&self) -> (u16, u16) {
        (self.width, self.height)
    }

    /// One raw frame of the whole screen.
    pub fn capture(&mut self) -> Result<Frame, String> {
        // Encodings: raw only. Asking for one encoding we cannot decode is how a viewer ends up
        // reading 5 MB of ZRLE as if it were pixels.
        let mut set = Vec::with_capacity(8);
        set.push(2u8); // SetEncodings
        set.push(0); // padding
        set.extend_from_slice(&1u16.to_be_bytes());
        set.extend_from_slice(&0i32.to_be_bytes()); // Raw
        self.stream.write_all(&set).map_err(|e| format!("the screen stopped reading: {e}"))?;

        let mut request = Vec::with_capacity(10);
        request.push(3u8); // FramebufferUpdateRequest
        request.push(0); // incremental = no: a whole fresh frame
        request.extend_from_slice(&0u16.to_be_bytes());
        request.extend_from_slice(&0u16.to_be_bytes());
        request.extend_from_slice(&self.width.to_be_bytes());
        request.extend_from_slice(&self.height.to_be_bytes());
        self.stream.write_all(&request).map_err(|e| format!("the screen stopped reading: {e}"))?;

        let stride = self.width as usize * 3;
        let mut rgb = vec![0u8; stride * self.height as usize];
        loop {
            let mut kind = [0u8; 1];
            read_exact(&mut self.stream, &mut kind)?;
            match kind[0] {
                0 => {
                    let mut padding = [0u8; 1];
                    read_exact(&mut self.stream, &mut padding)?;
                    let rects = read_u16(&mut self.stream)?;
                    for _ in 0..rects {
                        let x = read_u16(&mut self.stream)? as usize;
                        let y = read_u16(&mut self.stream)? as usize;
                        let w = read_u16(&mut self.stream)? as usize;
                        let h = read_u16(&mut self.stream)? as usize;
                        let encoding = read_u32(&mut self.stream)?;
                        if encoding != 0 {
                            return Err(format!(
                                "the screen answered with encoding {encoding}, not raw pixels"
                            ));
                        }
                        let mut pixels = vec![0u8; w * h * self.format.bytes_per_pixel];
                        read_exact(&mut self.stream, &mut pixels)?;
                        self.blit(x, y, w, h, &pixels, &mut rgb, stride);
                    }
                    return Ok(Frame { width: self.width, height: self.height, rgb });
                }
                1 => {
                    // SetColourMapEntries: read and drop (we asked for true colour, but a server
                    // may send one anyway).
                    let mut head = [0u8; 5];
                    read_exact(&mut self.stream, &mut head)?;
                    let count = read_u16(&mut self.stream)? as usize;
                    let mut table = vec![0u8; count * 6];
                    read_exact(&mut self.stream, &mut table)?;
                }
                2 => continue, // Bell
                3 => {
                    // ServerCutText
                    let mut head = [0u8; 3];
                    read_exact(&mut self.stream, &mut head)?;
                    let len = read_u32(&mut self.stream)? as usize;
                    let mut text = vec![0u8; len.min(1 << 20)];
                    read_exact(&mut self.stream, &mut text)?;
                }
                other => return Err(format!("the screen sent message type {other}")),
            }
        }
    }

    /// Copy one rectangle of server pixels into the RGB canvas.
    fn blit(&self, x: usize, y: usize, w: usize, h: usize, pixels: &[u8], rgb: &mut [u8], stride: usize) {
        let step = self.format.bytes_per_pixel;
        let red_max = self.format.red_max.max(1) as u32;
        let green_max = self.format.green_max.max(1) as u32;
        let blue_max = self.format.blue_max.max(1) as u32;
        for row in 0..h {
            let target_row = y + row;
            if target_row >= self.height as usize {
                break;
            }
            for col in 0..w {
                if x + col >= self.width as usize {
                    break;
                }
                let offset = (row * w + col) * step;
                let chunk = &pixels[offset..offset + step];
                // Assemble the pixel in the server's byte order, then mask each channel out of it.
                let mut value: u32 = 0;
                for (index, byte) in chunk.iter().enumerate() {
                    let shift = if self.format.big_endian {
                        (step - 1 - index) * 8
                    } else {
                        index * 8
                    };
                    value |= (*byte as u32) << shift;
                }
                let red = ((value >> self.format.red_shift) & self.format.red_max as u32) * 255 / red_max;
                let green = ((value >> self.format.green_shift) & self.format.green_max as u32) * 255 / green_max;
                let blue = ((value >> self.format.blue_shift) & self.format.blue_max as u32) * 255 / blue_max;
                let at = target_row * stride + (x + col) * 3;
                rgb[at] = red as u8;
                rgb[at + 1] = green as u8;
                rgb[at + 2] = blue as u8;
            }
        }
    }

    /// `PointerEvent`: move to (x, y) with `buttons` held (bit 0 left, 1 middle, 2 right).
    ///
    /// A click is two calls: press, then release with a zero mask — that is what the protocol's
    /// button state *is*, and sending one event with the bit set leaves the button held down.
    pub fn pointer(&mut self, x: u16, y: u16, buttons: u8) -> Result<(), String> {
        let mut event = Vec::with_capacity(6);
        event.push(5u8);
        event.push(buttons);
        event.extend_from_slice(&x.to_be_bytes());
        event.extend_from_slice(&y.to_be_bytes());
        self.stream.write_all(&event).map_err(|e| format!("the screen would not take the pointer: {e}"))?;
        self.stream.flush().map_err(|e| format!("the screen would not take the pointer: {e}"))
    }

    /// `KeyEvent`: an X11 keysym, pressed or released.
    pub fn key(&mut self, keysym: u32, pressed: bool) -> Result<(), String> {
        let mut event = Vec::with_capacity(8);
        event.push(4u8);
        event.push(u8::from(pressed));
        event.extend_from_slice(&[0, 0]);
        event.extend_from_slice(&keysym.to_be_bytes());
        self.stream.write_all(&event).map_err(|e| format!("the screen would not take the key: {e}"))?;
        self.stream.flush().map_err(|e| format!("the screen would not take the key: {e}"))
    }
}

/// The X11 keysym for one ASCII character — the mapping the `input` route accepts as `text`.
///
/// Latin-1 is the identity for 0x20..=0x7e and 0xa0..=0xff; a control character or anything above
/// Latin-1 has no keysym this route invents, so it is refused by the caller rather than guessed.
pub fn keysym_for(text: &str) -> Option<u32> {
    let mut chars = text.chars();
    let ch = chars.next()?;
    if chars.next().is_some() {
        return None;
    }
    let code = ch as u32;
    match code {
        0x20..=0x7e | 0xa0..=0xff => Some(code),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::{keysym_for, Frame};

    #[test]
    fn ascii_and_latin1_are_their_own_keysyms() {
        assert_eq!(keysym_for("a"), Some(0x61));
        assert_eq!(keysym_for("A"), Some(0x41));
        assert_eq!(keysym_for("\r"), None);
        assert_eq!(keysym_for("ab"), None);
        assert_eq!(keysym_for("€"), None);
    }

    /// A PNG the apps can decode: signature, IHDR with the frame's own size, IDAT, IEND.
    #[test]
    fn a_frame_becomes_a_png_with_its_size_in_the_header() {
        let frame = Frame { width: 3, height: 2, rgb: vec![255u8; 3 * 2 * 3] };
        let png = frame.png();
        assert_eq!(&png[..8], &[0x89, b'P', b'N', b'G', 0x0d, 0x0a, 0x1a, 0x0a]);
        assert_eq!(&png[12..16], b"IHDR");
        assert_eq!(u32::from_be_bytes([png[16], png[17], png[18], png[19]]), 3);
        assert_eq!(u32::from_be_bytes([png[20], png[21], png[22], png[23]]), 2);
        assert_eq!(&png[24..26], &[8, 2]);
        // The last chunk is IEND: its zero length, its tag, then its CRC.
        let tail = &png[png.len() - 12..];
        assert_eq!(u32::from_be_bytes([tail[0], tail[1], tail[2], tail[3]]), 0);
        assert_eq!(&tail[4..8], b"IEND");
        assert!(frame.data_url().starts_with("data:image/png;base64,"));
    }
}
