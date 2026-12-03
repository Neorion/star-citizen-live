//! Opus settings, the same family the browser's WebRTC uses for voice.

use crate::AudioError;
use gc_voice::api::SAMPLE_RATE;

/// Default encoder bitrate (bits per second).
pub const DEFAULT_BITRATE: i32 = 32_000;
/// Loss the encoder plans for; in-band FEC (forward error correction) only
/// adds redundancy when this is above zero.
pub const EXPECTED_LOSS_PERCENT: i32 = 10;
/// Largest Opus packet we produce or accept.
pub const MAX_PACKET: usize = 1275;

fn err(e: opus::Error) -> AudioError {
    AudioError::Codec(e.to_string())
}

/// 48 kHz mono VOIP encoder, `bitrate` bit/s, in-band FEC on.
pub fn new_encoder(bitrate: i32) -> Result<opus::Encoder, AudioError> {
    let mut enc = opus::Encoder::new(SAMPLE_RATE, opus::Channels::Mono, opus::Application::Voip)
        .map_err(err)?;
    enc.set_bitrate(opus::Bitrate::Bits(bitrate)).map_err(err)?;
    enc.set_inband_fec(true).map_err(err)?;
    enc.set_packet_loss_perc(EXPECTED_LOSS_PERCENT)
        .map_err(err)?;
    Ok(enc)
}

/// 48 kHz mono decoder.
pub fn new_decoder() -> Result<opus::Decoder, AudioError> {
    opus::Decoder::new(SAMPLE_RATE, opus::Channels::Mono).map_err(err)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn encoder_is_voip_32k_with_fec() {
        let mut enc = new_encoder(DEFAULT_BITRATE).unwrap();
        assert_eq!(enc.get_application().unwrap(), opus::Application::Voip);
        assert_eq!(enc.get_bitrate().unwrap(), opus::Bitrate::Bits(32_000));
        assert!(enc.get_inband_fec().unwrap());
        assert_eq!(enc.get_packet_loss_perc().unwrap(), EXPECTED_LOSS_PERCENT);
    }
}
