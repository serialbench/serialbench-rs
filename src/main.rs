//! serialbench-rs: cross-language benchmark harness, Rust runtime.
//! Measures the canonical fixtures with the native tris Rust bindings
//! (leptris / yeptris / teptris), writing the shared data-repo schema.
//!
//! Usage: serialbench-rs <fixtures-dir> <out-results-yaml> [format]
//! Formats: xml yaml toml (default: all).

use std::fmt::Write as _;
use std::time::Instant;

mod leptris_bench {
    // Adapter version, kept in lockstep with the Cargo.toml dependency.
    pub const VERSION: &str = "1.10.39";
    pub const XPATH_QUERIES: [&str; 3] = [
        "//user | //record",
        "//user[@id='101']",
        "//preferences/theme",
    ];
    pub const XQUERY_EXPRESSIONS: [&str; 2] = [
        "count(//user | //record)",
        "//record[@id='101']/data/field1",
    ];
}

struct Row {
    adapter: &'static str,
    format: &'static str,
    size: &'static str,
    op: &'static str,
    time_per_iteration: f64,
    iterations_per_second: f64,
}

struct Ctx {
    rows: Vec<Row>,
    sizes: [&'static str; 3],
    iters: [usize; 3],
}

const WARMUP: usize = 3;

impl Ctx {
    fn bench<F: FnMut()>(&mut self, adapter: &'static str, format: &'static str, op: &'static str, size_idx: usize, mut work: F) {
        let size = self.sizes[size_idx];
        let iters = self.iters[size_idx];
        for _ in 0..WARMUP {
            work();
        }
        let start = Instant::now();
        for _ in 0..iters {
            work();
        }
        let elapsed = start.elapsed().as_secs_f64();
        self.rows.push(Row {
            adapter,
            format,
            size,
            op,
            time_per_iteration: elapsed / iters as f64,
            iterations_per_second: iters as f64 / elapsed,
        });
    }
}

fn read_fixture(dir: &str, size: &str, ext: &str) -> Option<Vec<u8>> {
    std::fs::read(format!("{dir}/{size}.{ext}")).ok()
}

fn bench_json(ctx: &mut Ctx, dir: &str, size_idx: usize) {
    let size = ctx.sizes[size_idx];
    let Some(data) = read_fixture(dir, size, "json") else {
        eprintln!("missing {size}.json");
        return;
    };
    ctx.bench("serde-json", "json", "parsing", size_idx, || {
        let _v: serde_json::Value = serde_json::from_slice(&data).expect("json parse");
    });
    ctx.bench("serde-json", "json", "generation", size_idx, || {
        let v: serde_json::Value = serde_json::from_slice(&data).expect("json parse");
        let _s = serde_json::to_string(&v).expect("json emit");
    });
    ctx.bench("simd-json", "json", "parsing", size_idx, || {
        // to_owned_value takes &mut [u8]: the API's in-situ parse on an
        // owned copy of the input.
        let mut buf = data.clone();
        let _v = simd_json::to_owned_value(&mut buf).expect("simd json parse");
    });
    ctx.bench("simd-json", "json", "generation", size_idx, || {
        let mut buf = data.clone();
        let v = simd_json::to_owned_value(&mut buf).expect("simd json parse");
        let _s = v.to_string();
    });
    // yeptris's json face (crate 0.6.78+): Value parse + serialize
    let json_str = std::str::from_utf8(&data).expect("utf8 json");
    ctx.bench("yeptris-json", "json", "parsing", size_idx, || {
        let _v = yeptris::json::parse(json_str).expect("yeptris json parse");
    });
    ctx.bench("yeptris-json", "json", "generation", size_idx, || {
        let v = yeptris::json::parse(json_str).expect("yeptris json parse");
        let _s = yeptris::json::serialize(&v).expect("yeptris json emit");
    });
    // columnar tape parse (crate 0.6.96 ships json/tape.rs — yeptris-rs#135):
    // one engine pass, records instead of a tree
    ctx.bench("yeptris-tape", "json", "parsing", size_idx, || {
        let tape = yeptris::json::Tape::parse(json_str).expect("tape parse");
        let _cols = tape.columns().expect("tape columns");
    });
    // compiled plan face (crate 0.6.96 ships json/plan.rs — yeptris-rs#135):
    // compile once outside the loop; parse+walk is the per-iteration work
    if let Ok(plan) = yeptris::json::Plan::compile(plan_spec(size)) {
        ctx.bench("yeptris-plan", "json", "plan", size_idx, || {
            if let Ok(r) = plan.walk(json_str) {
                let _rows = r.rows();
            }
        });
    }
    // JSON Schema validation (yeptris::schema — crate 0.6.121,
    // yeptris-rs#231): one compiled schema per canonical shape, raw bytes
    // validated per iteration — the C/py face
    let stem = schema_stem(size);
    if let Ok(schema_text) = std::fs::read_to_string(format!("{dir}/{stem}.schema.json")) {
        if let Ok(schema) = yeptris::schema::Schema::compile(&schema_text) {
            ctx.bench("yeptris-schema", "json", "validation", size_idx, || {
                let v = schema.validate(&data).expect("yeptris json validate");
                assert!(v.is_empty(), "yeptris-schema: {stem}.json invalid");
            });
        }
    }
}

// per-shape plan specs — the canonical json fixtures (same grammar the
// C/py/js faces compile)
fn plan_spec(size: &str) -> &'static str {
    match size {
        "small" => {
            "{\"kind\":\"map\",\"path\":[\"config\",\"database\"],\"children\":[\
             {\"name\":\"host\",\"kind\":\"str\"},{\"name\":\"port\",\"kind\":\"int\"},\
             {\"name\":\"name\",\"kind\":\"str\"},{\"name\":\"user\",\"kind\":\"str\"},\
             {\"name\":\"password\",\"kind\":\"str\"}]}"
        }
        "medium" => {
            "{\"kind\":\"seq\",\"path\":[\"users\"],\"children\":[\
             {\"name\":\"id\",\"kind\":\"int\"},{\"name\":\"name\",\"kind\":\"str\"},\
             {\"name\":\"email\",\"kind\":\"str\"},{\"name\":\"created_at\",\"kind\":\"str\"}]}"
        }
        _ => {
            "{\"kind\":\"map\",\"path\":[\"dataset\",\"records\"],\"children\":[\
             {\"name\":\"id\",\"kind\":\"int\"},{\"name\":\"timestamp\",\"kind\":\"str\"}]}"
        }
    }
}

