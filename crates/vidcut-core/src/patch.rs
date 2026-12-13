use serde::Deserialize;

macro_rules! patch_struct {
    (
        @emit [$serde_opt:meta]
        $(
            $(#[$meta:meta])*
            pub struct $name:ident {
                $(
                    $(#[$fmeta:meta])*
                    $field:ident: $ty:ty,
                )*
                $(;
                    $(
                        $(#[$emeta:meta])*
                        $efield:ident: $ety:ty,
                    )*
                )?
            }
        )+
    ) => {
        $(
            #[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
            $(#[$meta])*
            pub struct $name {
                $(
                    $(#[$fmeta])*
                    #[$serde_opt]
                    pub $field: Option<$ty>,
                )*
                $($(
                    $(#[$emeta])*
                    pub $efield: $ety,
                )*)?
            }
        )+
    };
    (default: $($body:tt)+) => {
        patch_struct! { @emit [serde(default)] $($body)+ }
    };
    ($($body:tt)+) => {
        patch_struct! { @emit [serde(default, skip_serializing_if = "Option::is_none")] $($body)+ }
    };
}

pub(crate) use patch_struct;

pub(crate) fn given<'de, D: serde::Deserializer<'de>, T: Deserialize<'de>>(
    d: D,
) -> Result<Option<T>, D::Error> {
    T::deserialize(d).map(Some)
}
