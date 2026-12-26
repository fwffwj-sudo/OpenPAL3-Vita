extern crate hound;

use super::Decoder;
use hound::WavReader;
use std::io::Cursor;
use std::iter::Iterator;

pub struct WavDecoder {
    decoder: WavReader<Cursor<Vec<u8>>>,
}

impl Decoder for WavDecoder {
    fn fetch_samples(&mut self) -> anyhow::Result<Option<super::Samples>> {
        let samples = self
            .decoder
            .samples()
            .take(1024)
            .collect::<Result<Vec<i16>, hound::Error>>()?;
        if samples.len() == 0 {
            Ok(None)
        } else {
            Ok(Some(super::Samples {
                data: samples,
                sample_rate: self.decoder.spec().sample_rate as i32,
                channels: self.decoder.spec().channels as usize,
            }))
        }
    }

    fn reset(&mut self) {
        self.decoder.seek(0).unwrap();
    }
}

impl WavDecoder {
    pub fn new(data: Vec<u8>) -> Self {
        Self::try_new(data).unwrap()
    }

    pub(crate) fn try_new(data: Vec<u8>) -> std::io::Result<Self> {
        let decoder = WavReader::new(Cursor::new(data)).map_err(invalid_wav)?;
        Ok(Self { decoder })
    }

    /// Decode one small cue and leave the stream ready for looping or fallback.
    pub(crate) fn short_pcm(&mut self) -> std::io::Result<Option<super::Samples>> {
        let spec = self.decoder.spec();
        if spec.bits_per_sample != 16
            || spec.sample_format != hound::SampleFormat::Int
            || !matches!(spec.channels, 1 | 2)
            || self.decoder.len() == 0
            || self.decoder.len() > 65536
        {
            return Ok(None);
        }
        let data = self
            .decoder
            .samples::<i16>()
            .collect::<Result<_, _>>()
            .map_err(invalid_wav)?;
        self.decoder.seek(0)?;
        Ok(Some(super::Samples {
            data,
            sample_rate: spec.sample_rate as i32,
            channels: spec.channels.into(),
        }))
    }
}

fn invalid_wav(error: hound::Error) -> std::io::Error {
    std::io::Error::new(std::io::ErrorKind::InvalidData, error)
}