fn bench_xml(ctx: &mut Ctx, dir: &str, size_idx: usize) {
    let size = ctx.sizes[size_idx];
    let Some(data) = read_fixture(dir, size, "xml") else {
        eprintln!("missing {size}.xml");
        return;
    };
    ctx.bench("leptris", "xml", "parsing", size_idx, || {
        let _doc = leptris::Document::parse(&data).expect("xml parse");
    });
    ctx.bench("leptris", "xml", "generation", size_idx, || {
        let doc = leptris::Document::parse(&data).expect("xml parse");
        let _out = doc.serialize().expect("xml serialize");
    });
    ctx.bench("leptris", "xml", "xpath", size_idx, || {
        let doc = leptris::Document::parse(&data).expect("xml parse");
        for q in leptris_bench::XPATH_QUERIES {
            let _hits = doc.xpath(q).expect("xpath");
        }
    });
    // canonical form (leptris-rs c14n face): parse inside like the C face
    ctx.bench("leptris-c14n", "xml", "c14n", size_idx, || {
        let doc = leptris::Document::parse(&data).expect("xml parse");
        let _out = leptris::c14n_canonicalize(&doc, leptris::C14NVersion::V10).expect("c14n");
    });
    // streaming (leptris::sax — event-driven parse, no DOM): the
    // ruby/py streaming face
    ctx.bench("leptris", "xml", "streaming", size_idx, || {
        let ends = std::cell::Cell::new(0usize);
        let mut handler = leptris::sax::Handler::default();
        handler.end_element = Some(Box::new(|_name: &str| ends.set(ends.get() + 1)));
        leptris::sax::parse(&data, &mut handler).expect("sax parse");
        std::hint::black_box(ends.get());
    });
    // validation: XSD + Schematron (leptris-rs 1.10.21 faces — #154);
    // schemas are per-size (config/users/dataset), compiled once
    // outside the loop, parse+validate per iteration — the C face
    let stem = schema_stem(size);
    if let Ok(xsd_bytes) = std::fs::read(format!("{dir}/{stem}.xsd")) {
        if let Ok(schema) = leptris::xsd::Schema::compile(&xsd_bytes) {
            ctx.bench("leptris-xsd", "xml", "validation", size_idx, || {
                let doc = leptris::Document::parse(&data).expect("xml parse");
                assert!(schema.is_valid(&doc).expect("xsd validate"), "xsd: {stem} invalid");
            });
        }
    }
    if let Ok(sch_bytes) = std::fs::read(format!("{dir}/{stem}.sch")) {
        if let Ok(schema) = leptris::schematron::Schema::compile(&sch_bytes, None) {
            ctx.bench("leptris-schematron", "xml", "validation", size_idx, || {
                let doc = leptris::Document::parse(&data).expect("xml parse");
                let _svrl = schema.validate(&doc).expect("schematron validate");
            });
        }
    }
    // tree diff: both sides parse inside, the ruby/py/C contract
    ctx.bench("leptris-diff", "xml", "diff", size_idx, || {
        let a = leptris::Document::parse(&data).expect("xml parse");
        let b = leptris::Document::parse(&data).expect("xml parse");
        let _diff = leptris::diff::open(&a, &b, leptris::diff::Options::default()).expect("diff");
    });
    // descriptor plan walk (leptris::plan — 1.10.21 faces): compile
    // once per shape, parse+walk per iteration — the C dialect
    if let Ok(plan) = leptris::plan::Descriptor::build(xml_plan_spec(size)) {
        ctx.bench("leptris-plan", "xml", "plan", size_idx, || {
            let doc = leptris::Document::parse(&data).expect("xml parse");
            let _walk = plan.walk(&doc).expect("plan walk");
        });
    }
    // XQuery: parse once, the canonical two expressions (C/py
    // parity); compile + evaluate + free per query per iteration
    ctx.bench("leptris", "xml", "xquery", size_idx, || {
        let doc = leptris::Document::parse(&data).expect("xml parse");
        for q in leptris_bench::XQUERY_EXPRESSIONS {
            let _r = leptris::xquery::eval(&doc, q).expect("xquery");
        }
    });
    // XSLT 1.0 / 3.0: parse + compile + apply per iteration, the
    // ruby/C/py contract; @version on the stylesheet selects the lane
    if let Ok(xsl) = std::fs::read(format!("{dir}/transform.xsl")) {
        ctx.bench("leptris", "xml", "xslt", size_idx, || {
            let doc = leptris::Document::parse(&data).expect("xml parse");
            let style = leptris::xslt::Stylesheet::compile(&xsl).expect("xslt compile");
            let _out = style.apply(&doc).expect("xslt apply");
        });
    }
    if let Ok(xsl30) = std::fs::read(format!("{dir}/transform30.xsl")) {
        ctx.bench("leptris", "xml", "xslt30", size_idx, || {
            let doc = leptris::Document::parse(&data).expect("xml parse");
            let style = leptris::xslt30::Stylesheet::compile(&xsl30).expect("xslt30 compile");
            let _out = style.apply(&doc).expect("xslt30 apply");
        });
    }
    ctx.bench("quick-xml", "xml", "parsing", size_idx, || {
        use quick_xml::events::Event;
        let mut reader = quick_xml::Reader::from_str(std::str::from_utf8(&data).expect("utf8"));
        let mut events = 0;
        loop {
            match reader.read_event() {
                Ok(Event::Eof) => break,
                Ok(_) => events += 1,
                Err(e) => panic!("quick-xml parse: {e}"),
            }
        }
        assert!(events > 0, "quick-xml: no events");
    });
    ctx.bench("roxmltree", "xml", "parsing", size_idx, || {
        let doc = roxmltree::Document::parse(std::str::from_utf8(&data).expect("utf8")).expect("roxmltree parse");
        assert!(doc.descendants().next().is_some());
    });
}

