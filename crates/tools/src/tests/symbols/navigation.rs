use super::*;
use std::{
    collections::BTreeSet,
    time::{Duration, Instant},
};

// The driver receives a module and function name. Paths, one-based lines and
// exact signatures are the independent oracle, never inputs to the locator.
const TASKS: &[(&str, &str, &str, usize, &str)] = &[
    (
        "lib",
        "hamming",
        "src/lib.rs",
        65,
        "pub fn hamming(a: &str, b: &str) -> HammingResult {",
    ),
    (
        "lib",
        "generic_hamming",
        "src/lib.rs",
        34,
        "pub fn generic_hamming<Iter1, Iter2, Elem1, Elem2>(a: Iter1, b: Iter2) -> HammingResult",
    ),
    (
        "lib",
        "bigrams",
        "src/lib.rs",
        445,
        "fn bigrams(s: &str) -> impl Iterator<Item = (char, char)> + '_ {",
    ),
    (
        "order",
        "process",
        "src/shop/order.rs",
        2,
        "pub fn process() -> u8 { 1 }",
    ),
    (
        "refund",
        "process",
        "src/shop/refund.rs",
        1,
        "pub fn process() -> u8 { 2 }",
    ),
    ("审计", "核对", "src/审计.rs", 3001, "fn 核对() {}"),
    ("store", "load", "src/store.rs", 1, "pub fn load<T>() {}"),
    ("api", "tick", "src/api.rs", 1, "pub(crate) fn tick() {}"),
    (
        "worker",
        "reload",
        "src/worker.rs",
        2,
        "fn reload() { /* current */ }",
    ),
];

fn fixture(root: &Path) -> Result {
    fs::create_dir_all(root.join("src/shop"))?;
    fs::write(
        root.join("src/lib.rs"),
        include_str!("../../../../../tests/fixtures/strsim/src/lib.rs"),
    )?;
    fs::write(
        root.join("src/shop/order.rs"),
        "// first\npub fn process() -> u8 { 1 }\n",
    )?;
    fs::write(
        root.join("src/shop/refund.rs"),
        "pub fn process() -> u8 { 2 }\n",
    )?;
    fs::write(
        root.join("src/审计.rs"),
        format!("{}fn 核对() {{}}", "// 行\r\n".repeat(3000)),
    )?;
    let mut noise = String::new();
    for n in 0..280 {
        noise.push_str(&format!("pub fn load_part_{n}() {{}}\n"));
    }
    fs::write(root.join("src/adapter.rs"), noise)?;
    fs::write(root.join("src/store.rs"), "pub fn load<T>() {}\n")?;
    fs::write(root.join("src/api.rs"), "pub(crate) fn tick() {}\n")?;
    fs::write(root.join("src/worker.rs"), "fn reload() {}\n")?;
    Ok(())
}

#[derive(Clone, Default, Debug, PartialEq)]
struct Counts {
    first: Vec<usize>,
    reads: usize,
    repeated: usize,
    passed: usize,
}

fn locate(
    project: &Project,
    tools: &[Arc<dyn Tool>],
    map: Option<&Symbols<'_>>,
    module: &str,
    name: &str,
) -> Result<(usize, Location)> {
    let matches = |p: &str| Path::new(p).file_stem().is_some_and(|s| s == module);
    let mut calls = usize::from(map.is_some());
    if let Some(hit) = map
        .and_then(|m| m.lookup(name))
        .and_then(|hits| hits.iter().find(|h| matches(&h.path)))
    {
        return Ok((calls, hit.clone()));
    }
    let query = format!("fn {name}");
    let mut cursor = Value::Null;
    for _ in 0..8 {
        calls += 1;
        let (meta, body) = scoped::page(
            tools,
            json!({
                "query":query,"directory":"src","extension":"rs","context":0,"cursor":cursor
            }),
        )?;
        assert!(meta["scan_limit"].is_null());
        for line in body.lines() {
            let (path, tail) = line.split_once(':').ok_or("path")?;
            let (number, text) = tail.split_once(": ").ok_or("line")?;
            if matches(path)
                && text
                    .split_once(&query)
                    .is_some_and(|(_, after)| after.starts_with(['(', '<']))
                && let Ok(Some(bytes)) = project.current(path)
            {
                return Ok((
                    calls,
                    Location {
                        path: path.to_owned(),
                        symbol: name.into(),
                        line: number.parse()?,
                        revision: hex::encode(Sha256::digest(&bytes)),
                    },
                ));
            }
        }
        cursor = meta["next_cursor"].clone();
        if cursor.is_null() {
            break;
        }
    }
    Err("no location within search budget".into())
}

