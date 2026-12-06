//! Checks answers against the protocol's JSON schemas in `../protocol`, as go/schema_test.go does.

use std::cell::RefCell;
use std::collections::HashMap;

use serde_json::Value;

/// Where the protocol's schemas say they live, by their `$id`.
const BASE: &str = "https://larakit.com/protocol/";

/// The protocol's schemas, which refer to each other.
const FILES: [&str; 3] = [
    "panel.schema.json",
    "pages.schema.json",
    "endpoints.schema.json",
];

struct Compiled {
    compiler: boon::Compiler,
    schemas: boon::Schemas,
    found: HashMap<String, boon::SchemaIndex>,
}

/// The compiled schemas, or `None` outside the Larakit repository. The compiler isn't `Send`, so each thread has
/// its own.
fn load() -> Option<Compiled> {
    let mut compiler = boon::Compiler::new();
    for name in FILES {
        let Ok(text) = std::fs::read_to_string(format!("../protocol/{name}")) else {
            eprintln!("skipped: the protocol files are in the Larakit repository");
            return None;
        };
        let doc: Value = serde_json::from_str(&text).unwrap_or_else(|e| panic!("{name}: {e}"));
        compiler
            .add_resource(&format!("{BASE}{name}"), doc)
            .unwrap_or_else(|e| panic!("{name}: {e}"));
    }
    Some(Compiled {
        compiler,
        schemas: boon::Schemas::new(),
        found: HashMap::new(),
    })
}

thread_local! {
    static COMPILED: RefCell<Option<Option<Compiled>>> = const { RefCell::new(None) };
}

/// Checks a JSON answer against a schema of the protocol, named as in the conformance files:
/// `pages.schema.json` or `endpoints.schema.json#/$defs/upload`. Without the protocol files it passes.
pub fn conforms(reference: &str, body: &Value) -> Result<(), String> {
    COMPILED.with_borrow_mut(|compiled| {
        let Some(c) = compiled.get_or_insert_with(load) else {
            return Ok(());
        };
        let index = match c.found.get(reference) {
            Some(index) => *index,
            None => {
                let index = c
                    .compiler
                    .compile(&format!("{BASE}{reference}"), &mut c.schemas)
                    .unwrap_or_else(|e| panic!("{reference}: {e:#}"));
                c.found.insert(reference.to_owned(), index);
                index
            }
        };
        c.schemas
            .validate(body, index)
            .map_err(|e| format!("{e:#}"))
    })
}
