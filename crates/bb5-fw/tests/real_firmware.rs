//! Checks against the real update package. Set BB5_FIRMWARE to the zip to run it.
use bb5_fw::{Container, Package};

#[test]
fn package_matches_its_table_of_contents() {
    let Ok(path) = std::env::var("BB5_FIRMWARE") else {
        eprintln!("SKIPPED: BB5_FIRMWARE is not set");
        return;
    };
    let package = Package::from_zip(&std::fs::read(path).unwrap()).unwrap();
    let versions: Vec<_> = package.sets.iter().map(|s| s.version.as_str()).collect();
    assert_eq!(versions, ["03.31", "03.43"]);
    for set in &package.sets {
        let toc = set.flash(64 << 20).unwrap().toc().unwrap();
        let mcusw = Container::parse(&set.mcusw).unwrap();
        for b in &mcusw.blocks {
            let Some(name) = &b.name else { continue };
            let entry = toc.iter().find(|e| &e.name == name).unwrap_or_else(|| panic!("{name} not in TOC"));
            assert_eq!(entry.address, b.address, "{name}");
        }
        for name in ["PPM", "NPC", "HWC", "CCC"] {
            assert!(toc.iter().any(|e| e.name == name), "{name}");
        }
        let ppm = Container::parse(set.ppm.as_ref().unwrap()).unwrap();
        assert_eq!(ppm.blocks[0].address, toc.iter().find(|e| e.name == "PPM").unwrap().address);
        Container::parse(set.content.as_ref().unwrap()).unwrap();
    }
}
