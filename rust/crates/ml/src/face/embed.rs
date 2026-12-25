use crate::{
    error::{MlError, MlResult},
    inference::{BackendSession, PreparedF32Input},
    models::Model,
    postprocess::l2_normalize,
    runtime::MlRuntimeView,
    types::FaceResult,
};

use super::FACE_INPUT_SIZE;

const FACE_INPUT_CHANNELS: usize = 3;
const FACE_ROW_LEN: usize = FACE_INPUT_SIZE as usize * FACE_INPUT_CHANNELS;
const FACE_INPUT_LEN: usize = FACE_INPUT_SIZE as usize * FACE_ROW_LEN;

pub(crate) fn run_face_embedding(
    runtime: &MlRuntimeView<'_>,
    aligned_faces: Vec<Vec<f32>>,
    face_results: &mut [FaceResult],
) -> MlResult<()> {
    if aligned_faces.is_empty() {
        return Ok(());
    }
    if aligned_faces.len() != face_results.len() {
        return Err(MlError::Postprocess(format!(
            "aligned faces count ({}) does not match face result count ({})",
            aligned_faces.len(),
            face_results.len()
        )));
    }

    let input_shape = [
        1,
        i64::from(FACE_INPUT_SIZE),
        i64::from(FACE_INPUT_SIZE),
        FACE_INPUT_CHANNELS as i64,
    ];
    for (aligned, face_result) in aligned_faces.into_iter().zip(face_results.iter_mut()) {
        if aligned.len() != FACE_INPUT_LEN {
            return Err(MlError::Preprocess(format!(
                "aligned face tensor length {} does not match expected {}",
                aligned.len(),
                FACE_INPUT_LEN
            )));
        }

        let mirrored = PreparedF32Input::new(mirror_horizontally(&aligned));
        let original = PreparedF32Input::new(aligned);
        let ((shape, mut embedding), (mirrored_shape, mirrored_embedding)) =
            runtime.run(Model::FaceEmbedding, |session| {
                Ok((
                    session.run_f32(&original, &input_shape)?,
                    session.run_f32(&mirrored, &input_shape)?,
                ))
            })?;
        if shape.first() != Some(&1)
            || embedding.is_empty()
            || mirrored_shape != shape
            || mirrored_embedding.len() != embedding.len()
        {
            return Err(MlError::Postprocess(format!(
                "invalid single-face embedding tensor shapes {:?} and {:?} for data lengths {} and {}",
                shape,
                mirrored_shape,
                embedding.len(),
                mirrored_embedding.len()
            )));
        }
        for (value, mirrored_value) in embedding.iter_mut().zip(mirrored_embedding) {
            *value += mirrored_value;
        }
        l2_normalize(&mut embedding, f32::EPSILON);
        face_result.embedding = embedding;
    }

    Ok(())
}

fn mirror_horizontally(face: &[f32]) -> Vec<f32> {
    let mut mirrored = Vec::with_capacity(face.len());
    for row in face.as_chunks::<FACE_ROW_LEN>().0 {
        for pixel in row.as_chunks::<FACE_INPUT_CHANNELS>().0.iter().rev() {
            mirrored.extend_from_slice(pixel);
        }
    }
    mirrored
}

#[cfg(test)]
mod tests {
    use super::{
        FACE_INPUT_CHANNELS, FACE_INPUT_LEN, FACE_INPUT_SIZE, FACE_ROW_LEN, mirror_horizontally,
    };

    fn pixel(face: &[f32], row: usize, column: usize) -> &[f32] {
        let start = row * FACE_ROW_LEN + column * FACE_INPUT_CHANNELS;
        &face[start..start + FACE_INPUT_CHANNELS]
    }

    #[test]
    fn mirroring_reverses_pixels_within_each_row_and_keeps_channel_order() {
        let face: Vec<f32> = (0..FACE_INPUT_LEN).map(|index| index as f32).collect();
        let last_column = FACE_INPUT_SIZE as usize - 1;

        let mirrored = mirror_horizontally(&face);

        assert_eq!(mirrored.len(), FACE_INPUT_LEN);
        assert_eq!(pixel(&mirrored, 0, 0), pixel(&face, 0, last_column));
        assert_eq!(pixel(&mirrored, 5, 7), pixel(&face, 5, last_column - 7));
        assert_eq!(mirror_horizontally(&mirrored), face);
    }
}
