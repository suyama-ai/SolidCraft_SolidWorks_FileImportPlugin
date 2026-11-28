# SolidWorks File Import for SolidCraft

Open supported saved SolidWorks parts (`.SLDPRT`) and assemblies (`.SLDASM`)
in the SolidCraft desktop app. The plugin creates a new SolidCraft
design with embedded STEP B-reps in millimetres. Assembly occurrences keep
their saved rigid placement. Supported body and face colors carry into the design.
Supported assemblies also retain zero-thickness sheet bodies. A saved `.sc` works without the
original source files or plugin.

## Install

1. Open the [latest successful GitHub Actions run](https://github.com/crono2250/SolidCraft_SolidWorks_FileImportPlugin/actions/workflows/build.yml?query=is%3Asuccess).
   Under **Artifacts**, download **solidworks-file-import.zip**.
2. In SolidCraft, open **Preferences → Plugins** and set **Max plugin fuel**
   to at least 1000000000000 and apply the change before installing. The plugin
   requests this limit for large assemblies.
3. Select **Install** and choose the ZIP you downloaded. Allow the requested
   1 GiB memory and approve reading files beside the selected input for assemblies.
   The same WASM package works on desktop builds that support the `craft:plugin@0.2.0` importer API.
4. Open a part or assembly from **File → Open**. Unpack assemblies first and
   put every referenced `.SLDPRT` beside the `.SLDASM`. Save the result as `.sc`.

The importer is experimental. It reads the active saved representation, including
the validated compact analytic part subset and the saved Parasolid schema
`SCH_3501251_35102_13006` for assemblies and for standalone parts whose
circular boundaries require the source B-rep. Missing or conflicting references,
unsupported geometry, hidden unresolved occurrences, and flexible occurrences
are reported as errors. Wire-only geometry is omitted. Feature history, mates,
textures, and advanced appearances do not transfer. The importer runs only in
SolidCraft's desktop plugin host.

Standalone parts currently require solids. The importer compares volume and
outer bounds with the faceted display mesh as a consistency check. Differences
that leave both measurements unchanged, such as a shifted hole, can pass that
check. The saved B-rep supplies the exact shape when the importer uses it.

## Build and check

Use Rust 1.99.1 with `wasm32-unknown-unknown`, wasm-tools 1.254.0,
Python 3, and the latest stable SolidCraft CLI.

```sh
cargo build --release --locked --target wasm32-unknown-unknown
wasm-tools component new target/wasm32-unknown-unknown/release/solidworks_file_import.wasm -o solidworks-file-import.wasm
python scripts/package.py solidworks-file-import.wasm dist/solidworks-file-import.zip
python scripts/smoke.py /path/to/solidcraft-cli dist/solidworks-file-import.zip
```

CI checks the actual installer ZIP and invokes both importer entries in the
latest stable official CLI with generated inputs. The reference assemblies and their
converted designs are kept outside this repository.
