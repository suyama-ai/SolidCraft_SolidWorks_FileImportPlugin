mod design;
mod native_cad;

const MAX_STEP_BYTES: usize = 512 << 20;
const MAX_DESIGN_BYTES: u64 = 256 << 20;

#[cfg(target_arch = "wasm32")]
mod guest {
    wit_bindgen::generate!({ path: "wit", world: "importer-plugin" });

    use self::craft::plugin::types::{FieldFailure, PluginError};
    use self::craft::plugin::{control, design, source};
    use self::exports::craft::plugin::importer::Guest;
    use crate::{MAX_DESIGN_BYTES, MAX_STEP_BYTES};
    use std::io::{self, Write};

    const CHUNK: usize = 1 << 20;
    struct Importer;

    impl Guest for Importer {
        fn import_file(entry: String, file: source::FileInfo, _options: String) -> Result<String, PluginError> {
            let expected = match entry.as_str() {
                "part" => "sldprt",
                "assembly" => "sldasm",
                _ => return Err(invalid("entry", "unknown SolidWorks import entry")),
            };
            if !file.name.rsplit_once('.').is_some_and(|(_, ext)| ext.eq_ignore_ascii_case(expected)) {
                return Err(invalid("file", format!("expected a .{expected} file")));
            }
            control::progress(0.0, "Reading SolidWorks file");
            let bytes = read("", file.size)?;
            let (converted, report) = crate::design::convert(&file.name, &bytes, |name| {
                if name.contains(['/', '\\', ':']) {
                    return Err(invalid("file", "assembly references must be sibling files"));
                }
                let path = source::resolve(name)?.ok_or_else(|| invalid("file", format!("missing referenced part {name}")))?;
                let size = source::size(&path)?.ok_or_else(|| invalid("file", format!("missing referenced part {name}")))?;
                control::progress(0.25, "Reading a referenced SolidWorks part");
                read(&path, size)
            })?;
            control::progress(0.9, "Writing the SolidCraft design");
            let mut writer = DesignWriter { buffer: Vec::with_capacity(CHUNK), size: 0, error: None };
            if let Err(error) = serde_json::to_writer(&mut writer, &converted) {
                return Err(writer.error.take().unwrap_or_else(|| invalid("design", error.to_string())));
            }
            writer.send()?;
            control::progress(1.0, "SolidWorks file converted");
            Ok(report.to_string())
        }
    }

    fn read(path: &str, size: u64) -> Result<Vec<u8>, PluginError> {
        if size == 0 || size > MAX_STEP_BYTES as u64 {
            return Err(invalid("file", "SolidWorks input is empty or exceeds the 512 MiB file limit"));
        }
        let mut bytes = Vec::new();
        while (bytes.len() as u64) < size {
            let remaining = size - bytes.len() as u64;
            let chunk = source::read(path, bytes.len() as u64, remaining.min(CHUNK as u64) as u32)?;
            if chunk.is_empty() || chunk.len() as u64 > remaining {
                return Err(invalid("file", "SolidWorks input changed or ended while reading"));
            }
            bytes.extend_from_slice(&chunk);
        }
        Ok(bytes)
    }

    pub(super) fn invalid(field: &str, reason: impl Into<String>) -> PluginError {
        PluginError::InvalidInput(FieldFailure { field: field.into(), reason: reason.into() })
    }

    struct DesignWriter {
        buffer: Vec<u8>,
        size: u64,
        error: Option<PluginError>,
    }

    impl DesignWriter {
        fn send(&mut self) -> Result<(), PluginError> {
            if !self.buffer.is_empty() {
                design::write(&self.buffer)?;
                self.buffer.clear();
            }
            Ok(())
        }
    }

    impl Write for DesignWriter {
        fn write(&mut self, mut bytes: &[u8]) -> io::Result<usize> {
            let len = bytes.len();
            if len as u64 > MAX_DESIGN_BYTES - self.size {
                self.error = Some(invalid("design", "the SolidCraft design exceeds 256 MiB"));
                return Err(io::Error::other("design size limit"));
            }
            while !bytes.is_empty() {
                let n = bytes.len().min(CHUNK - self.buffer.len());
                self.buffer.extend_from_slice(&bytes[..n]);
                bytes = &bytes[n..];
                if self.buffer.len() == CHUNK && let Err(error) = self.send() {
                    self.error = Some(error);
                    return Err(io::Error::other("SolidCraft refused design data"));
                }
            }
            self.size += len as u64;
            Ok(len)
        }

        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }

    export!(Importer);
}

#[cfg(target_arch = "wasm32")]
type ConversionError = guest::craft::plugin::types::PluginError;
#[cfg(not(target_arch = "wasm32"))]
type ConversionError = String;

fn invalid(reason: impl Into<String>) -> ConversionError {
    #[cfg(target_arch = "wasm32")]
    return guest::invalid("file", reason);
    #[cfg(not(target_arch = "wasm32"))]
    reason.into()
}
