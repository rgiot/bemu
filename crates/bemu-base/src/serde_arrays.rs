//! serde for the arrays longer than 32 that serde leaves out: `#[serde(with = "...")]` on a field.

use serde::de::Error;
use serde::{Deserialize, Deserializer, Serialize, Serializer};

/// `[T; N]`, any `N`.
pub mod array {
    use super::*;

    pub fn serialize<S: Serializer, T: Serialize, const N: usize>(a: &[T; N], s: S) -> Result<S::Ok, S::Error> {
        s.collect_seq(a.iter())
    }

    pub fn deserialize<'de, D: Deserializer<'de>, T: Deserialize<'de>, const N: usize>(d: D) -> Result<[T; N], D::Error> {
        let v = Vec::<T>::deserialize(d)?;
        let len = v.len();
        v.try_into()
            .map_err(|_| D::Error::custom(format!("{len} values for an array of {N}")))
    }
}

/// `Box<[T; N]>`, any `N`.
pub mod boxed {
    use super::*;

    #[allow(clippy::borrowed_box)]
    pub fn serialize<S: Serializer, T: Serialize, const N: usize>(a: &Box<[T; N]>, s: S) -> Result<S::Ok, S::Error> {
        s.collect_seq(a.iter())
    }

    pub fn deserialize<'de, D: Deserializer<'de>, T: Deserialize<'de>, const N: usize>(d: D) -> Result<Box<[T; N]>, D::Error> {
        let v = Vec::<T>::deserialize(d)?;
        let len = v.len();
        v.into_boxed_slice()
            .try_into()
            .map_err(|_| D::Error::custom(format!("{len} values for an array of {N}")))
    }
}

/// `[[T; N]; M]`, any `N` and `M`.
pub mod array2 {
    use super::*;

    pub fn serialize<S: Serializer, T: Serialize, const N: usize, const M: usize>(
        a: &[[T; N]; M],
        s: S,
    ) -> Result<S::Ok, S::Error> {
        s.collect_seq(a.iter().flatten())
    }

    pub fn deserialize<'de, D: Deserializer<'de>, T: Deserialize<'de>, const N: usize, const M: usize>(
        d: D,
    ) -> Result<[[T; N]; M], D::Error> {
        let mut v = Vec::<T>::deserialize(d)?;
        if v.len() != N * M {
            return Err(D::Error::custom(format!("{} values for an array of {M} x {N}", v.len())));
        }
        let mut rows = Vec::with_capacity(M);
        for _ in 0..M {
            let rest = v.split_off(N);
            rows.push(<[T; N]>::try_from(v).map_err(|_| D::Error::custom("a row"))?);
            v = rest;
        }
        rows.try_into().map_err(|_| D::Error::custom("the rows"))
    }
}
