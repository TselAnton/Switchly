use std::fs;
use switchly::remove::*;
#[test]
fn only_remove_owned_files_after_confirmation() {
    let root = std::env::temp_dir().join(format!("switchly-remove-{}", std::process::id()));
    for choice in [Choice::Cancel, Choice::Keep, Choice::All] {
        let public = root.join("settings");
        let private = root.join("private");
        fs::create_dir_all(&public).unwrap();
        fs::create_dir_all(&private).unwrap();
        fs::write(public.join("other"), b"user").unwrap();
        fs::write(public.join("settings.json"), b"settings").unwrap();
        fs::write(private.join("trust.dat"), b"trust").unwrap();
        cleanup(&public, &private, choice).unwrap();
        assert!(public.join("other").exists());
        assert_eq!(public.join("settings.json").exists(), choice != Choice::All);
        assert_eq!(private.join("trust.dat").exists(), choice == Choice::Cancel);
    }
    fs::remove_dir_all(root).unwrap();
}
