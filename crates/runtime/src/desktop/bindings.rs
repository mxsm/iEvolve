//! Export just the types reachable from the desktop API, in stable order.
use super::*;
use std::{collections::BTreeMap, fs, io::Write, path::Path};
use ts_rs::{Config, TS, TypeVisitor};

#[derive(Default)]
struct Bindings {
    declarations: BTreeMap<String, String>,
    config: Config,
}

impl TypeVisitor for Bindings {
    fn visit<T: TS + 'static + ?Sized>(&mut self) {
        if T::output_path().is_none() {
            return;
        }
        let name = T::ident(&self.config);
        let declaration = T::decl(&self.config);
        if let Some(existing) = self.declarations.get(&name) {
            assert_eq!(
                existing, &declaration,
                "conflicting desktop types named {name}"
            );
            return;
        }
        self.declarations.insert(name, declaration);
        T::visit_dependencies(self);
    }
}

fn generate() -> String {
    let mut bindings = Bindings::default();
    bindings.visit::<Views>();
    bindings.visit::<Session>();
    bindings.visit::<Snapshot<()>>();
    bindings.visit::<SessionEvent>();
    bindings.visit::<Action>();
    bindings.visit::<ActionResult>();
    let mut source = String::from(
        "// Generated from ievolve-runtime by the desktop_bindings test. Do not edit.\n",
    );
    for declaration in bindings.declarations.into_values() {
        source.push_str("\nexport ");
        // Field documentation can start on a new line after a separator.
        for line in declaration.lines() {
            source.push_str(line.trim_end());
            source.push('\n');
        }
    }
    source
}

#[test]
fn desktop_bindings() -> Result<(), Box<dyn std::error::Error>> {
    let contract = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../ievolve-app/ui/src/domain/generated/index.ts");
    let generated = generate();
    let current = fs::read_to_string(&contract).unwrap_or_default();
    if current.replace("\r\n", "\n") != generated {
        // A normal test run never edits the checkout.
        let mut file = tempfile::Builder::new()
            .prefix("ievolve-desktop-")
            .suffix(".ts")
            .tempfile()?;
        file.write_all(generated.as_bytes())?;
        let (_, path) = file.keep()?;
        panic!(
            "Desktop types are stale. Copy {} to {}",
            path.display(),
            contract.display()
        );
    }
    Ok(())
}
