//! RSX shader precompilation entry point.
//!
//! The PS3 port has no RSX shader parser, translator or shader cache writer
//! yet, so there is nothing to compile. The launcher calls [`precompile`] for
//! both the pre-launch "Compile Shaders" action and the "compile shaders on
//! launch" option. It checks that the disc image can be opened, then fails
//! loudly with the missing feature instead of reporting a false success.

use crate::{DiscImage, Error, Result};
use std::path::Path;

fn unsupported() -> Error {
    Error::Unsupported(
        "RSX shader translation is not implemented: this build has no RSX shader parser, translator or shader cache writer, so no shaders were compiled"
            .into(),
    )
}

/// Precompile the shaders of a PS3 disc image into `cache_dir`.
///
/// Fails loudly until an RSX shader translator exists.
pub fn precompile(iso: &Path, cache_dir: &Path) -> Result<()> {
    let _disc = DiscImage::open(iso)?;
    let _ = cache_dir;
    Err(unsupported())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shader_compiler_is_reported_as_not_implemented() {
        let err = unsupported().to_string();
        assert!(err.contains("unsupported"), "{err}");
        assert!(err.contains("RSX shader translation is not implemented"), "{err}");
    }

    #[test]
    fn precompile_checks_the_disc_image_first() {
        let missing = std::env::temp_dir().join("tombox-ps3-shader-no-such-disc.img");
        let _ = std::fs::remove_file(&missing);
        let err = precompile(&missing, &std::env::temp_dir()).unwrap_err().to_string();
        assert!(!err.contains("RSX shader translation"), "{err}");

        let not_disc = std::env::temp_dir().join("tombox-ps3-shader-not-a-disc.img");
        std::fs::write(&not_disc, b"not a disc image").unwrap();
        let err = precompile(&not_disc, &std::env::temp_dir()).unwrap_err().to_string();
        let _ = std::fs::remove_file(&not_disc);
        assert!(!err.contains("RSX shader translation"), "{err}");
    }
}
