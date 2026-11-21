use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use serde::Serialize;
use serde_json::{Value, json};

use crate::native_cad::{assembly, convert as cad, parasolid, selection};
use crate::{ConversionError, MAX_STEP_BYTES, invalid};

type Matrix = [[f64; 4]; 4];
type Bounds = [[f64; 3]; 2];
type Result<T> = std::result::Result<T, ConversionError>;
const MAX_BODIES_PER_PART: usize = 10_000;
const MAX_EXPANDED_BODIES: usize = 20_000;

#[derive(Serialize)]
pub(crate) struct Design {
    format: &'static str,
    name: String,
    units: &'static str,
    params: [(); 0],
    features: Vec<Feature>,
    components: Vec<Component>,
    occurrences: Vec<Occurrence>,
    next_id: u64,
    next_component_color_index: u64,
}

#[derive(Serialize)]
struct Feature {
    id: u64,
    name: String,
    component: u64,
    #[serde(rename = "type")]
    kind: &'static str,
    file: String,
    step: Arc<str>,
}

#[derive(Serialize)]
struct Component {
    id: u64,
    name: String,
    parent: u64,
}

#[derive(Serialize)]
struct Occurrence {
    id: u64,
    component: u64,
    parent: u64,
    name: String,
    transform: Matrix,
    grounded: bool,
}

impl Design {
    fn new(name: &str) -> Self {
        Self {
            format: "solidcraft/57",
            name: name.rsplit_once('.').map_or(name, |(stem, _)| stem).into(),
            units: "mm",
            params: [],
            features: Vec::new(),
            components: Vec::new(),
            occurrences: Vec::new(),
            next_id: 1,
            next_component_color_index: 0,
        }
    }

    fn id(&mut self) -> u64 {
        let id = self.next_id;
        self.next_id += 1;
        id
    }

    fn feature(&mut self, component: u64, file: &str, step: Arc<str>) {
        let id = self.id();
        self.features.push(Feature { id, name: format!("Import {file}"), component, kind: "import", file: file.into(), step });
    }

    fn component(&mut self, parent: u64, name: String) -> u64 {
        let id = self.id();
        self.components.push(Component { id, name, parent });
        id
    }

    fn place(&mut self, parent: u64, component: u64, node: &assembly::AssemblyNode) {
        let id = self.id();
        self.occurrences.push(Occurrence { id, component, parent, name: node.name.clone(), transform: node.transform, grounded: true });
    }
}

#[derive(Clone, Copy, Default)]
struct BodyCount {
    solids: usize,
    surfaces: usize,
}

struct Part {
    step: Arc<str>,
    index: u32,
    bounds: Bounds,
    count: BodyCount,
}

struct Assembly<F> {
    load: F,
    inputs: BTreeMap<String, Vec<u8>>,
    parts: BTreeMap<(String, String), Part>,
    definitions: BTreeMap<(u64, String, String), u64>,
    input_bytes: usize,
    step_bytes: usize,
    counts: BodyCount,
    notes: BTreeSet<String>,
}

