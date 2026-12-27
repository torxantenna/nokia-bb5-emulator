//! The commands of `bb5`, as typed. The last test needs the firmware package in `BB5_FIRMWARE`.

use std::path::PathBuf;
use std::process::Command;

/// A folder of its own for each test.
struct Folder(PathBuf);

impl Folder {
    fn new(name: &str) -> Folder {
        let folder = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(name);
        let _ = std::fs::remove_dir_all(&folder);
        std::fs::create_dir_all(&folder).unwrap();
        Folder(folder)
    }

    /// What a command prints, or its error. Words are split at `|`.
    fn bb5(&self, words: &str) -> Result<String, String> {
        let out = Command::new(env!("CARGO_BIN_EXE_bb5")).args(words.split('|')).current_dir(&self.0).output().unwrap();
        let text = |bytes| String::from_utf8(bytes).unwrap();
        if out.status.success() { Ok(text(out.stdout)) } else { Err(text(out.stderr)) }
    }

    fn read(&self, name: &str) -> Vec<u8> {
        std::fs::read(self.0.join(name)).unwrap()
    }
}

#[test]
fn memory_cards() {
    let f = Folder::new("cards");
    let photo: Vec<u8> = (0..100_000u32).map(|i| (i * i >> 7) as u8).collect();
    std::fs::write(f.0.join("photo.png"), &photo).unwrap();
    f.bb5("card|new|a.card|16").unwrap();
    assert!(f.bb5("card|new|a.card|16").unwrap_err().contains("exists already"));
    f.bb5("card|add|a.card|photo.png").unwrap();
    f.bb5("card|add|a.card|photo.png|Other/Näme.png").unwrap();
    let list = f.bb5("card|list|a.card").unwrap();
    assert!(list.contains("100000 Images/photo.png") && list.contains("100000 Other/Näme.png"), "{list}");
    f.bb5("card|get|a.card|Other/Näme.png|back.png").unwrap();
    assert!(f.read("back.png") == photo);
    f.bb5("card|remove|a.card|Images/photo.png").unwrap();
    assert!(!f.bb5("card|list|a.card").unwrap().contains("photo.png"));
    assert!(f.bb5("card|get|a.card|Images/photo.png").is_err());
    assert!(f.bb5("card|list|photo.png").is_err());
}

#[test]
fn sim_cards() {
    let f = Folder::new("sims");
    f.bb5("sim|new|a.sim").unwrap();
    f.bb5("sim|new|b.sim|42").unwrap();
    assert!(f.read("a.sim") != f.read("b.sim"));
    f.bb5("sim|add|a.sim|Zoë|+15550100").unwrap();
    f.bb5("sim|add|a.sim|Анна|5550101").unwrap();
    assert!(f.bb5("sim|add|a.sim|Nobody|not a number").is_err());
    f.bb5("sim|export|a.sim|all.vcf").unwrap();
    f.bb5("sim|import|b.sim|all.vcf").unwrap();
    let list = f.bb5("sim|list|b.sim").unwrap();
    assert!(list.contains("Zoë") && list.contains("+15550100") && list.contains("Анна"), "{list}");
    assert_eq!(list, f.bb5("sim|list|a.sim").unwrap());
    f.bb5("sim|remove|a.sim|1").unwrap();
    assert!(!f.bb5("sim|list|a.sim").unwrap().contains("Zoë"));
    assert!(f.bb5("sim|list|all.vcf").unwrap_err().contains("not a SIM"));
}

#[test]
fn mistakes_are_explained() {
    let f = Folder::new("mistakes");
    assert!(f.bb5("").unwrap_err().contains("usage"));
    assert!(f.bb5("run|missing.zip").unwrap_err().contains("missing.zip"));
    std::fs::write(f.0.join("bad.zip"), b"not a zip").unwrap();
    assert!(f.bb5("run|bad.zip").is_err());
    assert_eq!(f.bb5("--keys").unwrap().lines().count(), bb5_core::controls::CONTROLS.len());
}

#[test]
fn a_run_can_be_split_in_two() {
    let Ok(zip) = std::env::var("BB5_FIRMWARE") else {
        eprintln!("SKIPPED: BB5_FIRMWARE is not set");
        return;
    };
    let f = Folder::new("runs");
    assert!(f.bb5(&format!("info|{zip}")).unwrap().contains("version 03.43"));
    let run = |more: &str| f.bb5(&format!("run|{zip}|--quiet|--no-sim|--clock|2026-12-25 14:30|{more}")).unwrap();
    let print = |out: &str| out.lines().find(|l| l.starts_with("fingerprint")).unwrap().to_string();
    let whole = run("--count|1_920_000_000|--sound|whole.wav|--screens|whole");
    run("--count|1_200_000_000|--save|half.phone");
    let half = run("--count|1_920_000_000|--load|half.phone|--screens|half");
    assert_eq!(print(&whole), print(&half));
    assert!(f.read("whole-main.ppm") == f.read("half-main.ppm"));
    // The sound of 20 seconds, whatever was in it, except for the last moment.
    let samples = (f.read("whole.wav").len() - 44) / 4;
    assert!((20 * 48_000 - 9_600..=20 * 48_000).contains(&samples), "{samples} samples");
}
