use rikka_android_binder::{Reader, Result, Writer};

/// A way to lay out one field of an object.
pub trait Codec {
    type Value;

    fn write(value: &Self::Value, parcel: &mut Writer);
    fn read(parcel: &mut Reader) -> Result<Self::Value>;
}

/// An object whose class has to be named for Java to find it.
pub trait JavaClass {
    const NAME: &str;
}

/// The ways Android lays out fields.
pub mod codecs {
    use std::marker::PhantomData;

    use rikka_android_binder::{Binder, Parcelable, Reader, Result, Writer};

    use super::Codec;
    use crate::{Bundle, Uri};

    macro_rules! codecs {
        ($($(#[$text:meta])* $name:ident: $value:ty, $write:expr, $read:expr;)*) => {
            $(
                $(#[$text])*
                #[derive(Debug)]
                pub struct $name;

                impl Codec for $name {
                    type Value = $value;

                    fn write(value: &Self::Value, parcel: &mut Writer) {
                        let write: fn(&mut Writer, &$value) = $write;
                        write(parcel, value);
                    }

                    fn read(parcel: &mut Reader) -> Result<Self::Value> {
                        let read: fn(&mut Reader) -> Result<$value> = $read;
                        read(parcel)
                    }
                }
            )*
        };
    }

    codecs! {
        Int: i32, |parcel, value| parcel.i32(*value), Reader::i32;
        Long: i64, |parcel, value| parcel.i64(*value), Reader::i64;
        Float: f32, |parcel, value| parcel.f32(*value), Reader::f32;
        Bool: bool, |parcel, value| parcel.bool(*value), Reader::bool;
        /// A text in UTF-16.
        Text: Option<String>,
            |parcel, value| parcel.optional_string(value.as_deref()), Reader::optional_string;
        /// A text in UTF-8.
        Text8: Option<String>, |parcel, value| parcel.string8(value.as_deref()), Reader::string8;
        /// A text that Java may give styles.
        Styled: Option<String>, write_styled, read_styled;
        /// Something callable.
        Object: Option<Binder>, |parcel, value| parcel.binder(value.as_ref()), Reader::binder;
        /// A bundle, which marks by its own length when it is missing.
        Extras: Option<Bundle>, |parcel, value| Bundle::write_optional(value.as_ref(), parcel),
            Bundle::read_optional;
        /// An address, which marks by its own kind when it is missing.
        Address: Option<Uri>, |parcel, value| Uri::write_optional(value.as_ref(), parcel),
            Uri::read_optional;
        /// A boolean of Java that may be missing.
        Choice: Option<bool>,
            |parcel, value| parcel.i32(match value {
                None => 1,
                Some(false) => 0,
                Some(true) => -1,
            }),
            |parcel| Ok(match parcel.i32()? {
                1 => None,
                0 => Some(false),
                _ => Some(true),
            });
    }

    fn write_styled(parcel: &mut Writer, value: &Option<String>) {
        parcel.i32(1);
        parcel.string8(value.as_deref());
    }

    fn read_styled(parcel: &mut Reader) -> Result<Option<String>> {
        let is_plain = parcel.bool()?;
        let text = parcel.string8()?;
        if !is_plain && parcel.i32()? != 0 {
            return Err(rikka_android_binder::Error::Parcel);
        }
        Ok(text)
    }

    /// An object that may be missing, behind a mark.
    #[derive(Debug)]
    pub struct Maybe<T>(PhantomData<T>);

    impl<T: Parcelable> Codec for Maybe<T> {
        type Value = Option<T>;

        fn write(value: &Self::Value, parcel: &mut Writer) {
            parcel.optional(value.as_ref(), |parcel, value| value.write(parcel));
        }

        fn read(parcel: &mut Reader) -> Result<Self::Value> {
            parcel.optional(T::read)
        }
    }

    /// An object that is always there.
    #[derive(Debug)]
    pub struct Always<T>(PhantomData<T>);

    impl<T: Parcelable> Codec for Always<T> {
        type Value = T;

        fn write(value: &Self::Value, parcel: &mut Writer) {
            value.write(parcel);
        }

        fn read(parcel: &mut Reader) -> Result<Self::Value> {
            T::read(parcel)
        }
    }

    /// An object that may be missing, behind the name of its class.
    #[derive(Debug)]
    pub struct Named<T>(PhantomData<T>);

    impl<T: Parcelable + crate::JavaClass> Codec for Named<T> {
        type Value = Option<T>;

        fn write(value: &Self::Value, parcel: &mut Writer) {
            match value {
                Some(value) => {
                    parcel.string(T::NAME);
                    value.write(parcel);
                }
                None => parcel.i32(-1),
            }
        }

        fn read(parcel: &mut Reader) -> Result<Self::Value> {
            match parcel.optional_string()? {
                Some(_) => T::read(parcel).map(Some),
                None => Ok(None),
            }
        }
    }

    /// An array or list that may be missing.
    #[derive(Debug)]
    pub struct List<C>(PhantomData<C>);

    impl<C: Codec> Codec for List<C> {
        type Value = Option<Vec<C::Value>>;

        fn write(value: &Self::Value, parcel: &mut Writer) {
            match value {
                Some(values) => parcel.list(values, |parcel, value| C::write(value, parcel)),
                None => parcel.i32(-1),
            }
        }

        fn read(parcel: &mut Reader) -> Result<Self::Value> {
            let Some(len) = parcel.len()? else {
                return Ok(None);
            };
            (0..len).map(|_| C::read(parcel)).collect::<Result<_>>().map(Some)
        }
    }

    /// An array or list that is empty when it is missing.
    #[derive(Debug)]
    pub struct Items<C>(PhantomData<C>);

    impl<C: Codec> Codec for Items<C> {
        type Value = Vec<C::Value>;

        fn write(value: &Self::Value, parcel: &mut Writer) {
            parcel.list(value, |parcel, value| C::write(value, parcel));
        }

        fn read(parcel: &mut Reader) -> Result<Self::Value> {
            parcel.list(C::read)
        }
    }

    /// A list behind a mark that tells whether there is one.
    #[derive(Debug)]
    pub struct Marked<C>(PhantomData<C>);

    impl<C: Codec> Codec for Marked<C> {
        type Value = Option<Vec<C::Value>>;

        fn write(value: &Self::Value, parcel: &mut Writer) {
            parcel.optional(value.as_ref(), Items::<C>::write_to);
        }

        fn read(parcel: &mut Reader) -> Result<Self::Value> {
            parcel.optional(Items::<C>::read)
        }
    }

    impl<C: Codec> Items<C> {
        fn write_to(parcel: &mut Writer, value: &Vec<C::Value>) {
            Self::write(value, parcel);
        }
    }
}

/// Declares an object by its fields in the order they are laid out.
macro_rules! parcelables {
    ($($(#[$text:meta])* $name:ident { $($(#[$about:meta])* $field:ident: $codec:ty,)* })*) => {
        $(
            $(#[$text])*
            #[derive(Clone, Debug, Default)]
            #[allow(private_interfaces)]
            pub struct $name {
                $($(#[$about])* pub $field: <$codec as $crate::Codec>::Value,)*
            }

            impl rikka_android_binder::Parcelable for $name {
                fn write(&self, parcel: &mut rikka_android_binder::Writer) {
                    $(<$codec as $crate::Codec>::write(&self.$field, parcel);)*
                }

                fn read(
                    parcel: &mut rikka_android_binder::Reader,
                ) -> rikka_android_binder::Result<Self> {
                    Ok(Self {
                        $($field: <$codec as $crate::Codec>::read(parcel)?,)*
                    })
                }
            }
        )*
    };
}

pub(crate) use parcelables;
