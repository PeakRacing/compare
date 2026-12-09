use std::{
    collections::HashMap,
    path::Path,
    sync::{
        Arc, Mutex,
        atomic::{AtomicU64, Ordering},
    },
};

use ccmp_service::{FolderRevision, FolderStore, InputAccess, raster::RasterSource};

pub(super) struct ImageSnapshot {
    pub paths: [String; 2],
    pub inputs: [RasterSource; 2],
    pub protected: bool,
    leases: [Option<Arc<dyn Send + Sync>>; 2],
}

impl ImageSnapshot {
    pub fn open(
        paths: [String; 2],
        folders: &FolderStore,
        at: Option<FolderRevision>,
    ) -> Result<Self, String> {
        let files = paths.each_ref().map(Path::new);
        let access = match at {
            Some(at) => folders
                .inputs_at(at, files)?
                .try_into()
                .map_err(|_| "expected two folder inputs")?,
            None => {
                let [left, right] = files.map(|path| {
                    folders.lease_for_file(path).map(|lease| InputAccess {
                        lease,
                        ..Default::default()
                    })
                });
                [left?, right?]
            }
        };
        let inputs = Self::read(&paths)?;
        Ok(Self {
            paths,
            inputs,
            protected: access.iter().any(InputAccess::is_protected),
            leases: access.map(|access| access.lease),
        })
    }

    pub fn read(paths: &[String; 2]) -> Result<[RasterSource; 2], String> {
        Ok([
            RasterSource::open(Path::new(&paths[0]))?,
            RasterSource::open(Path::new(&paths[1]))?,
        ])
    }
}

#[derive(Default)]
pub(super) struct ImageSessions {
    next_id: AtomicU64,
    snapshots: Mutex<HashMap<u64, ImageSession>>,
}

pub(super) struct ImageSession {
    paths: [String; 2],
    pending: Option<[RasterSource; 2]>,
    _leases: [Option<Arc<dyn Send + Sync>>; 2],
}

impl ImageSessions {
    pub fn insert(&self, snapshot: ImageSnapshot) -> Result<u64, String> {
        let id = self.next_id.fetch_add(1, Ordering::Relaxed) + 1;
        self.snapshots
            .lock()
            .map_err(|_| "image registry unavailable")?
            .insert(
                id,
                ImageSession {
                    paths: snapshot.paths,
                    pending: Some(snapshot.inputs),
                    _leases: snapshot.leases,
                },
            );
        Ok(id)
    }

    // The tab owns one diff promise. Move its input bytes to the worker and
    // keep only the extraction leases until the user closes the tab.
    pub fn take_inputs(&self, id: u64, paths: &[String; 2]) -> Result<[RasterSource; 2], String> {
        let mut snapshots = self
            .snapshots
            .lock()
            .map_err(|_| "image registry unavailable")?;
        let snapshot = snapshots.get_mut(&id).ok_or("image comparison is closed")?;
        if &snapshot.paths != paths {
            return Err("image comparison inputs have changed".into());
        }
        snapshot
            .pending
            .take()
            .ok_or_else(|| "image comparison already started".into())
    }