fn schema_stem(size: &str) -> &'static str {
    match size {
        "small" => "config",
        "medium" => "users",
        _ => "dataset",
    }
}

// per-shape xml plan specs — the canonical descriptor tree the C
// fixture plans compile (nested rows recurse; user/record carry @id)
fn xml_plan_spec(size: &str) -> leptris::plan::NodeSpec {
    use leptris::plan::NodeSpec;
    fn scalars(spec: NodeSpec, names: &[&str]) -> NodeSpec {
        names.iter().fold(spec, |s, n| s.scalar(n, 0))
    }
    match size {
        "small" => NodeSpec::new("config")
            .nested(
                "database",
                scalars(NodeSpec::new("database"), &["host", "port", "name", "user", "password"]),
            )
            .nested("cache", scalars(NodeSpec::new("cache"), &["enabled", "ttl"])),
        "medium" => NodeSpec::new("users").nested(
            "user",
            NodeSpec::new("user")
                .attr("id", 0)
                .scalar("name", 0)
                .scalar("email", 0)
                .scalar("created_at", 0)
                .nested(
                    "profile",
                    NodeSpec::new("profile")
                        .scalar("age", 0)
                        .scalar("city", 0)
                        .nested(
                            "preferences",
                            scalars(NodeSpec::new("preferences"), &["theme", "notifications"]),
                        ),
                ),
        ),
        _ => NodeSpec::new("dataset")
            .nested("header", scalars(NodeSpec::new("header"), &["created", "count", "format"]))
            .nested(
                "records",
                NodeSpec::new("records").nested(
                    "record",
                    NodeSpec::new("record")
                        .attr("id", 0)
                        .scalar("timestamp", 0)
                        .nested(
                            "data",
                            scalars(NodeSpec::new("data"), &["field1", "field2", "field3"]),
                        )
                        .nested(
                            "metadata",
                            scalars(
                                NodeSpec::new("metadata"),
                                &["source", "version", "checksum"],
                            ),
                        ),
                ),
            ),
    }
}

