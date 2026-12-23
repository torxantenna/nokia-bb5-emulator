use crate::{Container, Error, FlashImage, Result};
use std::io::{Cursor, Read};

/// The three files of one firmware version.
#[derive(Clone, Default)]
pub struct FirmwareSet {
    pub version: String,
    pub mcusw: Vec<u8>,
    pub ppm: Option<Vec<u8>>,
    pub content: Option<Vec<u8>>,
}

impl FirmwareSet {
    pub fn flash(&self, size: usize) -> Result<FlashImage> {
        let mut flash = FlashImage::erased(size);
        for file in [Some(&self.mcusw), self.ppm.as_ref(), self.content.as_ref()].into_iter().flatten() {
            flash.program(&Container::parse(file)?)?;
        }
        Ok(flash)
    }
}

/// Every firmware version found in a zip, oldest first.
pub struct Package {
    pub sets: Vec<FirmwareSet>,
}

impl Package {
    pub fn from_zip(zip: &[u8]) -> Result<Self> {
        let fail = |e: &dyn std::fmt::Display| Error::Package(format!("cannot read zip: {e}"));
        let mut archive = zip::ZipArchive::new(Cursor::new(zip)).map_err(|e| fail(&e))?;
        let mut sets: Vec<FirmwareSet> = Vec::new();
        for i in 0..archive.len() {
            let mut entry = archive.by_index(i).map_err(|e| fail(&e))?;
            let path = entry.name().to_owned();
            let file = path.rsplit('/').next().unwrap_or("");
            // rm289__03.43.mcusw
            let Some((version, kind)) = file.split_once("__").and_then(|(_, r)| r.rsplit_once('.')) else {
                continue;
            };
            if !["mcusw", "ppm_", "image_"].iter().any(|p| kind.starts_with(p)) {
                continue;
            }
            let mut data = Vec::with_capacity(entry.size() as usize);
            entry.read_to_end(&mut data).map_err(|e| fail(&e))?;
            let at = sets.iter().position(|s| s.version == version).unwrap_or_else(|| {
                sets.push(FirmwareSet { version: version.into(), ..Default::default() });
                sets.len() - 1
            });
            match kind.as_bytes()[0] {
                b'm' => sets[at].mcusw = data,
                b'p' => sets[at].ppm = Some(data),
                _ => sets[at].content = Some(data),
            }
        }
        sets.retain(|s| !s.mcusw.is_empty());
        sets.sort_by(|a, b| a.version.cmp(&b.version));
        if sets.is_empty() {
            return Err(Error::Package("no .mcusw firmware file in the zip".into()));
        }
        Ok(Package { sets })
    }

    /// The requested version, or the newest one.
    pub fn select(&self, version: Option<&str>) -> Option<&FirmwareSet> {
        match version {
            Some(v) => self.sets.iter().find(|s| s.version == v),
            None => self.sets.last(),
        }
    }
}
