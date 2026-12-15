use std::cell::RefCell;
use std::collections::{HashMap, HashSet};

use super::input::{ClipVectors, FaceWeights, MlInputs, PhotoSignals};
use super::text_embeddings::{NOSTALGIA, SCREENSHOT, TextEmbedding};
use crate::ml_store::Result;

const ANY_SIMILARITY: f32 = -1.0;
const SCREENSHOT_SIMILARITY: f32 = 0.1;
const NEUTRAL_PERCENTILE: f32 = 50.0;

struct Nostalgia {
    similarity: f32,
    percentile: f32,
}

pub(super) struct Signals<'m> {
    clip: &'m dyn ClipVectors,
    face_weights: &'m HashMap<i64, FaceWeights>,
    nostalgia: HashMap<i64, Nostalgia>,
    unit_vectors: RefCell<HashMap<i64, Option<Vec<f32>>>>,
}

impl<'m> Signals<'m> {
    pub(super) fn load(ml: &'m MlInputs<'_>) -> Result<Self> {
        let matches = ml.clip.matches(&query(&NOSTALGIA), ANY_SIMILARITY)?;
        Ok(Self {
            clip: ml.clip,
            face_weights: &ml.face_weights,
            nostalgia: rank_nostalgia(matches),
            unit_vectors: RefCell::default(),
        })
    }

    pub(super) fn matches(
        &self,
        embedding: &TextEmbedding,
        min_similarity: f32,
    ) -> Result<Vec<(i64, f32)>> {
        self.clip.matches(&query(embedding), min_similarity)
    }

    pub(super) fn screenshots(&self) -> Result<HashSet<i64>> {
        Ok(self
            .matches(&SCREENSHOT, SCREENSHOT_SIMILARITY)?
            .into_iter()
            .map(|(file_id, _)| file_id)
            .collect())
    }

    fn load_unit_vector(&self, file_id: i64) -> Result<()> {
        if self.unit_vectors.borrow().contains_key(&file_id) {
            return Ok(());
        }
        let vector = self.clip.vector(file_id)?.and_then(unit);
        self.unit_vectors.borrow_mut().insert(file_id, vector);
        Ok(())
    }
}

impl PhotoSignals for Signals<'_> {
    fn selection_score(&self, file_id: i64) -> f32 {
        let nostalgia = self
            .nostalgia
            .get(&file_id)
            .map_or(NEUTRAL_PERCENTILE, |n| n.percentile);
        nostalgia
            + self
                .face_weights
                .get(&file_id)
                .map_or(0.0, |w| w.best_bonus)
    }

    fn face_weight(&self, file_id: i64) -> u32 {
        self.face_weights.get(&file_id).map_or(0, |w| w.total)
    }

    fn nostalgia(&self, file_id: i64) -> Option<f32> {
        self.nostalgia.get(&file_id).map(|n| n.similarity)
    }

    fn similarity(&self, file_id: i64, other_file_id: i64) -> Result<Option<f32>> {
        self.load_unit_vector(file_id)?;
        self.load_unit_vector(other_file_id)?;
        let unit_vectors = self.unit_vectors.borrow();
        let (Some(Some(vector)), Some(Some(other))) =
            (unit_vectors.get(&file_id), unit_vectors.get(&other_file_id))
        else {
            return Ok(None);
        };
        Ok(Some(vector.iter().zip(other).map(|(a, b)| a * b).sum()))
    }
}

fn rank_nostalgia(mut matches: Vec<(i64, f32)>) -> HashMap<i64, Nostalgia> {
    matches.retain(|(_, score)| score.is_finite());
    matches.sort_unstable_by(|a, b| b.1.total_cmp(&a.1));
    let mut ranked = HashMap::with_capacity(matches.len());
    let mut end = matches.len();
    for tied in matches.chunk_by(|a, b| a.1 == b.1) {
        let start = end - tied.len();
        let percentile = if matches.len() == 1 {
            NEUTRAL_PERCENTILE
        } else {
            let mid_rank = (start + end - 1) as f32 / 2.0;
            100.0 * mid_rank / (matches.len() - 1) as f32
        };
        for &(id, similarity) in tied {
            ranked.insert(
                id,
                Nostalgia {
                    similarity,
                    percentile,
                },
            );
        }
        end = start;
    }
    ranked
}

fn query(embedding: &TextEmbedding) -> Vec<f32> {
    embedding.iter().copied().map(f32::from).collect()
}

fn unit(mut vector: Vec<f32>) -> Option<Vec<f32>> {
    let norm = vector.iter().map(|value| value * value).sum::<f32>().sqrt();
    if norm == 0.0 || !norm.is_finite() {
        return None;
    }
    for value in &mut vector {
        *value /= norm;
    }
    Some(vector)
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;

    use super::{Signals, rank_nostalgia};
    use crate::memories::input::{ClipVectors, FaceWeights, MlInputs, PeopleInputs, PhotoSignals};
    use crate::ml_store::Result;

    struct Clip;

    impl ClipVectors for Clip {
        fn matches(&self, _: &[f32], _: f32) -> Result<Vec<(i64, f32)>> {
            Ok(vec![(1, 0.4), (2, -0.1)])
        }

        fn vector(&self, file_id: i64) -> Result<Option<Vec<f32>>> {
            Ok(match file_id {
                1 => Some(vec![3.0, 4.0]),
                2 => Some(vec![6.0, 8.0]),
                3 => Some(vec![4.0, -3.0]),
                5 => Some(vec![0.0, 0.0]),
                6 => Some(Vec::new()),
                _ => None,
            })
        }
    }

    #[test]
    fn photos_get_nostalgia_from_one_scan_and_compare_by_cosine_similarity() {
        let ml = MlInputs {
            clip: &Clip,
            face_weights: HashMap::from([(
                2,
                FaceWeights {
                    total: 12,
                    best_bonus: 25.0,
                },
            )]),
            people: PeopleInputs::default(),
        };

        let signals = Signals::load(&ml).unwrap();

        assert_eq!(
            [1, 2, 3].map(|file_id| signals.nostalgia(file_id)),
            [Some(0.4), Some(-0.1), None]
        );
        assert_eq!([1, 2].map(|id| signals.face_weight(id)), [0, 12]);
        assert_eq!(
            [1, 2, 3].map(|id| signals.selection_score(id)),
            [100.0, 25.0, 50.0]
        );
        let similarity = |a, b| signals.similarity(a, b).unwrap();
        assert!(similarity(1, 2).is_some_and(|value| (value - 1.0).abs() < 1e-6));
        assert!(similarity(1, 3).is_some_and(|value| value.abs() < 1e-6));
        assert_eq!(similarity(1, 4), None);
        assert_eq!(similarity(1, 5), None);
        assert_eq!(similarity(6, 1), None);
    }

    #[test]
    fn nostalgia_percentiles_share_the_midpoint_of_tied_ranks() {
        let scores = rank_nostalgia(vec![
            (1, 0.1),
            (2, 0.4),
            (3, 0.1),
            (4, 0.2),
            (5, 0.3),
            (6, f32::NAN),
        ]);
        assert_eq!(scores.len(), 5);
        assert_eq!(
            [1, 2, 3, 4, 5].map(|id| scores[&id].percentile),
            [12.5, 100.0, 12.5, 50.0, 75.0]
        );
        assert_eq!(rank_nostalgia(vec![(1, 0.2)])[&1].percentile, 50.0);
        assert_eq!(
            rank_nostalgia(vec![(1, 0.2), (2, 0.2)])[&1].percentile,
            50.0
        );
    }
}
