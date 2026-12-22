use std::fmt;

use serde::de::{
    self, DeserializeSeed, Deserializer, EnumAccess, MapAccess, SeqAccess, VariantAccess, Visitor,
};

#[derive(Debug, Clone)]
pub(crate) enum AnyVal {
    Null,
    Bool(bool),
    I64(i64),
    I128(i128),
    U64(u64),
    U128(u128),
    F64(f64),
    Str(String),
    Bytes(Vec<u8>),
    Seq(Vec<AnyVal>),
    Map(Vec<(AnyVal, AnyVal)>),
}

impl AnyVal {
    fn kind_name(&self) -> &'static str {
        match self {
            Self::Null => "null",
            Self::Bool(_) => "bool",
            Self::I64(_) | Self::I128(_) | Self::U64(_) | Self::U128(_) | Self::F64(_) => "number",
            Self::Str(_) => "string",
            Self::Bytes(_) => "bytes",
            Self::Seq(_) => "sequence",
            Self::Map(_) => "map",
        }
    }
}

struct AnyValVisitor;

impl<'de> Visitor<'de> for AnyValVisitor {
    type Value = AnyVal;

    fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("any value")
    }

    fn visit_bool<E>(self, v: bool) -> Result<Self::Value, E> {
        Ok(AnyVal::Bool(v))
    }

    fn visit_i64<E>(self, v: i64) -> Result<Self::Value, E> {
        Ok(AnyVal::I64(v))
    }

    fn visit_i128<E>(self, v: i128) -> Result<Self::Value, E> {
        Ok(AnyVal::I128(v))
    }

    fn visit_u64<E>(self, v: u64) -> Result<Self::Value, E> {
        Ok(AnyVal::U64(v))
    }

    fn visit_u128<E>(self, v: u128) -> Result<Self::Value, E> {
        Ok(AnyVal::U128(v))
    }

    fn visit_f64<E>(self, v: f64) -> Result<Self::Value, E> {
        Ok(AnyVal::F64(v))
    }

    fn visit_str<E>(self, v: &str) -> Result<Self::Value, E> {
        Ok(AnyVal::Str(v.to_owned()))
    }

    fn visit_string<E>(self, v: String) -> Result<Self::Value, E> {
        Ok(AnyVal::Str(v))
    }

    fn visit_bytes<E>(self, v: &[u8]) -> Result<Self::Value, E> {
        Ok(AnyVal::Bytes(v.to_vec()))
    }

    fn visit_byte_buf<E>(self, v: Vec<u8>) -> Result<Self::Value, E> {
        Ok(AnyVal::Bytes(v))
    }

    fn visit_none<E>(self) -> Result<Self::Value, E> {
        Ok(AnyVal::Null)
    }

    fn visit_some<D: Deserializer<'de>>(self, d: D) -> Result<Self::Value, D::Error> {
        d.deserialize_any(self)
    }

    fn visit_unit<E>(self) -> Result<Self::Value, E> {
        Ok(AnyVal::Null)
    }

    fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<Self::Value, A::Error> {
        let mut out = Vec::new();
        while let Some(v) = seq.next_element_seed(AnyValSeed)? {
            out.push(v);
        }
        Ok(AnyVal::Seq(out))
    }

    fn visit_map<M: MapAccess<'de>>(self, mut map: M) -> Result<Self::Value, M::Error> {
        let mut out = Vec::new();
        while let Some((k, v)) = map.next_entry_seed(AnyValSeed, AnyValSeed)? {
            out.push((k, v));
        }
        Ok(AnyVal::Map(out))
    }
}

pub(crate) struct AnyValSeed;

impl<'de> DeserializeSeed<'de> for AnyValSeed {
    type Value = AnyVal;

    fn deserialize<D: Deserializer<'de>>(self, d: D) -> Result<Self::Value, D::Error> {
        d.deserialize_any(AnyValVisitor)
    }
}

pub(crate) struct AnyValDe {
    pub(crate) val: AnyVal,
    pub(crate) human: bool,
}

impl AnyValDe {
    pub(crate) fn new(val: AnyVal, human: bool) -> Self {
        Self { val, human }
    }
}

impl<'de> Deserializer<'de> for AnyValDe {
    type Error = de::value::Error;

    fn is_human_readable(&self) -> bool {
        self.human
    }

    fn deserialize_any<V: Visitor<'de>>(self, v: V) -> Result<V::Value, Self::Error> {
        match self.val {
            AnyVal::Null => v.visit_unit(),
            AnyVal::Bool(b) => v.visit_bool(b),
            AnyVal::I64(n) => v.visit_i64(n),
            AnyVal::I128(n) => v.visit_i128(n),
            AnyVal::U64(n) => v.visit_u64(n),
            AnyVal::U128(n) => v.visit_u128(n),
            AnyVal::F64(n) => v.visit_f64(n),
            AnyVal::Str(s) => v.visit_string(s),
            AnyVal::Bytes(b) => v.visit_byte_buf(b),
            AnyVal::Seq(items) => v.visit_seq(AnySeq {
                iter: items.into_iter(),
                human: self.human,
            }),
            AnyVal::Map(entries) => v.visit_map(AnyMap {
                iter: entries.into_iter(),
                next_val: None,
                human: self.human,
            }),
        }
    }

    fn deserialize_option<V: Visitor<'de>>(self, v: V) -> Result<V::Value, Self::Error> {
        match self.val {
            AnyVal::Null => v.visit_none(),
            other => v.visit_some(AnyValDe::new(other, self.human)),
        }
    }

    fn deserialize_newtype_struct<V: Visitor<'de>>(
        self,
        _name: &'static str,
        v: V,
    ) -> Result<V::Value, Self::Error> {
        v.visit_newtype_struct(self)
    }

    fn deserialize_enum<V: Visitor<'de>>(
        self,
        _name: &'static str,
        _variants: &'static [&'static str],
        v: V,
    ) -> Result<V::Value, Self::Error> {
        match self.val {
            AnyVal::Str(s) => v.visit_enum(AnyEnumStr(s)),
            AnyVal::Map(mut entries) if entries.len() == 1 => {
                let (k, val) = entries.remove(0);
                let AnyVal::Str(name) = k else {
                    return Err(de::Error::custom("expected string enum variant"));
                };
                v.visit_enum(AnyEnumMap {
                    name,
                    val,
                    human: self.human,
                })
            }
            AnyVal::Map(entries) => Err(de::Error::custom(format!(
                "expected single-entry map for enum, got map of length {}",
                entries.len()
            ))),
            other => Err(de::Error::custom(format!(
                "expected string or map for enum, got {}",
                other.kind_name()
            ))),
        }
    }

    serde::forward_to_deserialize_any! {
        bool i8 i16 i32 i64 i128 u8 u16 u32 u64 u128 f32 f64 char str string
        bytes byte_buf unit unit_struct seq tuple tuple_struct map struct
        identifier ignored_any
    }
}

