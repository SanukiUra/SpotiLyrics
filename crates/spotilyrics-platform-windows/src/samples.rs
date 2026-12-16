use spotilyrics_platform::{Error, Result};

#[derive(Clone, Copy)]
pub(super) struct Format {
    pub bits: u16,
    pub float: bool,
    pub channels: u16,
    pub rate: u32,
    pub frame_size: u16,
}
impl Format {
    pub fn validate(self) -> Result<Self> {
        if self.rate == 0
            || self.channels == 0
            || (self.float && self.bits != 32)
            || !matches!(self.bits, 16 | 24 | 32)
            || u32::from(self.channels) * u32::from(self.bits / 8) != u32::from(self.frame_size)
        {
            return Err(Error::Unsupported);
        }
        Ok(self)
    }
    fn sample(self, b: &[u8]) -> f32 {
        match (self.float, self.bits) {
            (true, 32) => {
                let s = f32::from_le_bytes(b.try_into().unwrap());
                if s.is_finite() { s.clamp(-1., 1.) } else { 0. }
            }
            (_, 16) => i16::from_le_bytes(b.try_into().unwrap()) as f32 / 32768.,
            (_, 24) => i32::from_le_bytes([0, b[0], b[1], b[2]]) as f32 / 2147483648.,
            (_, 32) => i32::from_le_bytes(b.try_into().unwrap()) as f32 / 2147483648.,
            _ => unreachable!(),
        }
    }
    pub fn mono(self, input: &[u8], out: &mut [f32]) {
        let channels = usize::from(self.channels);
        for (dst, frame) in out
            .iter_mut()
            .zip(input.chunks_exact(usize::from(self.frame_size)))
        {
            *dst = frame
                .chunks_exact(usize::from(self.bits / 8))
                .map(|b| self.sample(b))
                .sum::<f32>()
                / channels as f32;
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn pcm_and_float_are_signed_and_downmixed() {
        let stereo = Format {
            bits: 16,
            float: false,
            channels: 2,
            rate: 48000,
            frame_size: 4,
        };
        let mut out = [0.; 2];
        stereo
            .validate()
            .unwrap()
            .mono(&[0, 128, 0, 0, 0, 64, 0, 64], &mut out);
        assert_eq!(out, [-0.5, 0.5]);
        let mono = Format {
            bits: 24,
            channels: 1,
            frame_size: 3,
            ..stereo
        };
        mono.validate()
            .unwrap()
            .mono(&[0, 0, 128, 0, 0, 64], &mut out);
        assert_eq!(out, [-1., 0.5]);
        let float = Format {
            bits: 32,
            float: true,
            channels: 1,
            ..stereo
        };
        float.validate().unwrap().mono(
            &[f32::NAN.to_le_bytes(), 0.25_f32.to_le_bytes()].concat(),
            &mut out,
        );
        assert_eq!(out, [0., 0.25]);
        assert!(
            Format {
                frame_size: 3,
                ..float
            }
            .validate()
            .is_err()
        );
        assert!(
            Format {
                channels: 0,
                ..stereo
            }
            .validate()
            .is_err()
        );
    }
}