    pub fn detach(&self, id: u64) -> Result<Option<ImageSession>, String> {
        Ok(self
            .snapshots
            .lock()
            .map_err(|_| "image registry unavailable")?
            .remove(&id))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use base64::Engine as _;
    use image::{Rgba, RgbaImage};

    #[test]
    fn pixel_diff_compares_the_first_displayed_apng_frame() {
        let temp = tempfile::tempdir().unwrap();
        let files = ["动画.png", "首帧.png"].map(|name| temp.path().join(name));
        let paths = files
            .each_ref()
            .map(|path| path.to_string_lossy().into_owned());
        std::fs::write(
            &files[0],
            include_bytes!("../../../../tests/fixtures/apng-default-image.png"),
        )
        .unwrap();
        let first_frame = RgbaImage::from_pixel(2, 1, Rgba([0, 0, 255, 255]));
        first_frame.save(&files[1]).unwrap();
        let inputs = ImageSnapshot::read(&paths).unwrap();
        let diff = crate::diff_images(&inputs).unwrap();
        assert_eq!(
            (diff.width, diff.height, diff.total, diff.different),
            (2, 1, 2, 0)
        );
        assert!(diff.data_url.is_some());
    }

    #[test]
    fn picture_preview_and_pixel_diff_use_the_oriented_canvas_size() {
        let temp = tempfile::tempdir().unwrap();
        let files = ["带方向的动画.png", "竖版首帧.png"].map(|name| temp.path().join(name));
        let paths = files
            .each_ref()
            .map(|path| path.to_string_lossy().into_owned());
        let animated = include_bytes!("../../../../tests/fixtures/apng-exif-rotation.png");
        std::fs::write(&files[0], animated).unwrap();
        RgbaImage::from_pixel(1, 2, Rgba([0, 0, 255, 255]))
            .save(&files[1])
            .unwrap();
        let inputs = ImageSnapshot::read(&paths).unwrap();
        let preview = crate::load_image_info(&paths[0], &inputs[0]).unwrap();
        assert_eq!((preview.width, preview.height), (1, 2));
        let encoded = preview
            .data_url
            .strip_prefix("data:image/png;base64,")
            .unwrap();
        assert_eq!(
            base64::engine::general_purpose::STANDARD
                .decode(encoded)
                .unwrap(),
            animated
        );
        let diff = crate::diff_images(&inputs).unwrap();
        assert_eq!(
            (diff.width, diff.height, diff.total, diff.different),
            (1, 2, 2, 0)
        );
        let data_url = diff.data_url.unwrap();
        let png = base64::engine::general_purpose::STANDARD
            .decode(data_url.strip_prefix("data:image/png;base64,").unwrap())
            .unwrap();
        assert_eq!(
            image::load_from_memory(&png)
                .unwrap()
                .into_rgba8()
                .dimensions(),
            (1, 2)
        );
    }

    #[test]
    fn diff_and_preview_use_the_opened_bytes_across_replacement_and_close() {
        let temp = tempfile::tempdir().unwrap();
        let roots = ["左", "右"].map(|name| temp.path().join(name));
        for root in &roots {
            std::fs::create_dir(root).unwrap();
        }
        let files = roots.each_ref().map(|root| root.join("图.png"));
        let black = RgbaImage::from_pixel(3, 2, Rgba([0, 0, 0, 255]));
        let mut red = black.clone();
        red.put_pixel(1, 1, Rgba([255, 0, 0, 255]));
        black.save(&files[0]).unwrap();
        red.save(&files[1]).unwrap();

        let folders = FolderStore::default();
        let scan = folders.open(roots.to_vec(), Default::default()).unwrap();
        let paths = [0, 1].map(|side| {
            folders
                .file_path(scan.revision(), scan.children[0].id, side)
                .unwrap()
                .into_os_string()
                .into_string()
                .unwrap()
        });
        let store = ImageSessions::default();
        let first = ImageSnapshot::open(paths.clone(), &folders, Some(scan.revision())).unwrap();
        assert!(!first.protected);
        let id = store.insert(first).unwrap();
        assert!(
            store
                .take_inputs(id, &[paths[1].clone(), paths[0].clone()])
                .is_err()
        );
        let displayed = store.take_inputs(id, &paths).unwrap();
        assert!(store.take_inputs(id, &paths).is_err());
        black.save(&files[1]).unwrap();
        let refreshed = folders.refresh(scan.revision(), None).unwrap();
        assert!(ImageSnapshot::open(paths.clone(), &folders, Some(scan.revision())).is_err());
        let reopened =
            ImageSnapshot::open(paths.clone(), &folders, Some(refreshed.revision())).unwrap();
        let newer = store.insert(reopened).unwrap();
        std::fs::remove_file(&files[0]).unwrap();
        std::fs::remove_file(&files[1]).unwrap();
        drop(store.detach(id).unwrap());
        assert!(store.take_inputs(id, &paths).is_err());
        let preview = crate::load_image_info(&paths[1], &displayed[1]).unwrap();
        let data = preview
            .data_url
            .strip_prefix("data:image/png;base64,")
            .unwrap();
        let bytes = base64::engine::general_purpose::STANDARD
            .decode(data)
            .unwrap();
        assert_eq!(image::load_from_memory(&bytes).unwrap().into_rgba8(), red);
        let old = crate::diff_images(&displayed).unwrap();
        let current = crate::diff_images(&store.take_inputs(newer, &paths).unwrap()).unwrap();
        assert_eq!((old.different, old.total, current.different), (1, 6, 0));
    }
}