fn bench_html(ctx: &mut Ctx, dir: &str, size_idx: usize) {
    let size = ctx.sizes[size_idx];
    let Some(data) = read_fixture(dir, size, "html") else {
        eprintln!("missing {size}.html");
        return;
    };
    // html4 = the libxml2-parity engine; WHATWG priced separately
    // (crate 1.10.0 ships both — leptris-rs#91)
    ctx.bench("leptris", "html", "parsing", size_idx, || {
        let _doc = leptris::Document::parse_html4(&data).expect("html4 parse");
    });
    ctx.bench("leptris-whatwg", "html", "parsing", size_idx, || {
        let _doc = leptris::Document::parse_html(&data).expect("whatwg parse");
    });
    ctx.bench("leptris", "html", "generation", size_idx, || {
        let doc = leptris::Document::parse_html4(&data).expect("html4 parse");
        let _out = doc.serialize().expect("html serialize");
    });
    // html xpath over the html4 document — the ruby/py query set (the
    // face registers only when the document takes xpath)
    let html_xpath_ok = leptris::Document::parse_html4(&data)
        .map(|doc| doc.xpath(leptris_bench::XPATH_QUERIES[0]).is_ok())
        .unwrap_or(false);
    if html_xpath_ok {
        ctx.bench("leptris", "html", "xpath", size_idx, || {
            let doc = leptris::Document::parse_html4(&data).expect("html4 parse");
            for q in leptris_bench::XPATH_QUERIES {
                let _hits = doc.xpath(q).expect("html xpath");
            }
        });
    }
}

