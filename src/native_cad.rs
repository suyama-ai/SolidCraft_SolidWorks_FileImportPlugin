pub(crate) mod assembly;
pub(crate) mod parasolid;
pub(crate) mod selection;
mod sldprt;

pub(crate) mod convert {
    use std::io::Cursor;

    use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodeDepth, DecodeMode, DecodePolicy, ResourceLimits, View};
    use cadmpeg_ir::codec::write::{EncodeInput, target::TargetRequest};
    use cadmpeg_ir::codec::{DecodeFailure, DecodeOptions, DecodeResult};
    use cadmpeg_ir::validate::validate_neutral_for_decode;
    use cadmpeg_registry::{DETECTION_PREFIX_LEN, Format, InputCatalog, ResolveSourceError, ResolvedSource, build_encoder, forced_input};

    const ACCEPTED: [&str; 1] = ["sldprt"];

    /// Caps for hostile input: cadmpeg's tight `service` profile, with our STEP size limit.
    pub(super) fn policy() -> DecodePolicy {
        DecodePolicy {
            mode: DecodeMode::Salvage,
            // In 0.6.3 the service profile admits eight million entities, retaining the
            // decompression, retained-byte and recursion caps for detailed parts/assemblies.
            limits: ResourceLimits { max_input_bytes: crate::MAX_STEP_BYTES as u64, ..ResourceLimits::service() },
        }
    }

    /// Decode `bytes` (a file called `name`, extension `ext`) with the codec cadmpeg detects from
    /// the bytes, else the one the extension names, if it is one of `accepted`. Returns the codec id
    /// and the decoded model.
    pub(super) fn decode(name: &str, ext: &str, bytes: &[u8], accepted: &[&str]) -> Result<(String, DecodeResult), String> {
        decode_at_depth(name, ext, bytes, accepted, DecodeDepth::Full)
    }

    fn decode_at_depth(name: &str, ext: &str, bytes: &[u8], accepted: &[&str], depth: DecodeDepth) -> Result<(String, DecodeResult), String> {
        let policy = policy();
        let catalog = InputCatalog::with_builtins();
        let codec = {
            let arena = DecodeArena::new();
            let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &policy).map_err(|e| e.to_string())?;
            let prefix = bytes.get(..DETECTION_PREFIX_LEN).unwrap_or(bytes);
            let resolved = catalog.resolve_seekable_source(&ctx, View::over_retained(prefix), &mut Cursor::new(bytes), None);
            let resolved = match resolved {
                Ok(ResolvedSource::Unrecognized | ResolvedSource::Cadir) | Err(ResolveSourceError::Ambiguous(_)) => {
                    match forced_input(ext).map_err(|e| e.to_string())? {
                        Some(forced) => catalog.resolve_source(&ctx, View::over_retained(prefix), Some(forced)),
                        None => Ok(ResolvedSource::Unrecognized),
                    }
                }
                other => other,
            };
            ctx.finish_session().map_err(|e| e.to_string())?;
            match resolved.map_err(|e| format!("{name}: {e}"))? {
                ResolvedSource::Native { codec, .. } => codec,
                _ => return Err(format!("{name}: unrecognised file contents")),
            }
        };
        let format = codec.id().as_str().to_string();
        if !accepted.contains(&format.as_str()) {
            return Err(format!("{name}: {format} files are not supported (FreeCAD .FCStd, Rhino .3dm and supported SolidWorks .sldprt parts)"));
        }

        // Decode in memory under the caps.
        let options = DecodeOptions { depth, policy };
        let decoded = codec.decode(&mut Cursor::new(bytes), &options).map_err(|e| match e {
            DecodeFailure::Codec(e) => format!("{name}: could not read this {format} file: {e}"),
            other => format!("{name}: {other}"),
        })?;
        Ok((format, decoded))
    }

    pub(crate) fn to_step(name: &str, bytes: &[u8]) -> Result<(String, Vec<String>), String> {
        to_step_inner(name, bytes)
    }

    fn to_step_inner(name: &str, bytes: &[u8]) -> Result<(String, Vec<String>), String> {
        let ext = name.rsplit_once('.').map(|(_, e)| e.to_ascii_lowercase()).unwrap_or_default();
        if ext != "sldprt" {
            return Err(format!("{name}: not supported (FreeCAD .FCStd, Rhino .3dm and supported SolidWorks .sldprt parts)"));
        }
        let depth = if ext == "sldprt" { DecodeDepth::Full } else { DecodeDepth::Geometry };
        let (format, decoded) = decode_at_depth(name, &ext, bytes, &ACCEPTED, depth)?;
        if ext == "sldprt" && format != "sldprt" {
            return Err(format!("{name}: the contents are not an SLDPRT part"));
        }
        let policy = policy();
        let (ir, report, fidelity) = decoded.into_parts();
        let mut warnings: Vec<String> = report.losses.iter().map(|l| format!("{}: {}", l.code, l.message)).collect();
                let (ir, report, fidelity, reference) = {
            let (mut ir, mut report, mut fidelity) = (ir, report, fidelity);
            let reference = if format == "sldprt" {
                let reference = super::sldprt::reference_points(&ir)?;
                let reference_volume = super::sldprt::reference_volume(&ir)?;

                let cached = super::sldprt::cached_part(&ir, &fidelity)?;
                let from_local_cache = cached.is_some();
                if let Some(cached) = cached {
                    let (_, recovered) = decode(name, "sldprt", &cached.input, &["sldprt"])?;
                    (ir, report, fidelity) = recovered.into_parts();
                    let painted = super::sldprt::restore_colors(&mut ir, &cached.geometry)?;
                    if painted > 0 {
                        warnings.push(format!("SLDPRT: restored source base colors on {painted} cached faces"));
                    }
                    warnings
                        .push("SLDPRT: restored the active imported part from its matching local body cache; feature history is not imported".into());
                }
                if let Err(error) = super::sldprt::normalize_cached(&mut ir, &reference) {
                    if from_local_cache || !report.geometry_transferred() {
                        return Err(error);
                    }
                    // The native saved B-rep carries the trim ranges even if the display mesh
                    // cannot distinguish two circular spans on the same underlying curve.
                    let step = super::sldprt::stored_solid(bytes, &ir)
                        .and_then(|step| {
                            super::sldprt::validate_step(&step, &reference, reference_volume, super::sldprt::StepSource::SavedSolid)?;
                            Ok(step)
                        })
                        .map_err(|native| format!("{error}; saved B-rep: {native}"))?;
                    warnings.push("SLDPRT: imported the exact boundaries from its active saved B-rep".into());
                    return Ok((super::name_unnamed_products(step, name), warnings));
                }
                Some((reference, reference_volume))
            } else {
                None
            };
            (ir, report, fidelity, reference)
        };
        if !report.geometry_transferred() {
            return Err(format!("{name}: no geometry could be read from this {format} file"));
        }
        // Validate the neutral model, as cadmpeg's own conversion does.
        let arena = DecodeArena::new();
        let ctx = DecodeContext::for_loaded_input(&arena, &policy, bytes.len() as u64).map_err(|e| e.to_string())?;
        let validation = validate_neutral_for_decode(&ctx, &ir, Vec::new()).map_err(|e| e.to_string())?;
        ctx.finish_session().map_err(|e| e.to_string())?;
        warnings.extend(validation.findings.iter().map(|f| format!("{}: {}", f.severity, f.message)));
        if !validation.is_ok() {
            return Err(format!("{name}: the {format} model is invalid ({} errors)", validation.error_count()));
        }

        // Write it as STEP AP214.
        let plan = build_encoder(Format::Step)
            .plan(EncodeInput::new(&ir, Some(&fidelity)), TargetRequest::Explicit("ap214"))
            .map_err(|e| format!("{name}: could not restate as STEP: {e}"))?;
        let losses = &plan.report().losses;
        if losses.iter().any(|l| l.code.to_string() == "step/export.no-exportable-solids") {
            return Err(format!("{name}: this {format} file has no solids that can be imported"));
        }
        warnings.extend(losses.iter().map(|l| format!("{}: {}", l.code, l.message)));
        let mut out = Vec::new();
        plan.write_to(&mut out).map_err(|e| e.to_string())?;
        let step = String::from_utf8(out).map_err(|e| e.to_string())?;
                if let Some((reference, reference_volume)) = reference {
            super::sldprt::validate_step(&step, &reference, reference_volume, super::sldprt::StepSource::AnalyticRecovery)?;
        }
        Ok((super::name_unnamed_products(step, name), warnings))
    }
}

/// cadmpeg's STEP writer calls a product it has no name for `cadmpeg_model`; name it after the
/// file instead (as plain STEP text: letters, digits, spaces, `-`, `_` and `.` only).
fn name_unnamed_products(step: String, file: &str) -> String {
    const PLACEHOLDER: &str = "'cadmpeg_model'";
    let stem: String = std::path::Path::new(file)
        .file_stem()
        .map(|s| s.to_string_lossy().chars().filter(|c| c.is_ascii_alphanumeric() || matches!(c, ' ' | '-' | '_' | '.')).collect())
        .unwrap_or_default();
    if stem.trim().is_empty() || !step.contains(PLACEHOLDER) { step } else { step.replace(PLACEHOLDER, &format!("'{stem}'")) }
}
