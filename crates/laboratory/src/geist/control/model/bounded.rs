//! Enforce structural limits while reading untrusted JSON, before constructing
//! potentially huge vectors. These limits also apply when a Model is nested
//! inside a deployment, session or worker message without a portable envelope.

use super::{Example, MAX_COMPONENTS, MAX_PARAMETERS, MAX_WIDTH, Model};
use serde::de::{Deserialize, Deserializer, Error, IgnoredAny, SeqAccess, Visitor};
use std::{fmt, marker::PhantomData};

struct List<T> {
    max: usize,
    kind: PhantomData<T>,
}

impl<'de, T: Deserialize<'de>> Visitor<'de> for List<T> {
    type Value = Vec<T>;

    fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "a policy array with at most {} entries", self.max)
    }

    fn visit_seq<S: SeqAccess<'de>>(self, mut seq: S) -> Result<Vec<T>, S::Error> {
        let mut values = Vec::new();
        while values.len() < self.max {
            let Some(value) = seq.next_element()? else {
                return Ok(values);
            };
            values.push(value);
        }
        if seq.next_element::<IgnoredAny>()?.is_some() {
            return Err(S::Error::invalid_length(self.max + 1, &self));
        }
        Ok(values)
    }
}

fn list<'de, D: Deserializer<'de>, T: Deserialize<'de>>(
    d: D,
    max: usize,
) -> Result<Vec<T>, D::Error> {
    d.deserialize_seq(List {
        max,
        kind: PhantomData,
    })
}

pub(super) fn children<'de, D: Deserializer<'de>>(d: D) -> Result<Vec<Model>, D::Error> {
    list(d, MAX_COMPONENTS)
}

pub(super) fn indices<'de, D: Deserializer<'de>>(d: D) -> Result<Vec<usize>, D::Error> {
    list(d, MAX_WIDTH)
}

pub(super) fn onnx<'de, D: Deserializer<'de>>(d: D) -> Result<Vec<u8>, D::Error> {
    list(d, super::onnx::MAX_ONNX)
}

pub(super) fn legacy<'de, D: Deserializer<'de>>(d: D) -> Result<Vec<u8>, D::Error> {
    list(d, 5 * 512 * 1024)
}

pub(super) fn examples<'de, D: Deserializer<'de>>(d: D) -> Result<Vec<Example>, D::Error> {
    list(d, super::onnx::MAX_EXAMPLES)
}

pub(super) fn channels<'de, D: Deserializer<'de>>(d: D) -> Result<Vec<f64>, D::Error> {
    list(d, MAX_WIDTH)
}

pub(super) fn widths<'de, D: Deserializer<'de>>(d: D) -> Result<Vec<usize>, D::Error> {
    list(d, 17)
}

pub(super) fn matrices<'de, D: Deserializer<'de>>(d: D) -> Result<Vec<Vec<f64>>, D::Error> {
    struct Layers;
    impl<'de> Visitor<'de> for Layers {
        type Value = Vec<Vec<f64>>;

        fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
            f.write_str("at most 16 dense layers with bounded parameters")
        }

        fn visit_seq<S: SeqAccess<'de>>(self, mut seq: S) -> Result<Self::Value, S::Error> {
            let mut left = MAX_PARAMETERS;
            let mut layers = Vec::new();
            while layers.len() < 16 {
                let Some(values) = seq.next_element_seed(Parameters(left))? else {
                    return Ok(layers);
                };
                left -= values.len();
                layers.push(values);
            }
            if seq.next_element::<IgnoredAny>()?.is_some() {
                return Err(S::Error::invalid_length(17, &self));
            }
            Ok(layers)
        }
    }
    struct Parameters(usize);
    impl<'de> serde::de::DeserializeSeed<'de> for Parameters {
        type Value = Vec<f64>;
        fn deserialize<D: Deserializer<'de>>(self, d: D) -> Result<Vec<f64>, D::Error> {
            list(d, self.0)
        }
    }
    d.deserialize_seq(Layers)
}