struct AnySeq {
    iter: std::vec::IntoIter<AnyVal>,
    human: bool,
}

impl<'de> SeqAccess<'de> for AnySeq {
    type Error = de::value::Error;

    fn next_element_seed<T: DeserializeSeed<'de>>(
        &mut self,
        seed: T,
    ) -> Result<Option<T::Value>, Self::Error> {
        match self.iter.next() {
            Some(val) => seed.deserialize(AnyValDe::new(val, self.human)).map(Some),
            None => Ok(None),
        }
    }
}

struct AnyMap {
    iter: std::vec::IntoIter<(AnyVal, AnyVal)>,
    next_val: Option<AnyVal>,
    human: bool,
}

impl<'de> MapAccess<'de> for AnyMap {
    type Error = de::value::Error;

    fn next_key_seed<K: DeserializeSeed<'de>>(
        &mut self,
        seed: K,
    ) -> Result<Option<K::Value>, Self::Error> {
        match self.iter.next() {
            Some((k, v)) => {
                self.next_val = Some(v);
                seed.deserialize(AnyValDe::new(k, self.human)).map(Some)
            }
            None => Ok(None),
        }
    }

    fn next_value_seed<V: DeserializeSeed<'de>>(
        &mut self,
        seed: V,
    ) -> Result<V::Value, Self::Error> {
        let v = self
            .next_val
            .take()
            .ok_or_else(|| de::Error::custom("missing map value"))?;
        seed.deserialize(AnyValDe::new(v, self.human))
    }
}

struct AnyEnumStr(String);

impl<'de> EnumAccess<'de> for AnyEnumStr {
    type Error = de::value::Error;
    type Variant = AnyUnitVariant;

    fn variant_seed<V: DeserializeSeed<'de>>(
        self,
        seed: V,
    ) -> Result<(V::Value, Self::Variant), Self::Error> {
        let val = seed.deserialize(de::value::StringDeserializer::new(self.0))?;
        Ok((val, AnyUnitVariant))
    }
}

struct AnyUnitVariant;

impl<'de> VariantAccess<'de> for AnyUnitVariant {
    type Error = de::value::Error;

    fn unit_variant(self) -> Result<(), Self::Error> {
        Ok(())
    }

    fn newtype_variant_seed<T: DeserializeSeed<'de>>(
        self,
        _seed: T,
    ) -> Result<T::Value, Self::Error> {
        Err(de::Error::custom("unexpected newtype variant"))
    }

    fn tuple_variant<V: Visitor<'de>>(self, _len: usize, _v: V) -> Result<V::Value, Self::Error> {
        Err(de::Error::custom("unexpected tuple variant"))
    }

    fn struct_variant<V: Visitor<'de>>(
        self,
        _fields: &'static [&'static str],
        _v: V,
    ) -> Result<V::Value, Self::Error> {
        Err(de::Error::custom("unexpected struct variant"))
    }
}

struct AnyEnumMap {
    name: String,
    val: AnyVal,
    human: bool,
}

impl<'de> EnumAccess<'de> for AnyEnumMap {
    type Error = de::value::Error;
    type Variant = AnyMapVariant;

    fn variant_seed<V: DeserializeSeed<'de>>(
        self,
        seed: V,
    ) -> Result<(V::Value, Self::Variant), Self::Error> {
        let val = seed.deserialize(de::value::StringDeserializer::new(self.name))?;
        Ok((
            val,
            AnyMapVariant {
                val: self.val,
                human: self.human,
            },
        ))
    }
}

struct AnyMapVariant {
    val: AnyVal,
    human: bool,
}

impl<'de> VariantAccess<'de> for AnyMapVariant {
    type Error = de::value::Error;

    fn unit_variant(self) -> Result<(), Self::Error> {
        Err(de::Error::custom("unexpected unit variant"))
    }

    fn newtype_variant_seed<T: DeserializeSeed<'de>>(
        self,
        seed: T,
    ) -> Result<T::Value, Self::Error> {
        seed.deserialize(AnyValDe::new(self.val, self.human))
    }

    fn tuple_variant<V: Visitor<'de>>(self, _len: usize, v: V) -> Result<V::Value, Self::Error> {
        AnyValDe::new(self.val, self.human).deserialize_seq(v)
    }

    fn struct_variant<V: Visitor<'de>>(
        self,
        _fields: &'static [&'static str],
        v: V,
    ) -> Result<V::Value, Self::Error> {
        AnyValDe::new(self.val, self.human).deserialize_any(v)
    }
}