fn bench_yaml(ctx: &mut Ctx, dir: &str, size_idx: usize) {
    let size = ctx.sizes[size_idx];
    let Some(data) = read_fixture(dir, size, "yaml") else {
        eprintln!("missing {size}.yaml");
        return;
    };
    ctx.bench("yeptris", "yaml", "parsing", size_idx, || {
        let _doc = yeptris::Document::parse(&data).expect("yaml parse");
    });
    ctx.bench("yeptris", "yaml", "generation", size_idx, || {
        let doc = yeptris::Document::parse(&data).expect("yaml parse");
        let _out = doc.serialize_string().expect("yaml serialize");
    });
    // pull-event stream (yeptris::event — the StAX-style cursor): every
    // event pulled, no DOM — the ruby/py streaming face
    ctx.bench("yeptris", "yaml", "streaming", size_idx, || {
        let mut puller = yeptris::event::Puller::new(&data).expect("yaml puller");
        let mut events = 0usize;
        for ev in puller.events() {
            if ev.is_ok() {
                events += 1;
            }
        }
        std::hint::black_box(events);
    });
    // compiled plan walk (yeptris::plan): compile once per shape,
    // parse+walk per iteration — the ruby/py/C faces
    if let Ok(plan) = yeptris::plan::Plan::compile(yaml_plan_spec(size)) {
        ctx.bench("yeptris-plan", "yaml", "plan", size_idx, || {
            let doc = yeptris::Document::parse(&data).expect("yaml parse");
            let rows = doc.plan_walk(&plan).map(|cols| cols.rows()).unwrap_or(0);
            std::hint::black_box(rows);
        });
    }
    ctx.bench("yaml-rust2", "yaml", "parsing", size_idx, || {
        let _docs = yaml_rust2::YamlLoader::load_from_str(std::str::from_utf8(&data).expect("utf8")).expect("yaml parse");
    });
    ctx.bench("yaml-rust2", "yaml", "generation", size_idx, || {
        let docs = yaml_rust2::YamlLoader::load_from_str(std::str::from_utf8(&data).expect("utf8")).expect("yaml parse");
        let mut out = String::new();
        yaml_rust2::YamlEmitter::new(&mut out)
            .dump(&docs[0])
            .expect("yaml emit");
    });
}

// per-shape yaml plan specs — the canonical yaml fixtures use
// symbol-style keys (":config", ":host"), same grammar as the json face
fn yaml_plan_spec(size: &str) -> &'static str {
    match size {
        "small" => {
            "{\"kind\":\"map\",\"path\":[\":config\",\":database\"],\"children\":[\
             {\"name\":\":host\",\"kind\":\"str\"},{\"name\":\":port\",\"kind\":\"int\"},\
             {\"name\":\":name\",\"kind\":\"str\"},{\"name\":\":user\",\"kind\":\"str\"},\
             {\"name\":\":password\",\"kind\":\"str\"}]}"
        }
        "medium" => {
            "{\"kind\":\"seq\",\"path\":[\":users\"],\"children\":[\
             {\"name\":\":id\",\"kind\":\"int\"},{\"name\":\":name\",\"kind\":\"str\"},\
             {\"name\":\":email\",\"kind\":\"str\"},{\"name\":\":created_at\",\"kind\":\"str\"}]}"
        }
        _ => {
            "{\"kind\":\"map\",\"path\":[\":dataset\",\":records\"],\"children\":[\
             {\"name\":\":id\",\"kind\":\"int\"},{\"name\":\":timestamp\",\"kind\":\"str\"}]}"
        }
    }
}

