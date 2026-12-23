mod direct;
mod google_cloud;
mod local;

pub(super) use direct::{CHANNEL_SPLIT_METADATA_KEY, run_direct_batch_for_adapter_kind};
pub(super) use local::{
    ChannelCollapse, ResampledChannelFile, resample_audio_to_channel_files_until,
    resample_audio_to_channel_files_with,
};

#[cfg(test)]
use super::upload::segment_plan;
#[cfg(test)]
use direct::{
    DIRECT_BATCH_TIMEOUT_CEILING, DIRECT_BATCH_TIMEOUT_FLOOR, RATE_LIMIT_BASE_DELAY,
    RATE_LIMIT_MAX_DELAY, direct_batch_timeout_for_audio, merge_channel_responses,
    merge_segment_responses, prepare_grail_batch_upload, rate_limit_retry_delay,
    run_channel_split_batch, run_direct_batch, run_direct_batch_with_timeout,
    uploads_channels_separately,
};
#[cfg(test)]
use local::{LOCAL_BATCH_CANCELLED, MAX_LOCAL_BATCH_CHANNELS, resample_audio_to_channel_files};

#[cfg(test)]
mod tests;
