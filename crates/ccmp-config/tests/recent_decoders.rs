use ccmp_config::native::SettingsFile;
use serde_json::json;

#[test]
fn unreadable_history_entries_do_not_hide_other_comparisons_or_preferences() {
    let temp = tempfile::tempdir().unwrap();
    let file = SettingsFile::new(temp.path().join("settings.json"));
    let roots = ["first", "second"].map(|name| temp.path().join(name));
    let valid = |index: usize| json!({"kind":"repository", "paths":[roots[index]]});
    let mixed = json!([valid(0), {"kind":"future", "paths":[]}, null, {"kind":"text"}, valid(1)]);
    for (history, expected) in [(mixed, roots.to_vec()), (json!("unusable"), vec![])] {
        let bytes = serde_json::to_vec(&json!({"recent":history, "text":{"fontSize":19}})).unwrap();
        std::fs::write(file.path(), &bytes).unwrap();
        let settings = file.read().unwrap();
        assert_eq!(settings.text.font_size, 19);
        let paths: Vec<_> = settings
            .recent
            .iter()
            .flat_map(|entry| entry.paths.clone())
            .collect();
        assert_eq!(paths, expected);
        assert_eq!(std::fs::read(file.path()).unwrap(), bytes);
    }
}

#[test]
fn old_profiles_and_unusable_decoder_hints_keep_their_paths_and_open_modes() {
    let temp = tempfile::tempdir().unwrap();
    let profile = temp.path().join("settings.json");
    let paths = ["左.txt", "右.txt"].map(|name| temp.path().join(name));
    let legacy = json!({ "kind": "text", "autoDetect": true, "paths": paths });
    for hint in [
        None,
        Some(json!(null)),
        Some(json!("GB2312")),
        Some(json!([42, "UTF-8"])),
        Some(json!(["GB2312"])),
        Some(json!([null, "future-codec"])),
        Some(json!([null, null])),
    ] {
        let mut entry = legacy.clone();
        if let Some(hint) = hint {
            entry["encodings"] = hint;
        }
        let file = SettingsFile::new(profile.clone());
        std::fs::write(&profile, json!({ "recent": [entry] }).to_string()).unwrap();
        let settings = file.read().unwrap();
        assert_eq!(settings.recent.len(), 1);
        let item = &settings.recent[0];
        assert_eq!(item.paths, paths);
        assert!(item.auto_detect && item.encodings.is_empty());
        file.write(1, &settings).unwrap();
        let stored: serde_json::Value =
            serde_json::from_slice(&std::fs::read(&profile).unwrap()).unwrap();
        assert!(stored["recent"][0].get("encodings").is_none());
    }
}