impl<F: FnMut(&str) -> Result<Vec<u8>>> Assembly<F> {
    fn place(&mut self, doc: &mut Design, parent: u64, node: &assembly::AssemblyNode) -> Result<()> {
        if node.hidden {
            return Err(invalid(format!("visibility for hidden occurrence {} must be resolved explicitly", node.name)));
        }
        let file = node.file.to_lowercase();
        let definition_name = format!("{} [{}]", node.file.rsplit_once('.').map_or(node.file.as_str(), |(stem, _)| stem), node.configuration);
        if !node.children.is_empty() {
            let def = doc.component(parent, definition_name);
            doc.place(parent, def, node);
            for child in &node.children {
                self.place(doc, def, child)?;
            }
            return Ok(());
        }
        if file.ends_with(".sldasm") {
            return Err(invalid(format!("unresolved child assembly {}", node.file)));
        }
        let index = node.source_index.ok_or_else(|| invalid("source configuration number is missing"))?;
        let bounds = node.bounds_mm.ok_or_else(|| invalid("independent part dimensions are missing"))?;
        let key = (file.clone(), node.configuration.clone());
        if !self.parts.contains_key(&key) {
            if !self.inputs.contains_key(&file) {
                let bytes = (self.load)(&node.file)?;
                self.input_bytes = within(self.input_bytes, bytes.len(), MAX_STEP_BYTES, "assembly reference input budget exceeded")?;
                self.inputs.insert(file.clone(), bytes);
            }
            let bytes = &self.inputs[&file];
            let chosen = selection::select_stored(bytes, &node.configuration).map_err(invalid)?;
            if chosen.source_index != index {
                return Err(invalid(format!("configuration identity mismatch for {}", node.file)));
            }
            let saved = parasolid::part(bytes, &node.file, &chosen).map_err(invalid)?;
            self.notes.extend(saved.notes);
            // The framed source reader has already verified completeness, topology and body kinds.
            // Only a stale configuration also needs to be read back to check independent dimensions.
            let count = BodyCount { solids: saved.solids, surfaces: saved.surfaces };
            if count.solids + count.surfaces > MAX_BODIES_PER_PART {
                return Err(invalid("a part exceeds SolidCraft's 10,000 body limit"));
            }
            let step = saved.text;
            if chosen.needs_update {
                assembly::check_saved_bounds(&step, bounds).map_err(invalid)?;
                self.notes.insert(format!("{} [{}] uses its saved solid. Its source marks the feature history for regeneration.",
                    node.file, node.configuration));
            }
            self.parts.insert(key.clone(), Part { step: step.into(), index, bounds, count });
        }
        let part = &self.parts[&key];
        if part.index != index || !part.bounds.iter().flatten().zip(bounds.iter().flatten()).all(|(a, b)| (a - b).abs() <= 1e-6) {
            return Err(invalid(format!("reused part {} has conflicting configuration or dimensions", node.file)));
        }
        self.counts.solids += part.count.solids;
        self.counts.surfaces += part.count.surfaces;
        if self.counts.solids + self.counts.surfaces > MAX_EXPANDED_BODIES {
            return Err(invalid("assembly exceeds the expanded body limit"));
        }
        let definition_key = (parent, key.0, key.1);
        let def = if let Some(&id) = self.definitions.get(&definition_key) {
            id
        } else {
            self.step_bytes = within(self.step_bytes, part.step.len(), 240 << 20, "embedded geometry exceeds the design size budget")?;
            let id = doc.component(parent, definition_name);
            doc.feature(id, &node.file, Arc::clone(&part.step));
            self.definitions.insert(definition_key, id);
            id
        };
        doc.place(parent, def, node);
        Ok(())
    }
}

fn within(current: usize, extra: usize, cap: usize, reason: &str) -> Result<usize> {
    current.checked_add(extra).filter(|&value| value <= cap).ok_or_else(|| invalid(reason))
}

fn check_step(step: &str) -> Result<BodyCount> {
    if step.len() > 240 << 20 {
        return Err(invalid("embedded geometry exceeds the design size budget"));
    }
    let checked = solidcraft_kernel::step_import_shared(step).map_err(|error| invalid(error.to_string()))?;
    if checked.bodies.is_empty() || !checked.warnings.is_empty() {
        return Err(invalid(format!("saved geometry could not be imported completely: {}", checked.warnings.join("; "))));
    }
    if checked.bodies.len() > MAX_BODIES_PER_PART {
        return Err(invalid("a part exceeds SolidCraft's 10,000 body limit"));
    }
    let solids = checked.bodies.iter().filter(|b| b.closed).count();
    Ok(BodyCount { solids, surfaces: checked.bodies.len() - solids })
}

pub(crate) fn convert(name: &str, bytes: &[u8], load: impl FnMut(&str) -> Result<Vec<u8>>) -> Result<(Design, Value)> {
    let mut doc = Design::new(name);
    let is_assembly = name.rsplit_once('.').is_some_and(|(_, ext)| ext.eq_ignore_ascii_case("sldasm"));
    let (count, notes) = if is_assembly {
        let root = assembly::plan(bytes, None).map_err(invalid)?;
        if root.children.is_empty() {
            return Err(invalid("the assembly has no supported occurrences"));
        }
        let mut build = Assembly {
            load, inputs: BTreeMap::new(), parts: BTreeMap::new(), definitions: BTreeMap::new(),
            input_bytes: 0, step_bytes: 0, counts: BodyCount::default(), notes: BTreeSet::new(),
        };
        for node in &root.children {
            build.place(&mut doc, 0, node)?;
        }
        (build.counts, build.notes)
    } else {
        let (step, notes) = cad::to_step(name, bytes).map_err(invalid)?;
        let count = check_step(&step)?;
        doc.feature(0, name, step.into());
        (count, notes.into_iter().collect())
    };
    let mut items = vec![json!({
        "severity":"dropped", "title":"Parametric history",
        "message": if is_assembly { "Feature history and mates are not transferred. Occurrences keep their saved placements." }
                   else { "The saved B-rep is imported without its parametric feature history." },
        "code":"solidworks-history"
    })];
    for note in notes.into_iter().take(126) {
        items.push(json!({"severity":"info","title":"Saved geometry","message":note,"code":"solidworks-saved-geometry"}));
    }
    Ok((doc, json!({
        "summary":format!("{} solids, {} surfaces", count.solids, count.surfaces),
        "items":items,
        "details":{"solids": count.solids, "surfaces": count.surfaces}
    })))
}