fn trial(indexed: bool) -> Result<(Counts, Duration, Duration)> {
    let tmp = tempfile::tempdir()?;
    let root = tmp.path();
    fixture(root)?;
    let project = Project::open(root)?;
    let queries = read_tracked(root, Arc::new(|_| panic!("search cannot authorize edits")))?;
    let readers = read_only(root)?;
    let mut counts = Counts::default();
    let mut seen = BTreeSet::new();
    let before = Instant::now();
    let map = indexed.then(|| Symbols::build(&project)).transpose()?;
    let build = before.elapsed();
    fs::write(
        root.join("src/worker.rs"),
        "// moved\nfn reload() { /* current */ }\n",
    )?;
    let start = Instant::now();
    for &(module, name, path, line, signature) in TASKS {
        let (calls, hit) = locate(&project, &queries, map.as_ref(), module, name)?;
        let output = range::page(&readers, &hit.path, hit.line, 1, json!(hit.revision))?;
        counts.reads += 1;
        if !seen.insert((hit.path.clone(), hit.line, hit.revision)) {
            counts.repeated += 1;
        }
        if output.ok
            && hit.path == path
            && hit.line == line
            && hit.symbol == name
            && output
                .output
                .split_once('\n')
                .is_some_and(|(_, text)| text == format!("{line}: {signature}\n"))
        {
            counts.passed += 1;
            counts.first.push(calls);
        }
    }
    let elapsed = start.elapsed();
    assert_eq!(counts.passed, TASKS.len(), "{indexed} {counts:?}");
    Ok((counts, build, elapsed))
}

#[test]
fn both_routes_find_the_same_signatures_and_handle_fallback() -> Result {
    let base = trial(false)?.0;
    let map = trial(true)?.0;
    assert_eq!(base.reads, TASKS.len());
    assert_eq!((base.repeated, map.repeated), (0, 0));
    assert!(base.first[6] > 1);
    assert_eq!(map.first, [1, 1, 1, 1, 1, 1, 1, 2, 2]);
    Ok(())
}

#[test]
#[ignore = "opt-in paired navigation measurements"]
fn measure_navigation() -> Result {
    let mut samples = [vec![], vec![], vec![], vec![]];
    let mut controls = [None, None];
    for round in 0..46 {
        for indexed in [round % 2 == 0, round % 2 != 0] {
            let (counts, build, elapsed) = trial(indexed)?;
            let control = &mut controls[usize::from(indexed)];
            assert_eq!(
                control.get_or_insert_with(|| {
                    println!("map={indexed} {counts:?}");
                    counts.clone()
                }),
                &counts
            );
            if round >= 5 {
                if indexed {
                    samples[1].push(build);
                    samples[2].push(elapsed);
                    samples[3].push(build + elapsed);
                } else {
                    samples[0].push(elapsed);
                }
            }
        }
    }
    for (name, mut times) in ["search", "build", "indexed", "indexed_with_build"]
        .into_iter()
        .zip(samples)
    {
        times.sort_unstable();
        println!(
            "{name} p50_us={} p95_us={}",
            times[20].as_micros(),
            times[38].as_micros()
        );
    }
    Ok(())
}
