use std::path::PathBuf;

use gpui_kit::{App, AppContext, PathPromptOptions, Task, Window};

#[derive(Clone, Copy)]
pub(crate) enum ExportFormat {
    Comparison,
    Patch,
}

impl ExportFormat {
    fn options(self) -> (&'static str, &'static str, &'static [&'static str]) {
        match self {
            Self::Comparison => (
                "comparison.meldcmp",
                tr!("比较会话文件", "Comparison session"),
                &["meldcmp"],
            ),
            Self::Patch => ("changes.patch", tr!("补丁", "Patch"), &["patch", "diff"]),
        }
    }

    pub(crate) fn pick_destination(
        self,
        window: &Window,
        cx: &mut App,
    ) -> Task<Result<Option<PathBuf>, String>> {
        let (name, filter, extensions) = self.options();
        #[cfg(all(any(windows, target_os = "macos", target_os = "linux"), not(test)))]
        {
            // The shell applies the default extension before asking about overwriting.
            let dialog = rfd::AsyncFileDialog::new()
                .set_parent(window)
                .set_file_name(name)
                .add_filter(filter, extensions);
            cx.background_spawn(async move {
                Ok(dialog.save_file().await.map(|file| file.path().to_owned()))
            })
        }
        #[cfg(any(not(any(windows, target_os = "macos", target_os = "linux")), test))]
        {
            let _ = (window, filter, extensions);
            let directory = std::env::current_dir().unwrap_or_else(|_| PathBuf::from("."));
            let prompt = cx.prompt_for_new_path(&directory, Some(name));
            cx.background_spawn(async move {
                match prompt.await {
                    Ok(result) => result.map_err(|error| error.to_string()),
                    Err(_) => Ok(None),
                }
            })
        }
    }
}

pub(crate) fn pick_paths(
    options: PathPromptOptions,
    filter: Option<(&'static str, &'static [&'static str])>,
    window: &Window,
    cx: &mut App,
) -> Task<Result<Option<Vec<PathBuf>>, String>> {
    #[cfg(all(any(windows, target_os = "macos", target_os = "linux"), not(test)))]
    {
        // Bind the shell dialog to the window that requested it. The stock
        // GPUI Windows prompt uses its text as the OK button label.
        let mut dialog = rfd::AsyncFileDialog::new().set_parent(window);
        if let Some(title) = options.prompt.as_deref() {
            dialog = dialog.set_title(title);
        }
        if let Some((name, extensions)) = filter {
            dialog = dialog.add_filter(name, extensions);
        }
        cx.background_spawn(async move {
            let files = match (options.directories, options.multiple) {
                (true, true) => dialog.pick_folders().await,
                (true, false) => dialog.pick_folder().await.map(|folder| vec![folder]),
                (false, true) => dialog.pick_files().await,
                (false, false) => dialog.pick_file().await.map(|file| vec![file]),
            };
            Ok(files.map(|files| {
                files
                    .into_iter()
                    .map(|file| file.path().to_owned())
                    .collect()
            }))
        })
    }
    #[cfg(any(not(any(windows, target_os = "macos", target_os = "linux")), test))]
    {
        let _ = (filter, window);
        let prompt = cx.prompt_for_paths(options);
        cx.background_spawn(async move {
            match prompt.await {
                Ok(result) => result.map_err(|error| error.to_string()),
                Err(_) => Ok(None),
            }
        })
    }
}

#[cfg(test)]
mod tests {
    use super::ExportFormat;

    #[test]
    fn export_dialogs_use_their_suggested_extension_as_the_shell_default() {
        for (format, suggested, allowed) in [
            (
                ExportFormat::Comparison,
                "comparison.meldcmp",
                &["meldcmp"][..],
            ),
            (ExportFormat::Patch, "changes.patch", &["patch", "diff"][..]),
        ] {
            let (name, _, extensions) = format.options();
            assert_eq!(name, suggested);
            assert_eq!(extensions, allowed);
            assert_eq!(name.rsplit_once('.').unwrap().1, extensions[0]);
        }
    }
}
