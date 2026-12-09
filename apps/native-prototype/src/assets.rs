use std::borrow::Cow;

use gpui_kit::{AssetSource, Result, SharedString, assets::Assets};

gpui_kit::assets::icon_assets!(
    ExtraIcons,
    [
        Archive,
        ArrowLeftRight,
        CircleQuestionMark,
        Columns2,
        Columns3,
        Ellipsis,
        FileArchive,
        FileCode,
        FileDiff,
        FileImage,
        FileOutput,
        GitBranch,
        Hash,
        Image,
        Link,
        List,
        LockKeyhole,
        LockKeyholeOpen,
        Monitor,
        Redo2,
        RefreshCw,
        Save,
        SearchCode,
        SquareCheck,
        Trash,
        Undo2
    ]
);

pub(crate) struct AppAssets;

pub(crate) const CHANGE_COPY_ICON: &str = "icons/change-copy.svg";
const CHANGE_COPY_SVG: &[u8] = br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 20 20" width="16" height="16"><path d="M3 8.75h8V5l5 5-5 5v-3.75H3Z"/></svg>"#;

impl AssetSource for AppAssets {
    fn load(&self, path: &str) -> Result<Option<Cow<'static, [u8]>>> {
        if path == CHANGE_COPY_ICON {
            return Ok(Some(Cow::Borrowed(CHANGE_COPY_SVG)));
        }
        match ExtraIcons.load(path)? {
            Some(svg) => Ok(Some(svg)),
            None => Assets.load(path),
        }
    }

    fn list(&self, prefix: &str) -> Result<Vec<SharedString>> {
        let mut paths = Assets.list(prefix)?;
        paths.extend(ExtraIcons.list(prefix)?);
        if CHANGE_COPY_ICON.starts_with(prefix) {
            paths.push(CHANGE_COPY_ICON.into());
        }
        paths.sort_unstable();
        paths.dedup();
        Ok(paths)
    }
}

#[cfg(test)]
mod tests {
    use gpui_kit::assets::IconName;

    use super::*;

    #[test]
    fn workspace_icons_are_embedded_in_the_running_apps_asset_source() {
        assert!(
            AppAssets
                .list("icons/")
                .unwrap()
                .iter()
                .any(|p| p.as_ref() == CHANGE_COPY_ICON)
        );
        assert_eq!(
            AppAssets.load(CHANGE_COPY_ICON).unwrap().as_deref(),
            Some(CHANGE_COPY_SVG)
        );
        for icon in [
            IconName::ArrowLeft,
            IconName::ArrowLeftRight,
            IconName::ArrowRight,
            IconName::Archive,
            IconName::CircleQuestionMark,
            IconName::Columns2,
            IconName::Columns3,
            IconName::Ellipsis,
            IconName::FileDiff,
            IconName::GitBranch,
            IconName::Hash,
            IconName::Image,
            IconName::File,
            IconName::Folder,
            IconName::FolderOpen,
            IconName::FileArchive,
            IconName::FileCode,
            IconName::FileImage,
            IconName::FileOutput,
            IconName::Link,
            IconName::List,
            IconName::Copy,
            IconName::LockKeyhole,
            IconName::LockKeyholeOpen,
            IconName::Minus,
            IconName::Monitor,
            IconName::Moon,
            IconName::Plus,
            IconName::Square,
            IconName::SquareCheck,
            IconName::ChevronDown,
            IconName::ChevronRight,
            IconName::ChevronUp,
            IconName::Close,
            IconName::Redo2,
            IconName::RefreshCw,
            IconName::Save,
            IconName::Settings,
            IconName::Sun,
            IconName::SearchCode,
            IconName::Trash,
            IconName::TriangleAlert,
            IconName::Undo2,
        ] {
            let path = icon.path();
            let bytes = AppAssets.load(&path).unwrap().unwrap();
            assert!(bytes.windows(4).any(|window| window == b"<svg"), "{path}");
        }
    }
}
