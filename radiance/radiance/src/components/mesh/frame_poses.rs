//! Only VBO data can be shared. A model transform, shader uniforms, event
//! cursors and all combat state stay with the individual actor.
use super::PendingMorph;
use std::{cell::RefCell, rc::Rc};

#[derive(Default)]
pub(crate) struct FramePoses {
    // A full battle has at most eleven actor slots. Evicting an entry for a
    // multi-mesh actor only costs a fresh upload. Never retain VBOs past this pass.
    entries: [Option<(PendingMorph, u32)>; 16],
    pub uploads: usize,
    pub hits: usize,
}

impl FramePoses {
    pub fn vertex_buffer(
        &mut self,
        pending: &RefCell<Option<PendingMorph>>,
        own: u32,
        upload: impl FnOnce(&PendingMorph),
    ) -> u32 {
        let Some(pose) = pending.take() else { return own };
        for (other, vbo) in self.entries.iter().flatten() {
            if Rc::ptr_eq(&pose.clip, &other.clip)
                && pose.index == other.index
                && pose.time.to_bits() == other.time.to_bits()
            {
                // The owner can be culled or change actions next frame. Keep
                // our own pending pose even if our animation clock is paused.
                pending.replace(Some(pose));
                self.hits += 1;
                return *vbo;
            }
        }
        upload(&pose);
        self.entries[self.uploads % self.entries.len()] = Some((pose, own));
        self.uploads += 1;
        own
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::components::mesh::animated_mesh::MorphClip;

    #[test]
    fn sharing_requires_the_same_clip_mesh_and_exact_timestamp() {
        let mut frame = FramePoses::default();
        let clip = Rc::new(MorphClip::default());
        let queue = |clip, index, time| RefCell::new(Some(PendingMorph { clip, index, time }));
        let owner = queue(clip.clone(), 0, 0.5);
        assert_eq!(frame.vertex_buffer(&owner, 1, |_| {}), 1);
        assert!(owner.borrow().is_none());
        let peer = queue(clip.clone(), 0, 0.5);
        assert_eq!(frame.vertex_buffer(&peer, 2, |_| panic!("duplicate upload")), 1);
        let later = queue(clip.clone(), 0, f32::from_bits(0.5f32.to_bits() + 1));
        assert_eq!(frame.vertex_buffer(&later, 3, |_| {}), 3);
        let mesh = queue(clip, 1, 0.5);
        assert_eq!(frame.vertex_buffer(&mesh, 4, |_| {}), 4);
        let other = queue(Rc::new(MorphClip::default()), 0, 0.5);
        assert_eq!(frame.vertex_buffer(&other, 5, |_| {}), 5);
        assert_eq!((frame.uploads, frame.hits), (4, 1));
        // On the next frame the first actor is gone and the peer is paused.
        let mut next = FramePoses::default();
        assert_eq!(next.vertex_buffer(&peer, 2, |p| assert_eq!(p.time, 0.5)), 2);
        assert_eq!(next.vertex_buffer(&peer, 2, |_| panic!("no pending pose")), 2);
        assert_eq!((next.uploads, next.hits), (1, 0));
    }

    #[test]
    fn full_cache_eviction_does_not_substitute_an_unrelated_buffer() {
        let mut frame = FramePoses::default();
        let clip = Rc::new(MorphClip::default());
        for i in 0..40 {
            let pose = PendingMorph { clip: clip.clone(), index: i % 20, time: 0. };
            let vbo = i as u32 + 1;
            assert_eq!(frame.vertex_buffer(&RefCell::new(Some(pose)), vbo, |_| {}), vbo);
        }
        assert_eq!((frame.uploads, frame.hits), (40, 0));
    }
}
