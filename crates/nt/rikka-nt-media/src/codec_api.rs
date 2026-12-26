use std::sync::atomic::Ordering;

use rikka_nt_com::{Guid, HResult, Interface, Outcome, status_of, this};
use rikka_nt_kernel::function_table;
use rikka_nt_kernel::subsystem::User;

use crate::keys::LOW_LATENCY;
use crate::transform::Transform;

pub(crate) const CODEC_API: Interface = Interface {
    id: Guid::new("901db4c7-31ce-41a2-85dc-8fa0bf41b8da"),
    extends: &[],
    methods: || {
        function_table! {
            IsSupported => is_supported,
            IsModifiable => is_supported,
            GetParameterRange => no_range,
            GetParameterValues => no_values,
            GetDefaultValue => default_value,
            GetValue => value,
            SetValue => set_value,
            RegisterForEvent => no_event,
            UnregisterForEvent => is_supported,
            SetAllDefaults => set_defaults,
            SetValueWithNotify => set_value_and_tell,
            SetAllDefaultsWithNotify => no_values_told,
            GetAllSettings => no_settings,
            SetAllSettings => no_settings,
            SetAllSettingsWithNotify => no_settings_told,
        }
        .to_vec()
    },
};

const BOOL: u16 = 11;
const VALUE_AT: usize = 8;

fn known(property: User<Guid>) -> Outcome {
    if property.read()? == LOW_LATENCY {
        Ok(HResult::OK)
    } else {
        Err(HResult::NOT_IMPLEMENTED)
    }
}

fn give(to: User<u16>, is_set: bool) -> Outcome {
    const TRUE: u16 = 0xffff;
    to.write(BOOL)?;
    to.byte_offset(VALUE_AT)
        .write(if is_set { TRUE } else { 0 })?;
    Ok(HResult::OK)
}

fn is_supported(_codec: u64, property: User<Guid>) -> u32 {
    status_of(known(property))
}

fn no_range(_codec: u64, _property: u64, _least: u64, _most: u64, _step: u64) -> u32 {
    HResult::NOT_IMPLEMENTED.0
}

fn no_values(_codec: u64, _property: u64, _values: u64, _count: u64) -> u32 {
    HResult::NOT_IMPLEMENTED.0
}

fn default_value(_codec: u64, property: User<Guid>, to: User<u16>) -> u32 {
    status_of(known(property).and_then(|_| give(to, false)))
}

fn value(codec: u64, property: User<Guid>, to: User<u16>) -> u32 {
    let done = || {
        known(property)?;
        let codec = this::<Transform>(codec)?;
        give(to, codec.is_prompt.load(Ordering::Relaxed))
    };
    status_of(done())
}

fn set(codec: u64, property: User<Guid>, value: User<u16>) -> Outcome {
    known(property)?;
    let is_set = value.byte_offset(VALUE_AT).read()? != 0;
    this::<Transform>(codec)?
        .is_prompt
        .store(is_set, Ordering::Relaxed);
    Ok(HResult::OK)
}

fn set_value(codec: u64, property: User<Guid>, value: User<u16>) -> u32 {
    status_of(set(codec, property, value))
}

fn no_event(_codec: u64, _property: u64, _data: u64) -> u32 {
    HResult::NOT_IMPLEMENTED.0
}

fn set_defaults(codec: u64) -> u32 {
    let done = || {
        this::<Transform>(codec)?
            .is_prompt
            .store(false, Ordering::Relaxed);
        Ok(HResult::OK)
    };
    status_of(done())
}

fn set_value_and_tell(
    codec: u64,
    property: User<Guid>,
    value: User<u16>,
    _changed: u64,
    count: User<u32>,
) -> u32 {
    let done = || {
        set(codec, property, value)?;
        count.write(0)?;
        Ok(HResult::OK)
    };
    status_of(done())
}

fn no_values_told(_codec: u64, _changed: u64, _count: u64) -> u32 {
    HResult::NOT_IMPLEMENTED.0
}

fn no_settings(_codec: u64, _stream: u64) -> u32 {
    HResult::NOT_IMPLEMENTED.0
}

fn no_settings_told(_codec: u64, _stream: u64, _changed: u64, _count: u64) -> u32 {
    HResult::NOT_IMPLEMENTED.0
}
