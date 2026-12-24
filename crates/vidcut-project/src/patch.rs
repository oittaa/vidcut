use serde::Deserialize;

#[macro_export]
macro_rules! patch_struct {
    (
        @emit [$serde_opt:meta]
        $(
            $(#[$meta:meta])*
            $vis:vis struct $name:ident {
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
            $vis struct $name {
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

            impl $name {
                $vis fn gives_only(&self, other: &Self) -> bool {
                    true $(&& (self.$field.is_none() || other.$field.is_some()))*
                        $($(&& (self.$efield == <$ety>::default()
                            || other.$efield != <$ety>::default()))*)?
                }
            }
        )+
    };
    (default: $($body:tt)+) => {
        $crate::patch_struct! { @emit [serde(default)] $($body)+ }
    };
    ($($body:tt)+) => {
        $crate::patch_struct! { @emit [serde(default, skip_serializing_if = "Option::is_none")] $($body)+ }
    };
}

pub fn given<'de, D: serde::Deserializer<'de>, T: Deserialize<'de>>(
    d: D,
) -> Result<Option<T>, D::Error> {
    T::deserialize(d).map(Some)
}
