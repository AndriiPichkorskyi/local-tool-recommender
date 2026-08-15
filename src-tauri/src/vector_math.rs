// File overview: Shared, domain-neutral vector operations for embedding similarity scoring.

use std::error::Error;
use std::fmt;

/// Returned when `dot_product` is asked to score two vectors of different
/// lengths.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct VectorDimensionMismatch {
    pub expected: usize,
    pub actual: usize,
}

impl fmt::Display for VectorDimensionMismatch {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            formatter,
            "embedding dimension mismatch: expected {}, got {}",
            self.expected, self.actual
        )
    }
}

impl Error for VectorDimensionMismatch {}

pub fn normalize_vector(vector: Vec<f32>) -> Vec<f32> {
    let magnitude = vector
        .iter()
        .map(|value| f64::from(*value) * f64::from(*value))
        .sum::<f64>()
        .sqrt();

    if magnitude == 0.0 {
        return vector;
    }

    vector
        .into_iter()
        .map(|value| (f64::from(value) / magnitude) as f32)
        .collect()
}

/// Computes a dot product, rejecting mismatched-length vectors instead of
/// silently zipping to the shorter length. A silent truncation would still
/// produce a plausible-looking score, masking cases where the embedding
/// model (and therefore its output dimension) changed underneath stale
/// persisted vectors.
pub fn dot_product(left: &[f32], right: &[f32]) -> Result<f64, VectorDimensionMismatch> {
    if left.len() != right.len() {
        return Err(VectorDimensionMismatch {
            expected: left.len(),
            actual: right.len(),
        });
    }

    Ok(left
        .iter()
        .zip(right.iter())
        .map(|(left, right)| f64::from(*left) * f64::from(*right))
        .sum())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dot_product_rejects_mismatched_vector_lengths() {
        let error = dot_product(&[1.0, 0.0, 0.0], &[1.0, 0.0])
            .expect_err("mismatched-length vectors must not be silently zipped");

        assert_eq!(
            error,
            VectorDimensionMismatch {
                expected: 3,
                actual: 2,
            }
        );
    }

    #[test]
    fn dot_product_scores_matching_vector_lengths() {
        let score =
            dot_product(&[1.0, 0.0, 0.0, 0.0], &[1.0, 0.0, 0.0, 0.0]).expect("dimensions match");

        assert_eq!(score, 1.0);
    }

    #[test]
    fn normalize_vector_produces_unit_magnitude() {
        let normalized = normalize_vector(vec![3.0, 4.0]);

        assert!((normalized[0] - 0.6).abs() < 1e-6);
        assert!((normalized[1] - 0.8).abs() < 1e-6);
    }

    #[test]
    fn normalize_vector_leaves_zero_vector_unchanged() {
        let normalized = normalize_vector(vec![0.0, 0.0, 0.0]);

        assert_eq!(normalized, vec![0.0, 0.0, 0.0]);
    }
}
