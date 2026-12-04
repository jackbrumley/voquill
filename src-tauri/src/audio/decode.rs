use std::io::Cursor;
use std::sync::LazyLock;

use anyhow::{bail, Context, Result};
use symphonia::core::codecs::audio::{
    well_known::CODEC_ID_OPUS, AudioDecoder, AudioDecoderOptions, CODEC_ID_NULL_AUDIO,
};
use symphonia::core::codecs::registry::CodecRegistry;
use symphonia::core::errors::Error as SymphoniaError;
use symphonia::core::formats::probe::Hint;
use symphonia::core::formats::{well_known::FORMAT_ID_OGG, FormatReader};
use symphonia::core::io::MediaSourceStream;
use symphonia_opus::OpusDecoder;

static CODECS: LazyLock<CodecRegistry> = LazyLock::new(|| {
    let mut registry = CodecRegistry::new();
    symphonia::default::register_enabled_codecs(&mut registry);
    registry.register_audio_decoder::<OpusDecoder>();
    registry
});

pub struct DecodedAudio {
    pub samples: Vec<f32>,
    pub sample_rate: u32,
    pub channels: usize,
}

fn audio_decoder(format: &dyn FormatReader) -> Result<(u32, Box<dyn AudioDecoder>, usize)> {
    let (track, params) = format
        .tracks()
        .iter()
        .filter_map(|track| Some((track, track.codec_params.as_ref()?.audio()?)))
        .find(|(_, params)| params.codec != CODEC_ID_NULL_AUDIO)
        .context("no audio track found in file")?;
    if params.codec == CODEC_ID_OPUS && format.format_info().format != FORMAT_ID_OGG {
        bail!("Opus audio must be in an Ogg container");
    }
    let decoder =
        CODECS.make_audio_decoder(params, &AudioDecoderOptions::default().gapless(false))?;
    Ok((track.id, decoder, track.delay.unwrap_or_default() as usize))
}

pub fn decode_compressed_audio(data: &[u8]) -> Result<DecodedAudio> {
    let stream = MediaSourceStream::new(Box::new(Cursor::new(data)), Default::default());
    let mut format = symphonia::default::get_probe().probe(
        &Hint::new(),
        stream,
        Default::default(),
        Default::default(),
    )?;
    let (mut track_id, mut decoder, mut pre_skip) = audio_decoder(format.as_ref())?;
    let mut audio_spec = None;
    let mut samples = Vec::new();
    let mut packet_samples = Vec::new();

    loop {
        let packet = match format.next_packet() {
            Ok(Some(packet)) => packet,
            Ok(None) => break,
            Err(SymphoniaError::ResetRequired) => {
                (track_id, decoder, pre_skip) = audio_decoder(format.as_ref())?;
                continue;
            }
            Err(error) => return Err(error.into()),
        };
        if packet.track_id != track_id {
            continue;
        }

        let is_opus = decoder.codec_params().codec == CODEC_ID_OPUS;
        match decoder.decode(&packet) {
            Ok(decoded) => {
                let spec = audio_spec.get_or_insert_with(|| decoded.spec().clone());
                if spec != decoded.spec() {
                    bail!("audio sample rate or channel layout changed within file");
                }

                // OpusDecoder returns every decoded frame. Symphonia exposes
                // Opus pre-skip on the track and final padding on the packet.
                if is_opus {
                    let start = pre_skip.max(packet.trim_start.get() as usize);
                    pre_skip = pre_skip.saturating_sub(decoded.frames());
                    let end = decoded
                        .frames()
                        .saturating_sub(packet.trim_end.get() as usize);
                    if start < end {
                        decoded
                            .slice(start..end)
                            .copy_to_vec_interleaved(&mut packet_samples);
                    } else {
                        continue;
                    }
                } else {
                    decoded.copy_to_vec_interleaved(&mut packet_samples);
                }
                samples.extend_from_slice(&packet_samples);
            }
            Err(SymphoniaError::DecodeError(error)) => {
                log::warn!("Skipping undecodable audio packet: {error}");
            }
            Err(SymphoniaError::ResetRequired) => decoder.reset(),
            Err(error) => return Err(error.into()),
        }
    }

    let spec = audio_spec
        .filter(|_| !samples.is_empty())
        .context("no audio samples could be decoded from file")?;
    Ok(DecodedAudio {
        samples,
        sample_rate: spec.rate(),
        channels: spec.channels().count(),
    })
}

#[cfg(test)]
mod tests {
    use super::decode_compressed_audio;
    use crate::audio::convert_audio_file_for_whisper;

    // Generated tones encoded with libopus. The stereo clip fits in one Ogg audio page.
    const MONO_OPUS: &[u8] = include_bytes!("fixtures/mono.opus");
    const SHORT_STEREO_OPUS: &[u8] = include_bytes!("fixtures/short-stereo.opus");

    #[test]
    fn opus_import_discards_encoder_delay_and_padding() {
        let mono = decode_compressed_audio(MONO_OPUS).unwrap();
        assert_eq!(mono.sample_rate, 48_000);
        assert_eq!(mono.channels, 1);
        assert_eq!(mono.samples.len(), 54_000);

        let stereo = decode_compressed_audio(SHORT_STEREO_OPUS).unwrap();
        assert_eq!(stereo.sample_rate, 48_000);
        assert_eq!(stereo.channels, 2);
        assert_eq!(stereo.samples.len(), 12_000);
        // The right channel starts at the peak of a cosine tone.
        assert!(stereo.samples[1] > 0.1);
    }

    #[test]
    fn opus_import_produces_transcription_wav() {
        let wav = convert_audio_file_for_whisper(SHORT_STEREO_OPUS).unwrap();
        let reader = hound::WavReader::new(std::io::Cursor::new(wav)).unwrap();
        assert_eq!(reader.spec().sample_rate, 16_000);
        assert_eq!(reader.spec().channels, 1);
        assert_eq!(reader.spec().bits_per_sample, 16);
        assert_eq!(reader.duration(), 2_000);
    }
}