fn bench_toml(ctx: &mut Ctx, dir: &str, size_idx: usize) {
    let size = ctx.sizes[size_idx];
    let Some(data) = read_fixture(dir, size, "toml") else {
        eprintln!("missing {size}.toml");
        return;
    };
    ctx.bench("teptris", "toml", "parsing", size_idx, || {
        let _v = teptris::loads(&data).expect("toml parse");
    });
    ctx.bench("teptris", "toml", "generation", size_idx, || {
        let v = teptris::loads(&data).expect("toml parse");
        let _out = teptris::dump(&v).expect("toml dump");
    });
    // schema validation (teptris::schema): one compiled schema per
    // canonical shape, raw bytes validated per iteration
    let stem = match size {
        "small" => "config",
        "medium" => "users",
        _ => "dataset",
    };
    if let Ok(schema_text) = std::fs::read(format!("{dir}/{stem}.schema.json")) {
        if let Ok(schema) =
            teptris::schema::Schema::compile(std::str::from_utf8(&schema_text).expect("utf8 schema"))
        {
            ctx.bench("teptris-schema", "toml", "validation", size_idx, || {
                let _ = schema.validate(&data).expect("toml validate");
            });
        }
    }
    // descriptor plan walk (teptris::plan): compile once per shape,
    // parse+walk per iteration
    if let Ok(plan) = teptris::plan::Descriptor::build(&toml_plan_rows(size)) {
        ctx.bench("teptris-plan", "toml", "plan", size_idx, || {
            let doc = teptris::Document::parse(&data).expect("toml parse");
            let _ = plan.walk(&doc).expect("toml plan walk");
        });
    }
    ctx.bench("toml", "toml", "parsing", size_idx, || {
        let _v: toml::Value = toml::from_str(std::str::from_utf8(&data).expect("utf8")).expect("toml parse");
    });
    ctx.bench("toml", "toml", "generation", size_idx, || {
        let v: toml::Value = toml::from_str(std::str::from_utf8(&data).expect("utf8")).expect("toml parse");
        let _s = toml::to_string(&v).expect("toml emit");
    });
}

fn toml_plan_rows(size: &str) -> Vec<teptris::plan::PlanRow> {
    use teptris::plan::PlanRow;
    fn scalars(names: &[&str]) -> Vec<PlanRow> {
        names.iter().map(|n| PlanRow::scalar(*n)).collect()
    }
    match size {
        "small" => vec![PlanRow::nested(
            "config",
            vec![
                PlanRow::nested("database", scalars(&["host", "port", "name", "user", "password"])),
                PlanRow::nested("cache", scalars(&["enabled", "ttl"])),
            ],
        )],
        "medium" => vec![PlanRow::nested(
            "users",
            scalars(&["id", "name", "email", "created_at"]),
        )],
        _ => vec![PlanRow::nested(
            "dataset",
            vec![
                PlanRow::nested("header", scalars(&["created", "count", "format"])),
                PlanRow::nested("records", scalars(&["id", "timestamp"])),
            ],
        )],
    }
}

fn bench_cbor(ctx: &mut Ctx, dir: &str, size_idx: usize) {
    let size = ctx.sizes[size_idx];
    let Some(data) = read_fixture(dir, size, "cbor") else {
        eprintln!("missing {size}.cbor");
        return;
    };
    // yeptris's cbor face: Document parse (zero-copy views) + serialize
    ctx.bench("yeptris-cbor", "cbor", "parsing", size_idx, || {
        let _doc = yeptris::Document::parse_cbor(&data).expect("cbor parse");
    });
    ctx.bench("yeptris-cbor", "cbor", "generation", size_idx, || {
        let doc = yeptris::Document::parse_cbor(&data).expect("cbor parse");
        let _out = doc.serialize_cbor().expect("cbor emit");
    });
    // ciborium: Value decode/encode (the maintained rust CBOR codec)
    ctx.bench("ciborium", "cbor", "parsing", size_idx, || {
        let _v: ciborium::Value = ciborium::from_reader(&data[..]).expect("cbor decode");
    });
    ctx.bench("ciborium", "cbor", "generation", size_idx, || {
        let v: ciborium::Value = ciborium::from_reader(&data[..]).expect("cbor decode");
        let mut out = Vec::new();
        ciborium::into_writer(&v, &mut out).expect("cbor encode");
    });
}

