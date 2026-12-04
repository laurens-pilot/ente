use std::time::{Duration, Instant};

use crate::{
    Client, Error, Frame, Pairing, PanelProfile, Photo, Result,
    image::{RowSource, decode_jpeg, render},
    transport::Transport,
};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Source {
    Original,
    Thumbnail,
}

#[derive(Debug)]
pub struct Shown {
    pub frame: Frame,
    pub source: Source,
    pub source_width: u32,
    pub source_height: u32,
    pub fallback: Option<Error>,
    pub loaded_in: Duration,
    pub rendered_in: Duration,
}

pub fn render_photo<T: Transport>(
    client: &mut Client<T>,
    pairing: &Pairing,
    photo: &Photo,
    profile: &PanelProfile,
) -> Result<Shown> {
    let fallback = if photo.wants_original(profile) {
        match render_original(client, pairing, photo, profile) {
            Ok(shown) => return Ok(shown),
            Err(error) if error.is_unpaired() => return Err(error),
            Err(error) => Some(error),
        }
    } else {
        None
    };
    let started = Instant::now();
    let jpeg = client.thumbnail(pairing, photo)?;
    let mut canvas = decode_jpeg(&mut &jpeg[..], profile.width, profile.height)?;
    let source_size = canvas.source_size();
    let shown = finish(
        &mut canvas,
        source_size,
        Source::Thumbnail,
        profile,
        started,
    )?;
    Ok(Shown { fallback, ..shown })
}

fn render_original<T: Transport>(
    client: &mut Client<T>,
    pairing: &Pairing,
    photo: &Photo,
    profile: &PanelProfile,
) -> Result<Shown> {
    let started = Instant::now();
    #[cfg(feature = "heic")]
    if let Some(original) = photo
        .original
        .as_ref()
        .filter(|original| original.is_heic())
    {
        let size = original
            .size
            .ok_or(Error::InvalidResponse("HEIC original without a size"))?;
        let heic = client.read_original(pairing, photo, |plaintext| {
            Ok(crate::image::read_heic(plaintext, size)?)
        })?;
        let mut image = crate::image::decode_heic(&heic, profile.width, profile.height)?;
        let source_size = image.source_size();
        return finish(&mut image, source_size, Source::Original, profile, started);
    }
    let mut canvas = client.read_original(pairing, photo, |plaintext| {
        Ok(decode_jpeg(plaintext, profile.width, profile.height)?)
    })?;
    let source_size = canvas.source_size();
    finish(&mut canvas, source_size, Source::Original, profile, started)
}

fn finish(
    image: &mut dyn RowSource,
    (source_width, source_height): (u32, u32),
    source: Source,
    profile: &PanelProfile,
    started: Instant,
) -> Result<Shown> {
    let loaded_in = started.elapsed();
    let started = Instant::now();
    let frame = render(image, profile)?;
    Ok(Shown {
        frame,
        source,
        source_width,
        source_height,
        fallback: None,
        loaded_in,
        rendered_in: started.elapsed(),
    })
}
