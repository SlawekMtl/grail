use std::io::BufWriter;
use std::path::Path;

use grail_audio_utils::Source;
use grail_transcribe_core::TARGET_SAMPLE_RATE;

pub(super) const MAX_LOCAL_BATCH_CHANNELS: usize = 8;
const SILENT_CHANNEL_MAX_PEAK: f32 = 0.0001;
pub(super) const LOCAL_BATCH_CANCELLED: &str = "Local transcription was cancelled.";

#[derive(Debug)]
pub(in crate::batch) struct ResampledChannelFile {
    pub(in crate::batch) file: tempfile::NamedTempFile,
    pub(in crate::batch) peak_amplitude: f32,
}

impl ResampledChannelFile {
    pub(in crate::batch) fn is_digital_silence(&self) -> bool {
        self.peak_amplitude < SILENT_CHANNEL_MAX_PEAK
    }
}

#[cfg(test)]
pub(super) fn resample_audio_to_channel_files<S>(
    source_path: &str,
    source: S,
) -> std::result::Result<Vec<ResampledChannelFile>, String>
where
    S: Source,
{
    resample_audio_to_channel_files_until(source_path, source, || false)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(in crate::batch) enum ChannelCollapse {
    MeanDifference,
    Identical,
}

pub(in crate::batch) fn resample_audio_to_channel_files_until<S, F>(
    source_path: &str,
    source: S,
    is_cancelled: F,
) -> std::result::Result<Vec<ResampledChannelFile>, String>
where
    S: Source,
    F: FnMut() -> bool,
{
    resample_audio_to_channel_files_with(
        source_path,
        source,
        is_cancelled,
        ChannelCollapse::MeanDifference,
    )
}

pub(in crate::batch) fn resample_audio_to_channel_files_with<S, F>(
    source_path: &str,
    source: S,
    mut is_cancelled: F,
    collapse: ChannelCollapse,
) -> std::result::Result<Vec<ResampledChannelFile>, String>
where
    S: Source,
    F: FnMut() -> bool,
{
    if is_cancelled() {
        return Err(LOCAL_BATCH_CANCELLED.to_string());
    }

    let channel_count = u16::from(source.channels()) as usize;
    if channel_count > MAX_LOCAL_BATCH_CHANNELS {
        return Err(format!(
            "Local transcription supports at most {MAX_LOCAL_BATCH_CHANNELS} audio channels; the recording declares {channel_count}."
        ));
    }
    let parent = Path::new(source_path).parent();
    let mut files = (0..channel_count)
        .map(|_| create_channel_tempfile(parent))
        .collect::<std::io::Result<Vec<_>>>()
        .map_err(|e| e.to_string())?;
    let spec = hound::WavSpec {
        channels: 1,
        sample_rate: TARGET_SAMPLE_RATE,
        bits_per_sample: 32,
        sample_format: hound::SampleFormat::Float,
    };
    let mut writers = files
        .iter()
        .map(|file| {
            file.reopen()
                .map(BufWriter::new)
                .map_err(grail_audio_utils::Error::from)
                .and_then(|file| hound::WavWriter::new(file, spec).map_err(Into::into))
        })
        .collect::<Result<Vec<_>, _>>()
        .map_err(|e: grail_audio_utils::Error| e.to_string())?;
    let mut stereo_difference = 0.0f64;
    let mut stereo_samples = 0usize;
    let mut peaks = vec![0.0f32; channel_count];

    grail_audio_utils::for_each_resampled_channel_block::<_, grail_audio_utils::Error>(
        source,
        TARGET_SAMPLE_RATE,
        |channels| {
            if is_cancelled() {
                return Err(std::io::Error::other(LOCAL_BATCH_CANCELLED).into());
            }
            for ((writer, peak), channel) in writers.iter_mut().zip(&mut peaks).zip(channels) {
                for sample in *channel {
                    writer.write_sample(*sample)?;
                    *peak = peak.max(sample.abs());
                }
            }
            if channels.len() == 2 {
                stereo_difference += channels[0]
                    .iter()
                    .zip(channels[1])
                    .map(|(left, right)| f64::from((left - right).abs()))
                    .sum::<f64>();
                stereo_samples += channels[0].len().min(channels[1].len());
            }
            Ok(())
        },
    )
    .map_err(|e| e.to_string())?;

    for writer in writers {
        writer.finalize().map_err(|e| e.to_string())?;
    }

    if is_cancelled() {
        return Err(LOCAL_BATCH_CANCELLED.to_string());
    }

    let collapsible = match collapse {
        ChannelCollapse::MeanDifference => {
            stereo_samples > 0 && stereo_difference / (stereo_samples as f64) < 0.0005
        }
        ChannelCollapse::Identical => stereo_samples > 0 && stereo_difference == 0.0,
    };
    if files.len() == 2 && collapsible {
        files.truncate(1);
    }

    Ok(files
        .into_iter()
        .zip(peaks)
        .map(|(file, peak_amplitude)| ResampledChannelFile {
            file,
            peak_amplitude,
        })
        .collect())
}

fn create_channel_tempfile(parent: Option<&Path>) -> std::io::Result<tempfile::NamedTempFile> {
    if let Some(parent) = parent
        && crate::batch::upload::is_recovery_directory(parent)
    {
        return tempfile::Builder::new()
            .prefix(crate::batch::upload::CHANNEL_FILE_PREFIX)
            .suffix(".wav")
            .tempfile_in(parent);
    }
    let in_parent = parent.and_then(|parent| {
        tempfile::Builder::new()
            .prefix(crate::batch::upload::CHANNEL_FILE_PREFIX)
            .suffix(".wav")
            .tempfile_in(parent)
            .ok()
    });
    match in_parent {
        Some(file) => Ok(file),
        None => tempfile::Builder::new()
            .prefix(crate::batch::upload::CHANNEL_FILE_PREFIX)
            .suffix(".wav")
            .tempfile(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recovery_channel_files_never_fall_back_outside_the_capture_directory() {
        let root = tempfile::tempdir().unwrap();
        let recovery = root.path().join("audio-recovery");
        std::fs::create_dir(&recovery).unwrap();
        let file = create_channel_tempfile(Some(&recovery)).unwrap();
        assert!(file.path().starts_with(&recovery));
        std::fs::remove_dir_all(&recovery).unwrap();
        assert!(create_channel_tempfile(Some(&recovery)).is_err());
    }
}
