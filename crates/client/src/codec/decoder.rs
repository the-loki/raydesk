use super::*;

pub struct Decoder {
    software: platform::Decoder,
    #[cfg(nvdec)]
    gpu: Option<nvdec::Session>,
    #[cfg(nvdec)]
    required: bool,
}

impl Decoder {
    pub fn new() -> Result<Self> {
        let choice = std::env::var("RAYDESK_DECODER").unwrap_or_default();
        let required = choice == "nvdec";
        #[cfg(not(nvdec))]
        ensure!(!required, "NVDEC support not built");
        #[cfg(nvdec)]
        let gpu = match choice.as_str() {
            "cpu" => None,
            "nvdec" => Some(nvdec::Session::open()?),
            _ => nvdec::Session::open().ok(),
        };
        Ok(Self {
            software: platform::Decoder::new()?,
            #[cfg(nvdec)]
            gpu,
            #[cfg(nvdec)]
            required,
        })
    }

    pub fn backend(&self) -> &'static str {
        #[cfg(nvdec)]
        if self.gpu.is_some() {
            return "NVDEC";
        }
        if cfg!(ffmpeg) { "FFmpeg" } else { "OpenH264" }
    }

    pub fn decode(&mut self, packet: &[u8]) -> Result<Option<Frame>> {
        self.decode_to_fit(packet, 0, 0)
    }

    pub fn decode_to_fit(
        &mut self,
        packet: &[u8],
        max_w: u32,
        max_h: u32,
    ) -> Result<Option<Frame>> {
        let room = Room {
            width: max_w,
            height: max_h,
            stretch: false,
        };
        Ok(self
            .decode_to_display(packet, room, &[])?
            .map(Captured::into_owned))
    }

    pub fn decode_to_display(
        &mut self,
        packet: &[u8],
        room: Room,
        buffers: &[DisplayBuffer],
    ) -> Result<Option<Captured>> {
        ensure!(
            !packet.is_empty() && packet.len() <= 8 << 20,
            "invalid video packet length"
        );
        #[cfg(nvdec)]
        if let Some(gpu) = &mut self.gpu {
            match gpu.decode_to_display(packet, room, buffers) {
                Ok(image) => return Ok(image),
                Err(e) if self.required => return Err(e),
                Err(e) => {
                    self.gpu = None;
                    eprintln!("{e}, switching to {}", self.backend());
                }
            }
            // An inter-frame picture cannot start a new reference chain.
            // Signal the receiver to request a keyframe if recovery needs one.
            let image = self.software.decode_to_display(packet, room, buffers)?;
            ensure!(image.is_some(), "decoder needs a keyframe");
            return Ok(image);
        }
        self.software.decode_to_display(packet, room, buffers)
    }
}
