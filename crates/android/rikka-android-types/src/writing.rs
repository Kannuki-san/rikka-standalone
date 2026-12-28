use rikka_android_binder::{Parcelable, Reader, Result, Writer};

use crate::codecs::{
    Always, Bool, Extras, Float, Int, List, Maybe, Named, Object, Styled, Text8,
};
use crate::codec::parcelables;
use crate::intent::Unknown;
use crate::{JavaClass, LocaleList};

parcelables! {
    SurroundingText {
        text: Styled,
        selection_start: Int,
        selection_end: Int,
        offset: Int,
    }

    /// What a view that takes text says about itself.
    EditorInfo {
        input_type: Int,
        options: Int,
        private_options: Text8,
        internal_options: Int,
        action_label: Styled,
        action: Int,
        selection_start: Int,
        selection_end: Int,
        capitals: Int,
        tool: Int,
        hint: Styled,
        label: Styled,
        package: Text8,
        autofill: Named<AutofillId>,
        field: Int,
        field_name: Text8,
        extras: Extras,
        gestures: Int,
        gesture_previews: Int,
        has_handwriting: Bool,
        surrounding: Maybe<SurroundingText>,
        languages: Always<LocaleList>,
        content_types: List<Text8>,
        input_method_user: Int,
        has_writing_tools: Bool,
        policy_user: Int,
    }

    /// Where the cursor of a text is, before `matrix` takes it to the screen.
    CursorAnchorInfo {
        hash: Int,
        selection_start: Int,
        selection_end: Int,
        composing_start: Int,
        composing: Styled,
        marker_flags: Int,
        marker_x: Float,
        marker_top: Float,
        marker_baseline: Float,
        marker_bottom: Float,
        characters: Maybe<Unknown>,
        editor: Maybe<Unknown>,
        matrix: List<Float>,
    }

    /// What an app hears when it asks for an input method.
    InputBindResult {
        result: Int,
        session: Object,
        accessibility: List<Int>,
        channel: Maybe<Unknown>,
        method: Text8,
        sequence: Int,
        suppresses_spell_checker: Bool,
    }
}

/// A view as the service that fills forms knows it.
#[derive(Clone, Debug, Default)]
pub struct AutofillId {
    pub view: i32,
    flags: i32,
    session: i32,
    within: i64,
}

impl AutofillId {
    const VIRTUAL_INT: i32 = 1;
    const VIRTUAL_LONG: i32 = 1 << 1;
    const HAS_SESSION: i32 = 1 << 2;
}

impl JavaClass for AutofillId {
    const NAME: &'static str = "android.view.autofill.AutofillId";
}

impl Parcelable for AutofillId {
    fn write(&self, parcel: &mut Writer) {
        parcel.i32(self.view);
        parcel.i32(self.flags);
        if self.flags & Self::HAS_SESSION != 0 {
            parcel.i32(self.session);
        }
        if self.flags & Self::VIRTUAL_INT != 0 {
            parcel.i32(self.within as i32);
        } else if self.flags & Self::VIRTUAL_LONG != 0 {
            parcel.i64(self.within);
        }
    }

    fn read(parcel: &mut Reader) -> Result<Self> {
        let (view, flags) = (parcel.i32()?, parcel.i32()?);
        let session = match flags & Self::HAS_SESSION {
            0 => 0,
            _ => parcel.i32()?,
        };
        let within = match flags {
            _ if flags & Self::VIRTUAL_INT != 0 => parcel.i32()?.into(),
            _ if flags & Self::VIRTUAL_LONG != 0 => parcel.i64()?,
            _ => 0,
        };
        Ok(Self {
            view,
            flags,
            session,
            within,
        })
    }
}
