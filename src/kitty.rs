use std::io::{Cursor, Write};

use base64::{engine::general_purpose::STANDARD as BASE64, Engine};
use crossterm::{cursor::MoveTo, execute};
use image::{ImageFormat, RgbaImage};
use ratatui::layout::Rect;

const IMAGE_IDS: [u32; 2] = [0x1777_9101, 0x1777_9102];

pub struct Renderer {
    buffer: usize,
    has_frame: bool,
}

impl Renderer {
    pub fn new() -> Self {
        Self {
            buffer: 0,
            has_frame: false,
        }
    }

    pub fn display(&mut self, frame: &RgbaImage, placement: Rect) -> std::io::Result<()> {
        let mut output = std::io::stdout().lock();
        self.display_to(frame, placement, &mut output)
    }

    pub fn display_png(&mut self, png: &[u8], placement: Rect) -> std::io::Result<()> {
        let mut output = std::io::stdout().lock();
        self.display_png_to(png, placement, &mut output)
    }

    fn display_to(
        &mut self,
        frame: &RgbaImage,
        placement: Rect,
        output: &mut impl Write,
    ) -> std::io::Result<()> {
        let mut png = Cursor::new(Vec::new());
        frame
            .write_to(&mut png, ImageFormat::Png)
            .map_err(std::io::Error::other)?;
        self.display_png_to(png.get_ref(), placement, output)
    }

    fn display_png_to(
        &mut self,
        png: &[u8],
        placement: Rect,
        output: &mut impl Write,
    ) -> std::io::Result<()> {
        let next = 1 - self.buffer;
        transmit(png, placement, IMAGE_IDS[next], output)?;
        // Chunk transfer has completed successfully, so the new placement is
        // complete before the old one is removed. Retaining both alternating
        // placements lets Kitty expose a stale tonearm pose.
        if self.has_frame {
            delete_to(IMAGE_IDS[self.buffer], output)?;
        }
        self.buffer = next;
        self.has_frame = true;
        Ok(())
    }
}

impl Default for Renderer {
    fn default() -> Self {
        Self::new()
    }
}

impl Drop for Renderer {
    fn drop(&mut self) {
        if self.has_frame {
            let _ = delete(IMAGE_IDS[self.buffer]);
        }
    }
}

fn transmit(
    png: &[u8],
    placement: Rect,
    image_id: u32,
    output: &mut impl Write,
) -> std::io::Result<()> {
    const RAW_CHUNK: usize = 3072;
    let chunks = png.chunks(RAW_CHUNK);
    let chunk_count = chunks.len();
    execute!(output, MoveTo(placement.x, placement.y))?;
    for (index, chunk) in chunks.enumerate() {
        let more = u8::from(index + 1 < chunk_count);
        let payload = BASE64.encode(chunk);
        if index == 0 {
            let constraint = if placement.x == 0 {
                format!("c={}", placement.width)
            } else {
                format!("r={}", placement.height)
            };
            write!(
                output,
                "\x1b_Ga=T,f=100,t=d,i={image_id},p=1,q=2,{constraint},C=1,z=-1,m={more};{payload}\x1b\\"
            )?;
        } else {
            write!(output, "\x1b_Gq=2,m={more};{payload}\x1b\\")?;
        }
    }
    output.flush()
}

fn delete(image_id: u32) -> std::io::Result<()> {
    let mut output = std::io::stdout().lock();
    delete_to(image_id, &mut output)
}

fn delete_to(image_id: u32, output: &mut impl Write) -> std::io::Result<()> {
    write!(output, "\x1b_Ga=d,d=i,i={image_id},q=2;\x1b\\")?;
    output.flush()
}

#[cfg(test)]
mod tests {
    use image::{Rgba, RgbaImage};
    use ratatui::layout::Rect;

    use super::{Renderer, IMAGE_IDS};

    #[test]
    fn complete_frames_use_distinct_buffers() {
        assert_ne!(IMAGE_IDS[0], IMAGE_IDS[1]);
    }

    #[test]
    fn publishing_a_complete_frame_removes_the_previous_placement() {
        let frame = RgbaImage::from_pixel(2, 2, Rgba([10, 20, 30, 255]));
        let placement = Rect::new(0, 0, 2, 2);
        let mut renderer = Renderer::new();
        renderer
            .display_to(&frame, placement, &mut Vec::new())
            .unwrap();
        let previous_id = IMAGE_IDS[renderer.buffer];
        let mut protocol = Vec::new();
        renderer
            .display_to(&frame, placement, &mut protocol)
            .unwrap();
        renderer.has_frame = false;
        let protocol = String::from_utf8(protocol).unwrap();
        assert!(
            protocol.contains(&format!("a=d,d=i,i={previous_id}")),
            "previous Kitty placement {previous_id} was retained"
        );
    }
}