fn os_family() -> &'static str {
    match std::env::consts::OS {
        "macos" => "macos",
        "linux" => "linux",
        "windows" => "windows",
        other => Box::leak(other.to_string().into_boxed_str()),
    }
}

fn arch() -> &'static str {
    match std::env::consts::ARCH {
        "aarch64" => "arm64",
        "x86_64" => "x86_64",
        other => Box::leak(other.to_string().into_boxed_str()),
    }
}

fn runtime_version() -> &'static str {
    Box::leak(env!("SERIALBENCH_RUSTC_VERSION").to_string().into_boxed_str())
}

fn platform_label() -> String {
    std::env::var("SERIALBENCH_PLATFORM").unwrap_or_else(|_| format!("local-{}", arch()))
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    if args.len() < 3 {
        eprintln!("usage: serialbench-rs <fixtures-dir> <out-yaml> [format]");
        std::process::exit(2);
    }
    let fixtures = &args[1];
    let out_path = &args[2];
    let want = args.get(3).map(|s| s.as_str());

    let ctx_inner = std::cell::RefCell::new(Ctx {
        rows: Vec::new(),
        sizes: ["small", "medium", "large"],
        iters: [10, 3, 1],
    });

    for size_idx in 0..3 {
        match want {
            Some("xml") | None => bench_xml(&mut ctx_inner.borrow_mut(), fixtures, size_idx),
            _ => {}
        }
        match want {
            Some("yaml") | None => bench_yaml(&mut ctx_inner.borrow_mut(), fixtures, size_idx),
            _ => {}
        }
        match want {
            Some("toml") | None => bench_toml(&mut ctx_inner.borrow_mut(), fixtures, size_idx),
            _ => {}
        }
        match want {
            Some("json") | None => bench_json(&mut ctx_inner.borrow_mut(), fixtures, size_idx),
            _ => {}
        }
        match want {
            Some("html") | None => bench_html(&mut ctx_inner.borrow_mut(), fixtures, size_idx),
            _ => {}
        }
        match want {
            Some("cbor") | None => bench_cbor(&mut ctx_inner.borrow_mut(), fixtures, size_idx),
            _ => {}
        }
    }

    let ctx = ctx_inner.into_inner();
    let rustc = runtime_version();
    let platform = platform_label();

    let mut out = String::new();
    out.push_str("platform:\n");
    let _ = writeln!(out, "  platform_string: {platform}-rust-{rustc}");
    out.push_str("  kind: native\n");
    let _ = writeln!(out, "  os: {}", os_family());
    let _ = writeln!(out, "  arch: {}", arch());
    out.push_str("  runtime: rust\n");
    let _ = writeln!(out, "  runtime_version: {rustc}");
    out.push_str("benchmark_config:\n");
    out.push_str("  name: rust-full\n");
    out.push_str("  formats: [json, xml, yaml, toml, cbor, html]\n");
    out.push_str("  operations: [parsing, generation, xpath, xquery, validation, streaming, c14n, diff, plan, xslt, xslt30]\n");
    out.push_str("benchmark_result:\n");
    out.push_str("  serializers:\n");
    let _ = writeln!(out, "    - {{name: leptris, format: xml, version: '{}', features: {{xpath: true, xquery: true, xslt: true, xslt30: true, streaming: true}}}}", leptris_bench::VERSION);
    let _ = writeln!(out, "    - {{name: leptris-xsd, format: xml, version: '{}', features: {{validation: true}}}}", leptris_bench::VERSION);
    let _ = writeln!(out, "    - {{name: leptris-schematron, format: xml, version: '{}', features: {{validation: true}}}}", leptris_bench::VERSION);
    let _ = writeln!(out, "    - {{name: leptris-diff, format: xml, version: '{}', features: {{}}}}", leptris_bench::VERSION);
    let _ = writeln!(out, "    - {{name: leptris-plan, format: xml, version: '{}', features: {{}}}}", leptris_bench::VERSION);
    let _ = writeln!(out, "    - {{name: yeptris, format: yaml, version: '{}', features: {{}}}}", yeptris::version());
    let _ = writeln!(out, "    - {{name: yeptris-json, format: json, version: '{}', features: {{}}}}", yeptris::version());
    let _ = writeln!(out, "    - {{name: yeptris-schema, format: json, version: '{}', features: {{validation: true}}}}", yeptris::version());
    let _ = writeln!(out, "    - {{name: yeptris-tape, format: json, version: '{}', features: {{}}}}", yeptris::version());
    let _ = writeln!(out, "    - {{name: yeptris-plan, format: json, version: '{}', features: {{}}}}", yeptris::version());
    let _ = writeln!(out, "    - {{name: yeptris-plan, format: yaml, version: '{}', features: {{}}}}", yeptris::version());
    let _ = writeln!(out, "    - {{name: yeptris-cbor, format: cbor, version: '{}', features: {{}}}}", yeptris::version());
    let _ = writeln!(out, "    - {{name: leptris-c14n, format: xml, version: '{}', features: {{}}}}", leptris_bench::VERSION);
    let _ = writeln!(out, "    - {{name: ciborium, format: cbor, version: '0.2.2', features: {{}}}}");
    let _ = writeln!(out, "    - {{name: leptris, format: html, version: '{}', features: {{html4: true}}}}", leptris_bench::VERSION);
    let _ = writeln!(out, "    - {{name: leptris-whatwg, format: html, version: '{}', features: {{whatwg: true}}}}", leptris_bench::VERSION);
    let _ = writeln!(out, "    - {{name: teptris, format: toml, version: '{}', features: {{}}}}", teptris::engine_version());
    let _ = writeln!(out, "    - {{name: teptris-plan, format: toml, version: '{}', features: {{}}}}", teptris::engine_version());
    let _ = writeln!(out, "    - {{name: teptris-schema, format: toml, version: '{}', features: {{}}}}", teptris::engine_version());
    for (name, fmt, ver) in [
        ("serde-json", "json", "1.0.154"),
        ("simd-json", "json", "0.18.1"),
        ("quick-xml", "xml", "0.42.0"),
        ("roxmltree", "xml", "0.21.1"),
        ("yaml-rust2", "yaml", "0.13.0"),
        ("toml", "toml", "1.1.8"),
    ] {
        let _ = writeln!(out, "    - {{name: {name}, format: {fmt}, version: '{ver}', features: {{}}}}");
    }
    for op in ["parsing", "generation", "xpath", "xquery", "validation", "streaming", "c14n", "diff", "plan", "xslt", "xslt30"] {
        out.push_str(&format!("  {op}:\n"));
        for row in &ctx.rows {
            if row.op == op {
                let _ = writeln!(
                    out,
                    "    - {{adapter: {}, format: {}, data_size: {}, time_per_iteration: {:.9}, iterations_per_second: {:.6}}}",
                    row.adapter, row.format, row.size, row.time_per_iteration, row.iterations_per_second
                );
            }
        }
    }

    std::fs::write(out_path, out).expect("write results");
    println!("rows: {}", ctx.rows.len());
}

#[cfg(test)]
mod tests {
    #[test]
    fn runtime_version_captured() {
        assert!(super::runtime_version().chars().next().unwrap().is_ascii_digit());
    }

    #[test]
    fn platform_defaults_local() {
        // SERIALBENCH_PLATFORM unset in tests -> local-<arch>
        if std::env::var("SERIALBENCH_PLATFORM").is_err() {
            assert!(super::platform_label().starts_with("local-"));
        }
    }
}
