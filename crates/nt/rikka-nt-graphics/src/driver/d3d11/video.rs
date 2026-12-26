use std::sync::OnceLock;

use rikka_nt_abi::NtStatus;
use rikka_nt_kernel::subsystem::driver_functions;

use super::calls::{Owner, object_size};
use super::table::table;
use super::{decoder, function_table, processor, result};
use crate::driver::fields::{read_table, write_table};

pub(super) fn retrieve(
    owner: Owner,
    number: u32,
    _len: u64,
    parameters: u64,
    _output_len: u64,
    _output: u64,
) -> u32 {
    const VIDEO: [u32; 3] = [2, 3, 5];
    if !VIDEO.contains(&number) || owner.get().is_none() {
        return result::INVALID_ARGUMENT;
    }
    const TABLE: usize = 1;
    let done = || write_table(read_table(parameters, TABLE)?, functions()?);
    result::of(done())
}

fn functions() -> Result<&'static [u64], NtStatus> {
    static MADE: OnceLock<Result<Vec<u64>, NtStatus>> = OnceLock::new();
    table(
        &MADE,
        driver_functions,
        function_table! {
            GetVideoDecoderProfileCount => decoder::profile_count,
            GetVideoDecoderProfile => decoder::profile,
            CheckVideoDecoderFormat => decoder::check_format,
            GetVideoDecoderConfigCount => decoder::configuration_count,
            GetVideoDecoderConfig => decoder::configuration,
            GetVideoDecoderBufferTypeCount => decoder::buffer_count,
            GetVideoDecoderBufferInfo => decoder::buffer_information,
            CalcPrivateVideoDecoderSize => object_size,
            CreateVideoDecoder => decoder::create,
            DestroyVideoDecoder => decoder::destroy,
            VideoDecoderExtension => decoder::extension,
            VideoDecoderBeginFrame => decoder::begin,
            VideoDecoderEndFrame => decoder::end,
            VideoDecoderSubmitBuffers => decoder::submit,
            CalcPrivateVideoProcessorEnumSize => object_size,
            CreateVideoProcessorEnum => processor::create_kinds,
            DestroyVideoProcessorEnum => processor::destroy_kinds,
            CheckVideoProcessorFormat => processor::check_format,
            GetVideoProcessorCaps => processor::capabilities,
            GetVideoProcessorRateConversionCaps => processor::rate_capabilities,
            GetVideoProcessorCustomRate[5],
            GetVideoProcessorFilterRange => processor::filter_range,
            CalcPrivateVideoProcessorSize => object_size,
            CreateVideoProcessor => processor::create,
            DestroyVideoProcessor => processor::destroy,
            VideoProcessorSetOutputTargetRect => processor::set_target,
            VideoProcessorSetOutputBackgroundColor => processor::set_background,
            VideoProcessorSetOutputColorSpace => processor::set_space,
            VideoProcessorSetOutputAlphaFillMode => processor::set_alpha_mode,
            VideoProcessorSetOutputConstriction => processor::ignore_size,
            VideoProcessorSetOutputStereoMode => processor::ignore_three,
            VideoProcessorSetOutputExtension => processor::no_extension,
            VideoProcessorGetOutputExtension => processor::no_extension,
            VideoProcessorSetStreamFrameFormat => processor::set_fields,
            VideoProcessorSetStreamColorSpace => processor::set_stream_space,
            VideoProcessorSetStreamOutputRate => processor::ignore_six,
            VideoProcessorSetStreamSourceRect => processor::set_stream_source,
            VideoProcessorSetStreamDestRect => processor::set_stream_target,
            VideoProcessorSetStreamAlpha => processor::set_stream_opacity,
            VideoProcessorSetStreamPalette => processor::ignore_five,
            VideoProcessorSetStreamPixelAspectRatio => processor::ignore_six,
            VideoProcessorSetStreamLumaKey => processor::set_stream_key,
            VideoProcessorSetStreamStereoFormat[9],
            VideoProcessorSetStreamAutoProcessingMode => processor::ignore_four,
            VideoProcessorSetStreamFilter => processor::set_stream_filter,
            VideoProcessorSetStreamExtension => processor::no_stream_extension,
            VideoProcessorGetStreamExtension => processor::no_stream_extension,
            VideoProcessorBlt => processor::blit,
            CalcPrivateVideoDecoderOutputViewSize => object_size,
            CreateVideoDecoderOutputView => decoder::create_output,
            DestroyVideoDecoderOutputView => decoder::destroy_output,
            CalcPrivateVideoProcessorInputViewSize => object_size,
            CreateVideoProcessorInputView => processor::create_input_view,
            DestroyVideoProcessorInputView => processor::destroy_view,
            CalcPrivateVideoProcessorOutputViewSize => object_size,
            CreateVideoProcessorOutputView => processor::create_output_view,
            DestroyVideoProcessorOutputView => processor::destroy_view,
            VideoProcessorInputViewReadAfterWriteHazard => processor::ignore_three,
            GetContentProtectionCaps[4],
            GetCryptoKeyExchangeType[5],
            CalcPrivateCryptoSessionSize => object_size,
            CreateCryptoSession[4],
            DestroyCryptoSession[2],
            GetCertificateSize[3],
            GetCertificate[4],
            NegotiateCryptoSessionKeyExchange[4],
            EncryptionBlt[6],
            DecryptionBlt[9],
            StartSessionKeyRefresh[4],
            FinishSessionKeyRefresh[2],
            GetEncryptionBltKey[4],
            CalcPrivateAuthenticatedChannelSize => object_size,
            CreateAuthenticatedChannel[4],
            DestroyAuthenticatedChannel[2],
            NegotiateAuthenticatedChannelKeyExchange[4],
            QueryAuthenticatedChannel[6],
            ConfigureAuthenticatedChannel[5],
            VideoDecoderGetHandle[3],
            CryptoSessionGetHandle[3],
            VideoProcessorSetStreamRotation => processor::set_stream_turn,
            GetCaptureHandle[2],
            GetDataForNewHardwareKey[5],
            CheckCryptoSessionStatus[3],
            VideoDecoderSubmitBuffers1 => decoder::submit_1,
            QueryVideoCapabilities => decoder::query,
            CheckVideoProcessorFormatConversion => processor::check_conversion,
            VideoDecoderEnableDownsampling[6],
            VideoDecoderUpdateDownsampling[4],
            VideoProcessorSetStreamMirror => processor::set_stream_mirrors,
            VideoProcessorSetOutputColorSpace1 => processor::set_space_number,
            VideoProcessorSetStreamColorSpace1 => processor::set_stream_space_number,
            VideoProcessorSetOutputShaderUsage => processor::ignore_three,
            VideoProcessorGetBehaviorHints => processor::behavior_hints,
            GetCryptoSessionPrivateDataSize[6],
            VideoProcessorSetOutputHDRMetaData => processor::ignore_five,
            VideoProcessorSetStreamHDRMetaData => processor::set_stream_light,
        },
    )
}
