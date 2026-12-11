use std::collections::HashSet;
use std::mem;

use super::{Input, Neighbours, photo_rule_blocks, root, shared_photos};

const STRONG_LINK: f32 = 0.8;

pub(super) struct Linked {
    pub(super) label: Vec<usize>,
    pub(super) frozen: Vec<bool>,
}

pub(super) fn join_strong_links<N: Neighbours>(input: &Input<'_, N>) -> Linked {
    let mut parent: Vec<usize> = (0..input.groups()).collect();
    let mut good_faces = vec![0_usize; input.groups()];
    let mut photos = vec![HashSet::new(); input.groups()];
    for face in 0..input.len() {
        let group = input.initial_group[face];
        good_faces[group] += usize::from(input.is_good(face));
        photos[group].insert(input.file(face));
    }
    let mut frozen = input.frozen.clone();
    for (first, second) in strong_links(input) {
        let a = root(&mut parent, input.initial_group[first]);
        let b = root(&mut parent, input.initial_group[second]);
        if a == b || (frozen[a] && frozen[b]) {
            continue;
        }
        let (small, large) = if photos[a].len() <= photos[b].len() {
            (a, b)
        } else {
            (b, a)
        };
        let shared = shared_photos(&photos[small], &photos[large]);
        if photo_rule_blocks(shared, good_faces[a].min(good_faces[b])) {
            continue;
        }
        parent[small] = large;
        good_faces[large] += good_faces[small];
        let moved = mem::take(&mut photos[small]);
        photos[large].extend(moved);
        frozen[large] |= frozen[small];
    }
    let label = (0..input.len())
        .map(|face| root(&mut parent, input.initial_group[face]))
        .collect();
    Linked { label, frozen }
}

fn strong_links<N: Neighbours>(input: &Input<'_, N>) -> Vec<(usize, usize)> {
    let mut links = Vec::new();
    for face in (0..input.len()).filter(|&face| input.is_new(face) && input.is_good(face)) {
        for (neighbour, similarity) in input.neighbours_of(face) {
            if similarity >= STRONG_LINK
                && input.is_good(neighbour)
                && (!input.is_new(neighbour) || neighbour > face)
                && input.file(neighbour) != input.file(face)
            {
                links.push((similarity, face, neighbour));
            }
        }
    }
    links.sort_by(|x, y| y.0.total_cmp(&x.0).then(x.1.cmp(&y.1)).then(x.2.cmp(&y.2)));
    links
        .into_iter()
        .map(|(_, face, neighbour)| (face, neighbour))
        .collect()
}
