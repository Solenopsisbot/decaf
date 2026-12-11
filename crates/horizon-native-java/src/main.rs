use horizon_native_java::{
    ClassFile, Entrypoint, MethodRef, MixinInjectionPlan, NativeJar, StdHost,
    content::declarations, mixin_plans_in_weave_order, weave_class_with_extras,
    weave_classes_with_extras,
};
use std::{
    collections::BTreeMap,
    fs::File,
    io::{Read, Write},
    path::{Path, PathBuf},
    process::ExitCode,
};

/// Class-parse warnings the `--mixin-plans` report prints. The jar keeps more
/// than this row count only to answer the total; a hostile jar must not turn
/// the report into a megabyte of repeated attribute names.
const MAX_REPORTED_CLASS_ANNOTATION_WARNINGS: usize = 16;

/// Command-line shape: `--json`, `--mixin-plans` and `--weave <out.jar>` may
/// appear anywhere, the remaining arguments are the jar, an optional loader
/// kind, and an optional explicit class.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Cli {
    json: bool,
    parity_facts: bool,
    mixin_plans: bool,
    /// `--weave <out.jar>`: write a woven copy of the jar instead of running it.
    weave: Option<String>,
    /// `--link <jar>`: a dependency jar on the same class path, repeatable.
    links: Vec<String>,
    /// `--game-version <version>`: the release the host reports to the
    /// loader and the game's own version detector.
    game_version: Option<String>,
    /// `--game-block-classes <path>`: the exact prepared 26.3 closure table.
    game_block_classes: Option<String>,
    /// `--client-role`: run the requested Fabric stages in the physical client
    /// environment, including a client-only mod's `main` stage.
    client_role: bool,
    path: String,
    kind: Option<String>,
    class: Option<String>,
}

impl Cli {
    fn parse(args: impl IntoIterator<Item = String>) -> Option<Self> {
        let mut json = false;
        let mut parity_facts = false;
        let mut mixin_plans = false;
        let mut weave = None;
        let mut links = Vec::new();
        let mut game_version = None;
        let mut game_block_classes = None;
        let mut client_role = false;
        let mut positional = Vec::new();
        let mut args = args.into_iter();
        while let Some(arg) = args.next() {
            if arg == "--json" {
                json = true;
            } else if arg == "--parity-facts" {
                parity_facts = true;
                json = true;
            } else if arg == "--mixin-plans" {
                mixin_plans = true;
            } else if arg == "--weave" {
                // The output path is the flag's value, never a positional.
                weave = Some(args.next()?);
            } else if arg == "--link" {
                links.push(args.next()?);
            } else if arg == "--game-version" {
                game_version = Some(args.next()?);
            } else if arg == "--game-block-classes" {
                game_block_classes = Some(args.next()?);
            } else if arg == "--client-role" {
                client_role = true;
            } else {
                positional.push(arg);
            }
        }
        let mut positional = positional.into_iter();
        Some(Self {
            json,
            parity_facts,
            mixin_plans,
            weave,
            links,
            game_version,
            game_block_classes,
            client_role,
            path: positional.next()?,
            kind: positional.next(),
            class: positional.next(),
        })
    }
}

/// One jar entry kept in memory so the woven copy can reproduce it exactly.
struct JarEntry {
    name: String,
    data: Vec<u8>,
    /// The class binary name this entry holds, when the native path loads it.
    class: Option<String>,
    /// Whether the entry was stored uncompressed, kept so the copy does not
    /// change how the jar is packaged.
    stored: bool,
    /// Directory entry (`name` ends in `/`); copied with no bytes.
    directory: bool,
}

/// What `--weave` did, and the only thing a caller reads back.
#[derive(Debug, Clone, PartialEq, Eq)]
struct WeaveReport {
    /// Classes whose bytes changed because at least one plan applied.
    woven_classes: usize,
    /// Classes copied byte-identically because no plan reached them.
    untouched_classes: usize,
    /// Plans the bounded weaver applied.
    woven_plans: usize,
    /// Plans it rejected, or that target a class this jar does not contain.
    skipped_plans: usize,
    /// Synthetic classes the woven bytecode references, added to the jar.
    added_classes: usize,
    /// The jar that was written.
    out: String,
}

impl WeaveReport {
    /// `ok` only once a plan actually reached a class; a jar whose plans the
    /// bounded weaver cannot apply is a reportable failure, not a silent copy.
    fn status(&self) -> &'static str {
        if self.woven_classes > 0 {
            "ok"
        } else {
            "error"
        }
    }

    fn json(&self) -> serde_json::Value {
        serde_json::json!({
            "status": self.status(),
            "woven_classes": self.woven_classes,
            "woven_plans": self.woven_plans,
            "skipped_plans": self.skipped_plans,
            "added_classes": self.added_classes,
            "out": self.out,
        })
    }
}

/// Bounds on the jar `--weave` copies, so a crafted input cannot exhaust memory.
const MAX_WEAVE_ENTRIES: usize = 65_536;
const MAX_WEAVE_ENTRY_BYTES: u64 = 64 * 1024 * 1024;
const MAX_WEAVE_TOTAL_BYTES: u64 = 256 * 1024 * 1024;

/// True for the class entries [`NativeJar::from_path`] loads: the native path
/// skips module descriptors, package markers and multi-release copies.
fn is_native_class(name: &str) -> bool {
    name.ends_with(".class")
        && !name.ends_with("module-info.class")
        && !name.ends_with("package-info.class")
        && !name.starts_with("META-INF/versions/")
}

/// Read every entry of `input` and parse the classes the native path loads.
fn read_jar(input: &Path) -> Result<(Vec<JarEntry>, BTreeMap<String, ClassFile>), String> {
    let file =
        File::open(input).map_err(|error| format!("cannot read {}: {error}", input.display()))?;
    let mut archive = zip::ZipArchive::new(file)
        .map_err(|error| format!("{} is not a readable jar: {error}", input.display()))?;
    if archive.len() > MAX_WEAVE_ENTRIES {
        return Err(format!(
            "{} has {} entries; the bounded weaver copies at most {MAX_WEAVE_ENTRIES}",
            input.display(),
            archive.len()
        ));
    }
    let mut entries = Vec::with_capacity(archive.len());
    let mut classes = BTreeMap::new();
    let mut total = 0u64;
    for index in 0..archive.len() {
        let mut entry = archive
            .by_index(index)
            .map_err(|error| format!("{}: entry {index}: {error}", input.display()))?;
        let name = entry
            .name()
            .map_err(|error| format!("{}: entry {index}: {error}", input.display()))?
            .into_owned();
        if name.ends_with('/') {
            entries.push(JarEntry {
                name,
                data: Vec::new(),
                class: None,
                stored: true,
                directory: true,
            });
            continue;
        }
        let size = entry.size();
        if size > MAX_WEAVE_ENTRY_BYTES || total.saturating_add(size) > MAX_WEAVE_TOTAL_BYTES {
            return Err(format!(
                "{}: entry {name} is {} bytes, past the bounded weave limits",
                input.display(),
                size
            ));
        }
        let stored = entry.compression() == zip::CompressionMethod::Stored;
        let mut data = Vec::with_capacity(size as usize);
        entry
            .read_to_end(&mut data)
            .map_err(|error| format!("{}: entry {name}: {error}", input.display()))?;
        total = total.saturating_add(data.len() as u64);
        let class = if is_native_class(&name) {
            let class = ClassFile::parse(&data)
                .map_err(|error| format!("{}: entry {name}: {error}", input.display()))?;
            let class_name = class.name.clone();
            classes.entry(class_name.clone()).or_insert(class);
            Some(class_name)
        } else {
            None
        };
        entries.push(JarEntry {
            name,
            data,
            class,
            stored,
            directory: false,
        });
    }
    Ok((entries, classes))
}

/// Weave one class, dropping the plans the bounded weaver rejects.
///
/// Returns the class bytes when at least one plan applied, how many did, and the
/// synthetic classes the rewrite references.  A plan the weaver cannot apply
/// (`INVOKE`, cancelling a `void` target, an unreadable target method) is a
/// diagnostic, never a reason to abandon the jar.
fn weave_one(
    classes: &BTreeMap<String, ClassFile>,
    owner: &str,
    plans: &[&MixinInjectionPlan],
) -> (Option<Vec<u8>>, usize, BTreeMap<String, Vec<u8>>) {
    let class = classes[owner].clone();
    let owned = plans.iter().map(|plan| (*plan).clone()).collect::<Vec<_>>();
    if let Ok((bytes, added)) = weave_class_with_extras(&class, &owned) {
        return (Some(bytes), owned.len(), added);
    }
    // The class as a whole was rejected, so find the plans it accepts, in the
    // order `weave_class` applies them: HEAD first, then RETURN/TAIL.
    let mut ordered = plans.to_vec();
    ordered.sort_by_key(|plan| plan.at == "RETURN" || plan.at == "TAIL");
    let mut current = class;
    let mut woven = None;
    let mut applied = 0;
    let mut added = BTreeMap::new();
    for plan in ordered {
        let Ok((bytes, extras)) = weave_class_with_extras(&current, std::slice::from_ref(plan))
        else {
            continue;
        };
        let Ok(next) = ClassFile::parse(&bytes) else {
            break;
        };
        current = next;
        woven = Some(bytes);
        applied += 1;
        added.extend(extras);
    }
    (woven, applied, added)
}

/// Write `entries` to `output`, swapping in woven bytes for the classes a plan
/// reached and copying everything else byte for byte.
///
/// `plans` are in the order their callbacks should run; applying them in the
/// order the weaver needs is this function's job.
fn write_woven_jar(
    output: &Path,
    entries: &[JarEntry],
    classes: &BTreeMap<String, ClassFile>,
    plans: &[MixinInjectionPlan],
) -> Result<WeaveReport, String> {
    let plans = mixin_plans_in_weave_order(plans);
    let mut by_owner: BTreeMap<&str, Vec<&MixinInjectionPlan>> = BTreeMap::new();
    let mut skipped_plans = 0;
    for plan in &plans {
        if classes.contains_key(plan.target.owner.as_str()) {
            by_owner
                .entry(plan.target.owner.as_str())
                .or_default()
                .push(plan);
        } else {
            skipped_plans += 1;
        }
    }
    let mut woven: BTreeMap<String, Vec<u8>> = BTreeMap::new();
    let mut added: BTreeMap<String, Vec<u8>> = BTreeMap::new();
    let mut woven_plans = 0;
    let resolved = by_owner
        .values()
        .flatten()
        .map(|plan| (*plan).clone())
        .collect::<Vec<_>>();
    if !resolved.is_empty() {
        // The common case: the weaver applies every plan in one pass.  When it
        // rejects one, isolate per class and then per plan so the jar is
        // written with what it could apply instead of nothing at all.
        match weave_classes_with_extras(classes, &resolved) {
            Ok(output) => {
                for owner in by_owner.keys() {
                    if let Some(class_bytes) = output.classes.get(*owner) {
                        woven.insert((*owner).to_owned(), class_bytes.clone());
                    }
                }
                added = output.added;
                woven_plans = resolved.len();
            }
            Err(_) => {
                for (owner, owner_plans) in &by_owner {
                    let (class_bytes, applied, extras) = weave_one(classes, owner, owner_plans);
                    woven_plans += applied;
                    skipped_plans += owner_plans.len() - applied;
                    if let Some(class_bytes) = class_bytes {
                        woven.insert((*owner).to_owned(), class_bytes);
                    }
                    added.extend(extras);
                }
            }
        }
    }
    let extra = added
        .into_iter()
        .filter(|(name, _)| {
            // A jar that declares the class keeps its own copy; only an entry
            // whose internal name differs could collide, and such a jar is
            // malformed enough to prefer its own bytes.
            !entries
                .iter()
                .any(|entry| entry.name == format!("{name}.class"))
        })
        .map(|(name, data)| JarEntry {
            name: format!("{name}.class"),
            data,
            class: Some(name),
            stored: false,
            directory: false,
        })
        .collect::<Vec<_>>();
    let added_classes = extra.len();

    let file = File::create(output)
        .map_err(|error| format!("cannot write {}: {error}", output.display()))?;
    let mut archive = zip::ZipWriter::new(file);
    for entry in entries.iter().chain(extra.iter()) {
        let fail = |error: zip::result::ZipError| {
            format!(
                "cannot write {} into {}: {error}",
                entry.name,
                output.display()
            )
        };
        let options = zip::write::SimpleFileOptions::default().compression_method(
            if entry.stored || entry.directory {
                zip::CompressionMethod::Stored
            } else {
                zip::CompressionMethod::Deflated
            },
        );
        if entry.directory {
            archive
                .add_directory(entry.name.as_str(), options)
                .map_err(fail)?;
            continue;
        }
        let bytes = entry
            .class
            .as_ref()
            .and_then(|name| woven.get(name))
            .map_or(entry.data.as_slice(), Vec::as_slice);
        archive
            .start_file(entry.name.as_str(), options)
            .map_err(fail)?;
        archive.write_all(bytes).map_err(|error| {
            format!(
                "cannot write {} into {}: {error}",
                entry.name,
                output.display()
            )
        })?;
    }
    archive
        .finish()
        .map_err(|error| format!("cannot finish {}: {error}", output.display()))?;
    let untouched_classes = entries
        .iter()
        .filter(|entry| {
            entry
                .class
                .as_ref()
                .is_some_and(|name| !woven.contains_key(name))
        })
        .count();
    Ok(WeaveReport {
        woven_classes: woven.len(),
        untouched_classes,
        woven_plans,
        skipped_plans,
        added_classes,
        out: output.display().to_string(),
    })
}

/// Copy `input` to `output`, weaving every Mixin plan the bounded weaver can
/// apply and leaving every other entry untouched.
///
/// Plan discovery is the same one `--mixin-plans` reports, so a plan the
/// loader would execute is exactly a plan this copies into the jar.  Plans the
/// weaver rejects stay in the report as `skipped_plans`; the jar is still
/// written.  A status of `ok` needs at least one woven class, and the output is
/// the only file this ever creates.
fn weave_jar(input: &Path, output: &Path) -> Result<WeaveReport, String> {
    if output.exists()
        && let (Ok(source), Ok(target)) =
            (std::fs::canonicalize(input), std::fs::canonicalize(output))
        && source == target
    {
        return Err(format!(
            "refusing to weave {} onto itself; pass a different output jar",
            input.display()
        ));
    }
    let (entries, classes) = read_jar(input)?;
    // From the jar rather than its classes alone: the callback order depends on
    // the Mixin configs, which only the metadata read sees.
    let plans = NativeJar::from_path(input)
        .map_err(|error| format!("{}: {error}", input.display()))?
        .mixin_plans_in_apply_order();
    write_woven_jar(output, &entries, &classes, &plans)
}

/// `--weave <out.jar>`: write the woven jar and report what reached it.
fn weave_main(input: &str, output: &str, json: bool) -> ExitCode {
    let report = match weave_jar(Path::new(input), Path::new(output)) {
        Ok(report) => report,
        Err(error) => {
            println!(
                "{}",
                serde_json::json!({"status": "error", "stage": "weave", "error": error})
            );
            eprintln!("weave failed: {error}");
            return ExitCode::FAILURE;
        }
    };
    if !json {
        println!(
            "woven {} plan(s) into {} class(es); {} class(es) had no plan, {} plan(s) skipped, {} class(es) added -> {}",
            report.woven_plans,
            report.woven_classes,
            report.untouched_classes,
            report.skipped_plans,
            report.added_classes,
            report.out
        );
    }
    println!("{}", report.json());
    if report.woven_classes == 0 {
        if report.skipped_plans > 0 {
            eprintln!(
                "weave wrote {} without applying a plan; the bounded weaver rejected all {} plan(s)",
                report.out, report.skipped_plans
            );
        } else {
            eprintln!(
                "weave wrote {} without applying a plan; {} declares no Mixin plan the bounded weaver can apply",
                report.out, input
            );
        }
        return ExitCode::FAILURE;
    }
    ExitCode::SUCCESS
}

/// Render a method as `owner#name(descriptor)`.
///
/// The descriptor keeps its own parentheses, so a concrete method reads
/// `demo/Target#greet(Ljava/lang/String;)Ljava/lang/String;` and a
/// descriptor-less `@Inject(method = "greet")` reads `demo/Target#greet`.
fn method_label(method: &MethodRef) -> String {
    format!("{}#{}{}", method.owner, method.name, method.descriptor)
}

/// Sorted, deduplicated `owner#name(descriptor)` labels for target methods.
fn mixin_target_labels<'a>(targets: impl IntoIterator<Item = &'a MethodRef>) -> Vec<String> {
    let mut labels = targets.into_iter().map(method_label).collect::<Vec<_>>();
    labels.sort();
    labels.dedup();
    labels
}

/// Sort key for the plan report, mirroring the discovery order.
fn mixin_plan_sort_key(
    plan: &MixinInjectionPlan,
) -> (
    String,
    String,
    String,
    String,
    String,
    String,
    String,
    String,
    bool,
) {
    (
        plan.target.owner.clone(),
        plan.target.name.clone(),
        plan.target.descriptor.clone(),
        plan.at.clone(),
        plan.callback.owner.clone(),
        plan.callback.name.clone(),
        plan.callback.descriptor.clone(),
        plan.invoke_target
            .clone()
            .map_or_else(String::new, |target| method_label(&target)),
        plan.cancellable,
    )
}

/// Report rows for discovered plans, sorted and deduplicated.
///
/// `callback` carries the mixin class and method (`owner#name`) because a
/// callback only makes sense together with the class that declares it;
/// `callback_descriptor` holds the rest of its signature.
fn selector_for<'a>(
    plan: &MixinInjectionPlan,
    selectors: &'a [horizon_native_java::MixinPlanSelectors],
) -> Option<&'a horizon_native_java::MixinPlanSelectors> {
    selectors.iter().find(|selector| {
        selector.target == plan.target
            && selector.callback == plan.callback
            && selector.at == plan.at
    })
}

fn mixin_plan_entries(
    plans: &[MixinInjectionPlan],
    selectors: &[horizon_native_java::MixinPlanSelectors],
) -> Vec<serde_json::Value> {
    let mut plans = plans.to_vec();
    plans.sort_by_key(mixin_plan_sort_key);
    plans.dedup();
    plans
        .iter()
        .map(|plan| {
            let selector = selector_for(plan, selectors);
            serde_json::json!({
                "target": plan.target.owner,
                "method": plan.target.name,
                "descriptor": plan.target.descriptor,
                "callback": format!("{}#{}", plan.callback.owner, plan.callback.name),
                "callback_descriptor": plan.callback.descriptor,
                "at": plan.at,
                "invoke_target": plan.invoke_target.as_ref().map(method_label),
                "cancellable": plan.cancellable,
                "method_descriptor": plan.target.descriptor,
                "ordinal": selector.and_then(|s| s.ordinal),
                "opcode": selector.and_then(|s| s.opcode),
                "shift": selector.and_then(|s| s.shift.clone()),
                "by": selector.and_then(|s| (s.shift.as_deref() == Some("BY")).then_some(s.by)).flatten(),
                "slice": selector.and_then(|s| match (&s.slice_from, &s.slice_to) {
                    (Some(from), Some(to)) => Some(serde_json::json!({"from": from, "to": to})),
                    _ => None,
                }),
            })
        })
        .collect()
}

fn anchor_plan_entries(
    plans: &[horizon_native_java::MixinAnchorPlan],
    selectors: &[horizon_native_java::MixinPlanSelectors],
) -> Vec<serde_json::Value> {
    plans.iter().map(|plan| {
        let selector = selectors.iter().find(|s| s.target == plan.target && s.callback == plan.callback && s.at == plan.at && s.opcode == plan.opcode);
        let field_access = plan.site.as_deref().and_then(|site| site.rsplit_once(':')
            .and_then(|(_, direction)| matches!(direction, "GET" | "PUT").then_some(direction)));
        serde_json::json!({
            "target": plan.target.owner, "method": plan.target.name, "descriptor": plan.target.descriptor,
            "method_descriptor": plan.target.descriptor,
            "callback": format!("{}#{}", plan.callback.owner, plan.callback.name),
            "callback_descriptor": plan.callback.descriptor, "at": plan.at, "site": plan.site,
            "opcode": selector.and_then(|s| s.opcode), "field_access": field_access,
            "ordinal": selector.and_then(|s| s.ordinal),
            "shift": selector.and_then(|s| s.shift.clone()),
            "by": selector.and_then(|s| (s.shift.as_deref() == Some("BY")).then_some(s.by)).flatten(),
            "slice": selector.and_then(|s| match (&s.slice_from, &s.slice_to) {
                (Some(from), Some(to)) => Some(serde_json::json!({"from": from, "to": to})),
                _ => None,
            }),
            "cancellable": plan.cancellable, "redirect": plan.redirect,
        })
    }).collect()
}

fn modify_arg_entries(
    plans: &[horizon_native_java::MixinModifyArgPlan],
    selectors: &[horizon_native_java::MixinPlanSelectors],
) -> Vec<serde_json::Value> {
    plans.iter().map(|plan| {
        let selector = selectors.iter().find(|s| s.target == plan.target && s.callback == plan.callback && s.at == "INVOKE");
        serde_json::json!({
            "target": plan.target.owner, "method": plan.target.name, "descriptor": plan.target.descriptor,
            "method_descriptor": plan.target.descriptor,
            "callback": format!("{}#{}", plan.callback.owner, plan.callback.name),
            "callback_descriptor": plan.callback.descriptor, "at": "INVOKE",
            "invoke_target": method_label(&plan.invoke_target),
            "ordinal": selector.and_then(|s| s.ordinal),
            "opcode": selector.and_then(|s| s.opcode),
            "shift": selector.and_then(|s| s.shift.clone()),
            "by": selector.and_then(|s| (s.shift.as_deref() == Some("BY")).then_some(s.by)).flatten(),
            "slice": selector.and_then(|s| match (&s.slice_from, &s.slice_to) {
                (Some(from), Some(to)) => Some(serde_json::json!({"from": from, "to": to})),
                _ => None,
            }),
        })
    }).collect()
}

fn modify_variable_entries(
    plans: &[horizon_native_java::MixinModifyVariablePlan],
    selectors: &[horizon_native_java::MixinPlanSelectors],
) -> Vec<serde_json::Value> {
    plans.iter().map(|plan| {
        let selector = selectors.iter().find(|s| s.target == plan.target && s.callback == plan.callback && s.at == plan.at);
        serde_json::json!({
            "target": plan.target.owner, "method": plan.target.name, "descriptor": plan.target.descriptor,
            "method_descriptor": plan.target.descriptor,
            "callback": format!("{}#{}", plan.callback.owner, plan.callback.name),
            "callback_descriptor": plan.callback.descriptor, "at": plan.at,
            "ordinal": selector.and_then(|s| s.ordinal),
            "opcode": selector.and_then(|s| s.opcode),
            "shift": selector.and_then(|s| s.shift.clone()),
            "by": selector.and_then(|s| (s.shift.as_deref() == Some("BY")).then_some(s.by)).flatten(),
            "slice": selector.and_then(|s| match (&s.slice_from, &s.slice_to) {
                (Some(from), Some(to)) => Some(serde_json::json!({"from": from, "to": to})),
                _ => None,
            }),
        })
    }).collect()
}

fn interface_plan_entries(
    plans: &[horizon_native_java::MixinInterfacePlan],
) -> Vec<serde_json::Value> {
    plans
        .iter()
        .map(|plan| {
            serde_json::json!({
                "mixin": plan.mixin,
                "target": plan.target,
                "interfaces": plan.interfaces,
                "added_fields": plan.added_fields.iter().map(method_label).collect::<Vec<_>>(),
                "added_methods": plan.added_methods.iter().map(method_label).collect::<Vec<_>>(),
                "has_initializer": plan.has_initializer,
            })
        })
        .collect()
}

fn overwrite_plan_entry(plan: &MixinInjectionPlan, reason: Option<&str>) -> serde_json::Value {
    let mut entry = serde_json::json!({
        "target": plan.target.owner,
        "method": plan.target.name,
        "descriptor": plan.target.descriptor,
        "method_descriptor": plan.target.descriptor,
        "mixin": plan.callback.owner,
        "callback": format!("{}#{}", plan.callback.owner, plan.callback.name),
        "callback_descriptor": plan.callback.descriptor,
    });
    if let Some(reason) = reason {
        entry["reason"] = serde_json::Value::String(reason.to_owned());
    }
    entry
}

fn overwrite_plan_entries(plans: &[MixinInjectionPlan]) -> Vec<serde_json::Value> {
    plans
        .iter()
        .map(|plan| overwrite_plan_entry(plan, None))
        .collect()
}

fn unresolved_overwrite_plan_entries(
    plans: &[(MixinInjectionPlan, String)],
) -> Vec<serde_json::Value> {
    plans
        .iter()
        .map(|(plan, reason)| overwrite_plan_entry(plan, Some(reason)))
        .collect()
}

fn mixin_plans_json(jar: &NativeJar) -> serde_json::Value {
    let plans = jar.mixin_injection_plans();
    let interface_plans = jar.mixin_interface_plans();
    let unresolved = jar.unresolved_invoke_plans();
    let overwrite_plans = jar.mixin_overwrite_plans();
    let unresolved_overwrite_plans = jar.unresolved_overwrite_plans();
    let class_warnings = jar.class_annotation_warnings();
    let selectors = jar.mixin_plan_selectors();
    let configs = jar
        .mixin_configs()
        .iter()
        .map(|config| {
            serde_json::json!({
                "path": config.path,
                "package": config.package,
                "mixins": config.mixins,
                "client": config.client,
                "server": config.server,
                "required": config.required,
                "priority": config.priority,
                "mixin_priority": config.mixin_priority,
            })
        })
        .collect::<Vec<_>>();
    serde_json::json!({
        "status": "ok",
        "targets": mixin_target_labels(plans.iter().map(|plan| &plan.target)),
        "plans": mixin_plan_entries(&plans, &selectors),
        "interface_plans": interface_plan_entries(&interface_plans),
        "unresolved": mixin_plan_entries(&unresolved, &selectors),
        "anchor_plans": anchor_plan_entries(&jar.mixin_anchor_plans(), &selectors),
        "unresolved_anchor_plans": anchor_plan_entries(&jar.unresolved_anchor_plans().into_iter().map(|(plan, _)| plan).collect::<Vec<_>>(), &selectors),
        "overwrite_plans": overwrite_plan_entries(&overwrite_plans),
        "unresolved_overwrite_plans": unresolved_overwrite_plan_entries(&unresolved_overwrite_plans),
        "modify_arg_plans": modify_arg_entries(&jar.mixin_modify_arg_plans(), &selectors),
        "unresolved_modify_arg_plans": modify_arg_entries(&jar.unresolved_modify_arg_plans().into_iter().map(|(plan, _)| plan).collect::<Vec<_>>(), &selectors),
        "modify_variable_plans": modify_variable_entries(&jar.mixin_modify_variable_plans(), &selectors),
        "unresolved_modify_variable_plans": modify_variable_entries(&jar.unresolved_modify_variable_plans().into_iter().map(|(plan, _)| plan).collect::<Vec<_>>(), &selectors),
        "configs": configs,
        "config_errors": jar
            .mixin_config_errors()
            .iter()
            .map(|(path, reason)| serde_json::json!([path, reason]))
            .collect::<Vec<_>>(),
        "class_annotation_warnings": class_warnings
            .iter()
            .take(MAX_REPORTED_CLASS_ANNOTATION_WARNINGS)
            .cloned()
            .collect::<Vec<_>>(),
        "class_annotation_warnings_total": class_warnings.len(),
    })
}

/// The jar's own menu types ([`NativeJar::menu_type_declarations`]) as the bake reads them:
/// `[{"id", "file"}]` for each one with an exact declaration, and `[{"id", "reason"}]` for each
/// one without.
fn menu_declarations_json(
    jar: &NativeJar,
    host: &mut StdHost,
) -> (serde_json::Value, serde_json::Value) {
    let mut menus = Vec::new();
    let mut refusals = Vec::new();
    for declaration in jar.menu_type_declarations(host) {
        match declaration.layout {
            Ok(layout) => menus
                .push(serde_json::json!({ "id": declaration.id, "file": layout.declaration() })),
            Err(reason) => {
                refusals.push(serde_json::json!({ "id": declaration.id, "reason": reason }))
            }
        }
    }
    (menus.into(), refusals.into())
}

fn execution_json(
    kind: &str,
    entrypoints: &[Entrypoint],
    calls: usize,
    host: &StdHost,
    jar: &NativeJar,
) -> serde_json::Value {
    // The typed blocks and items as the fork's content declarations, for the offline bake
    // (`tools/bake.py`): the file value plus the id the package's path comes from.
    let typed = declarations(host.registrations());
    let content = |block: bool| -> Vec<serde_json::Value> {
        typed
            .iter()
            .filter(|declaration| declaration.is_block() == block)
            .map(|declaration| {
                serde_json::json!({ "id": declaration.id(), "file": declaration.file_json() })
            })
            .collect()
    };
    let interface_plans = jar.mixin_interface_plans();
    let mut interface_targets: Vec<String> = interface_plans
        .iter()
        .map(|plan| plan.target.clone())
        .collect();
    interface_targets.sort();
    interface_targets.dedup();
    serde_json::json!({
        "status": "ok",
        "kind": kind,
        "entrypoints": entrypoints.iter().map(|entry| &entry.class).collect::<Vec<_>>(),
        "host_calls": calls,
        "unknown_host_call_count": host.unknown_host_call_count(),
        "unknown_host_calls": host.unknown_host_calls(),
        "client_registrations": host.client_registration_summary(),
        "parked_threads": parked_threads_json(host),
        "nondeterministic": host.nondeterministic_markers(),
        "payload_directions": host
            .payload_registrations()
            .iter()
            .map(|registration| registration.direction.clone())
            .collect::<Vec<_>>(),
        "registrations": horizon_native_java::verdict::registration_facts(host),
        "content": {
            "blocks": content(true),
            "items": content(false),
            // The mods `isModLoaded` finds from this jar: its own, then the nested jars it
            // loaded. The bake makes exactly these its packages (`_mod_packages`).
            "mods": host.loaded_jar_mods(jar.fabric_id.as_deref().or(jar.neoforge_id.as_deref())),
            // The data component types the jar built and registered with a persistent codec:
            // Sunrise's NBT component types, which the items' `components` may name.
            "component_types": host
                .jar_component_types()
                .into_iter()
                .filter(|kind| kind.persistent)
                .map(|kind| kind.id)
                .collect::<Vec<_>>(),
        },
        "listeners": host.listener_registrations().count(),
        "events": host.posted_event_count(),
        "mixin_targets": mixin_target_labels(
            jar.discovered_mixin_targets().iter()
        ),
        "mixin_plans": jar.mixin_injection_plans().len(),
        "mixin_interface_plans": interface_plans.len(),
        "mixin_interface_targets": interface_targets,
        "mixin_configs": jar.mixin_configs().len(),
    })
}

/// The interpreter's Mixin refusal (`horizon_native_java::pack_mixin_refusal`) of the jar at
/// `path` and the `links`, each named by its file name; a file that cannot be read is refused
/// too, since what it holds is unknown.
fn pack_mixin_refusal_of(path: &str, links: &[String]) -> Option<String> {
    let mut jars = Vec::new();
    for file in std::iter::once(path).chain(links.iter().map(String::as_str)) {
        let name = Path::new(file).file_name().map_or_else(
            || file.to_owned(),
            |name| name.to_string_lossy().into_owned(),
        );
        match std::fs::read(file) {
            Ok(bytes) => jars.push((name, bytes)),
            Err(error) => {
                return Some(format!(
                    "the interpreter cannot apply Mixin, so it runs no pack with any: {name}: cannot be read: {error}"
                ));
            }
        }
    }
    horizon_native_java::pack_mixin_refusal(
        jars.iter()
            .map(|(name, bytes)| (name.as_str(), bytes.as_slice())),
    )
    .map(|refusal| refusal.to_string())
}

fn main() -> ExitCode {
    let Some(cli) = Cli::parse(std::env::args().skip(1)) else {
        eprintln!(
            "usage: horizon-native-java [--json] [--mixin-plans] [--weave <out.jar>] \
             [--link <jar>]... [--game-version <version>] [--game-block-classes <path>] [--client-role] <mod.jar> \
             [main|client|server|neoforge] [class]"
        );
        return ExitCode::FAILURE;
    };
    let Cli {
        json,
        parity_facts,
        mixin_plans,
        weave,
        links,
        game_version,
        game_block_classes,
        client_role,
        path,
        kind: requested_kind,
        class: explicit_class,
    } = cli;
    // Weaving is its own mode: it never executes the jar, so it needs neither
    // an entrypoint nor a loader kind.
    if let Some(output) = weave {
        return weave_main(&path, &output, json);
    }
    let mut kind = requested_kind.clone().unwrap_or_else(|| "main".to_owned());
    // The census can ask for NeoForge's physical client side explicitly.
    let force_client = kind == "neoforge-client" || client_role;
    if kind == "neoforge-client" {
        kind = "neoforge".to_owned();
    }
    let requested_kind = requested_kind.map(|k| {
        if k == "neoforge-client" {
            "neoforge".to_owned()
        } else {
            k
        }
    });
    let jar = match NativeJar::from_path(&PathBuf::from(&path)) {
        Ok(jar) => jar,
        Err(error) => {
            if json {
                println!(
                    "{}",
                    serde_json::json!({"status": "error", "stage": "load", "error": error.to_string()})
                );
            } else {
                eprintln!("error loading jar: {error}");
            }
            return ExitCode::FAILURE;
        }
    };
    // Planning is a separate question from execution: report what the jar's
    // annotations would weave and stop, even when the jar declares no
    // entrypoint at all.
    if mixin_plans {
        println!("{}", mixin_plans_json(&jar));
        return ExitCode::SUCCESS;
    }
    // `main,server` names several stages, run in that order the way the
    // loader runs them (Fabric's `Hooks.startServer`: `main`, then `server`).
    let requested_stages: Vec<String> = requested_kind
        .as_deref()
        .map(|kinds| kinds.split(',').map(str::to_owned).collect())
        .unwrap_or_default();
    if requested_stages.len() > 1 {
        if explicit_class.is_some() {
            eprintln!("an explicit class runs one stage; name one kind with it");
            return ExitCode::FAILURE;
        }
        kind = requested_stages.join(",");
    }
    // The stage each entrypoint below runs under, when several are named.
    let mut entry_stages = Vec::new();
    let entrypoints = if let Some(class) = explicit_class {
        vec![horizon_native_java::Entrypoint {
            class,
            method: None,
            adapter: None,
        }]
    } else if requested_stages.len() > 1 {
        // Every stage's own side is a server unless it is `client`.
        let mut entries = Vec::new();
        for stage in &requested_stages {
            let side = if client_role || stage == "client" {
                "CLIENT"
            } else {
                "SERVER"
            };
            for entry in jar.discover_entrypoints_on(stage, side) {
                entry_stages.push(stage.clone());
                entries.push(entry);
            }
        }
        entries
    } else {
        // A NeoForge `@Mod` class can be limited to one physical side; the
        // probe runs the client role only when asked for `client`, and every
        // other role is a server, as the dedicated-server ledger is.
        let side = if kind == "client" || force_client {
            "CLIENT"
        } else {
            "SERVER"
        };
        let selected_kind = match requested_kind.as_deref() {
            Some(_) => Some(kind.clone()),
            None => ["main", "client", "server", "neoforge"]
                .into_iter()
                .find(|candidate| !jar.discover_entrypoints_on(candidate, side).is_empty())
                .map(str::to_owned),
        };
        if let Some(selected_kind) = selected_kind {
            kind = selected_kind.clone();
            jar.discover_entrypoints_on(&selected_kind, side)
        } else {
            Vec::new()
        }
    };
    if entrypoints.is_empty() {
        if json {
            println!(
                "{}",
                serde_json::json!({"status": "error", "stage": "discover", "kind": kind, "error": "no entrypoint"})
            );
        } else {
            eprintln!("no {kind} entrypoint in metadata; pass its class as the third argument");
        }
        return ExitCode::FAILURE;
    };
    // The interpreter cannot apply Mixin, so it runs no pack that has any (`pack_mixins.rs`): the
    // jar and its `--link`ed jars are checked from their bytes before the host is seeded, so
    // before any of their Java runs. The refusal is a `load` stop, which the census and the
    // parity board read as a refusal. It comes after entrypoint discovery (metadata only, no
    // Java) so that a kind the jar has no entrypoint for still answers `no entrypoint`: the
    // parity board walks a jar's kinds on that answer and runs HotSpot under the kind it stops
    // at, which must not depend on this rule.
    if let Some(reason) = pack_mixin_refusal_of(&path, &links) {
        if json {
            println!(
                "{}",
                serde_json::json!({"status": "error", "stage": "load", "error": reason})
            );
        } else {
            eprintln!("refused: {reason}");
        }
        return ExitCode::FAILURE;
    }
    // A probe run is a dedicated server unless it asked for the client role.
    // A multi-stage run containing `client` is a physical client run.
    let force_client = force_client || kind.split(',').any(|stage| stage == "client");
    let side = if kind == "client" || force_client {
        "CLIENT"
    } else {
        "SERVER"
    };
    let is_neoforge_run = kind
        .split(',')
        .any(|stage| stage == "neoforge" || stage == "neoforge-client");
    let mut seed = StdHost::with_counted_history()
        .with_environment_type(side)
        .with_neoforge_game_classes(is_neoforge_run);
    if let Some(version) = game_version {
        seed = seed.with_game_version(version);
    }
    if let Some(path) = game_block_classes {
        seed = match seed.with_game_block_classes_file(path) {
            Ok(seed) => seed,
            Err(error) => {
                if json {
                    println!(
                        "{}",
                        serde_json::json!({"status": "error", "stage": "game-data", "error": error})
                    );
                } else {
                    eprintln!("error loading game block classes: {error}");
                }
                return ExitCode::FAILURE;
            }
        };
    }
    let mut host = match jar.try_seed_host(seed) {
        Ok(host) => host,
        Err(error) => {
            if json {
                println!(
                    "{}",
                    serde_json::json!({"status": "error", "stage": "load", "error": error})
                );
            } else {
                eprintln!("error loading jar: {error}");
            }
            return ExitCode::FAILURE;
        }
    };
    let mut linked = Vec::new();
    for link in &links {
        let dependency = match NativeJar::from_path(&PathBuf::from(link)) {
            Ok(dependency) => dependency,
            Err(error) => {
                if json {
                    println!(
                        "{}",
                        serde_json::json!({"status": "error", "stage": "load", "error": format!("{link}: {error}")})
                    );
                } else {
                    eprintln!("error loading {link}: {error}");
                }
                return ExitCode::FAILURE;
            }
        };
        if let Err(error) = host.link_jar(link.clone(), &dependency) {
            if json {
                println!(
                    "{}",
                    serde_json::json!({"status": "error", "stage": "load", "error": error.to_string()})
                );
            } else {
                eprintln!("error linking {link}: {error}");
            }
            return ExitCode::FAILURE;
        }
        linked.push(dependency);
    }
    // Each entrypoint runs under the stage that names it. A failing one is
    // recorded and the rest still run, as in the game's loader (`load_jar`
    // after #31): the failure is this interpreter's limit, not a reason to
    // drop an entrypoint the jar ships. The verdict is the game's own.
    let mut calls = 0;
    let mut ran = 0;
    let mut failed_classes = Vec::new();
    // The Mixin callbacks a real server runs as it bootstraps game classes, before any
    // entrypoint (`bootstrap_mixins.rs`): the jar's, its nested jars' and the `--link`ed jars'
    // (all on this one host), in one pass. One that throws stops the game: no entrypoint runs.
    let mut failures = horizon_native_java::run_bootstrap_injectors(
        &mut [horizon_native_java::BootstrapUnit {
            runner: &jar,
            host: &mut host,
            sources: std::iter::once(&jar).chain(linked.iter()).collect(),
        }],
        &horizon_native_java::ExecutionBudget::UNBOUNDED,
    );
    let server = kind != "client" && !force_client;
    let mut phases = Vec::new();
    let mut failure_cursor = 0;
    let mut checkpoint = |stage: &str, host: &StdHost, failures: &[String]| {
        if parity_facts {
            phases.push(serde_json::json!({
                "stage": stage, "failures": &failures[failure_cursor..],
                "registrations": horizon_native_java::verdict::registration_facts(host),
                "events": horizon_native_java::verdict::event_facts(host, &jar, server),
            }));
            failure_cursor = failures.len();
        }
    };
    checkpoint("bootstrap_mixins", &host, &failures);
    let booted = failures.is_empty();
    for (index, entry) in entrypoints.iter().enumerate().filter(|_| booted) {
        let stage = entry_stages.get(index).unwrap_or(&kind);
        if let Some(adapter) = entry.adapter.as_deref() {
            failures.push(format!(
                "{}: Fabric entrypoint adapter {adapter} is not supported by the native path",
                entry.class
            ));
            continue;
        }
        match jar.execute(&entry.class, entry.method.as_deref(), stage, &mut host) {
            Ok(report) => {
                calls += report.calls;
                ran += 1;
            }
            Err(entry_error) => {
                failed_classes.push(entry.class.as_str());
                failures.push(format!("{stage} {}: {entry_error}", entry.class));
            }
        }
    }
    // FML injects each container's `@EventBusSubscriber` classes once its `@Mod` classes are
    // built (`neoforge_inject.rs`); a failed injection fails that container.
    // Then NeoForge's loading stages, each followed by its deferred work
    // (`neoforge_lifecycle.rs`): what the jar's lifecycle listeners do is part of its load.
    if booted {
        checkpoint("entrypoints", &host, &failures);
    }
    if ran > 0 {
        let budget = horizon_native_java::ExecutionBudget::UNBOUNDED;
        failures.extend(jar.inject_event_subscribers(&mut host, &budget, &failed_classes));
        checkpoint("inject_event_subscribers", &host, &failures);
        for stage in horizon_native_java::neoforge_lifecycle::LoadingStage::ALL {
            failures.extend(jar.run_loading_stage(stage, &mut host, &budget));
            failures.extend(jar.run_deferred_work(&mut host, &budget));
            if parity_facts {
                checkpoint(&format!("lifecycle.{stage:?}"), &host, &failures);
            }
        }
        jar.populate_block_shapes(&mut host, &budget);
        // The items' default components of the jar's own types, once those are registered.
        jar.declare_jar_component_defaults(&mut host);
        checkpoint("content_defaults", &host, &failures);
    }
    if parity_facts {
        let counted_calls = horizon_native_java::verdict::counted_calls(&host);
        println!(
            "{}",
            serde_json::json!({
                "status": "ok", "kind": kind, "phases": phases, "ran": ran,
                "verdict": horizon_native_java::verdict::verdict(ran, failures.len(), host.unknown_host_call_count()),
                "failed": failures, "counted_calls": counted_calls,
                "unknown_host_call_count": host.unknown_host_call_count(),
                "registrations": horizon_native_java::verdict::registration_facts(&host),
                "game_listeners": horizon_native_java::verdict::event_facts(&host, &jar, server),
            })
        );
        return ExitCode::SUCCESS;
    }
    let error = (ran == 0).then(|| failures.join("; "));
    match error {
        None => {
            if json {
                let commands = command_summary(&jar, &host, kind != "client" && !force_client);
                println!("{}", {
                    let mut report = execution_json(&kind, &entrypoints, calls, &host, &jar);
                    report["verdict"] = horizon_native_java::verdict::verdict(
                        ran,
                        failures.len(),
                        host.unknown_host_call_count(),
                    )
                    .into();
                    report["failed"] = failures.clone().into();
                    // The listeners the game can fire, by event name, and
                    // the registrations on events it never fires.
                    report["game_listeners"] =
                        game_listener_counts(&host, &jar, kind != "client" && !force_client);
                    // The command tree its registration callbacks build.
                    report["commands"] = commands;
                    // Client registrations are part of the census report even
                    // when an entrypoint has no callback that the game fires.
                    let (layers, layer_refusals) = host.client_hud_layers(&jar);
                    let found = host.game_listeners(&jar, false);
                    let mut client_events = std::collections::BTreeMap::<&str, usize>::new();
                    for listener in found
                        .listeners
                        .iter()
                        .filter(|listener| listener.event.is_client())
                    {
                        *client_events.entry(listener.event.name()).or_default() += 1;
                    }
                    let refused = host
                        .client_refused_registrations()
                        .iter()
                        .cloned()
                        .chain(layer_refusals)
                        .collect::<Vec<_>>();
                    report["client_keys"] = host.client_key_mappings().len().into();
                    report["hud_layers"] = layers.len().into();
                    report["listeners"] = serde_json::to_value(client_events).unwrap_or_default();
                    report["unfired"] = serde_json::to_value(found.unsupported).unwrap_or_default();
                    report["refused"] = refused.into();
                    // One in-world frame: fire every client listener and HUD layer once.
                    if !(kind != "client" && !force_client) {
                        report["frame"] = frame_census(&jar, &mut host.clone(), &layers);
                    }
                    // The jar's menu types as content menu declarations, for the bake: each
                    // built on a copy of the host, so building them changes nothing above.
                    let (menus, menu_refusals) = menu_declarations_json(&jar, &mut host.clone());
                    report["content"]["menus"] = menus;
                    report["content"]["menu_refusals"] = menu_refusals;
                    report
                });
            } else {
                println!(
                    "native {} entrypoint(s) ran ({} host calls)",
                    entrypoints.len(),
                    calls
                );
            }
            ExitCode::SUCCESS
        }
        Some(error) => {
            if json {
                // What the entrypoints counted before they stopped: the calls
                // a refused jar leaned on are exactly what explains it.
                println!(
                    "{}",
                    serde_json::json!({
                        "status": "error",
                        "stage": "execute",
                        "registrations": horizon_native_java::verdict::registration_facts(&host),
                        "error": error.to_string(),
                        "unknown_host_call_count": host.unknown_host_call_count(),
                        "unknown_host_calls": host.unknown_host_calls(),
                        "parked_threads": parked_threads_json(&host),
                    })
                );
            } else {
                eprintln!("native execution stopped: {error}");
            }
            ExitCode::FAILURE
        }
    }
}

/// What the jar's command registration callbacks build, run on a copy of
/// the host as a dedicated server's command-tree build would: the root
/// commands, the argument nodes whose type the façade does not model, and the
/// first refusal of a callback.
fn command_summary(
    jar: &horizon_native_java::NativeJar,
    host: &horizon_native_java::StdHost,
    server: bool,
) -> serde_json::Value {
    use horizon_native_java::{
        brigadier::{ArgumentKind, NodeKind},
        events::{EventContext, EventFacade, EventFiring, GameEvent},
    };
    let mut host = host.clone();
    let listeners: Vec<_> = host
        .game_listeners(jar, server)
        .listeners
        .into_iter()
        .filter(|l| {
            l.event
                == if server {
                    GameEvent::RegisterCommands
                } else {
                    GameEvent::ClientRegisterCommands
                }
        })
        .collect();
    if listeners.is_empty() {
        return serde_json::Value::Null;
    }
    let mut refused = None;
    let event = if server {
        GameEvent::RegisterCommands
    } else {
        GameEvent::ClientRegisterCommands
    };
    for listener in &listeners {
        let mut firing = EventFiring::new(
            event,
            std::sync::Arc::new(EventFacade {
                dedicated: true,
                ..EventFacade::default()
            }),
            EventContext::default(),
        );
        let budget = horizon_native_java::ExecutionBudget::deterministic(
            2_000_000,
            std::time::Duration::from_secs(300),
        );
        if let Err(error) = jar.run_game_listener(listener, &mut firing, &mut host, &budget) {
            refused.get_or_insert_with(|| error.to_string());
        }
    }
    let tree = host.command_tree();
    let roots: Vec<&str> = tree.roots().map(|(_, node)| node.kind.name()).collect();
    let unmodelled: Vec<String> = tree
        .nodes
        .iter()
        .filter_map(|node| match &node.kind {
            NodeKind::Argument {
                name,
                kind: ArgumentKind::Unmodelled(class),
            } => Some(format!("{name}: {class}")),
            _ => None,
        })
        .collect();
    // Up to three runnable lines, shortest first, through literals and the
    // argument kinds a console can type a value for.
    let mut samples = Vec::new();
    let mut queue = std::collections::VecDeque::new();
    if !tree.nodes.is_empty() {
        queue.push_back((0usize, String::new()));
    }
    while let Some((id, line)) = queue.pop_front() {
        if samples.len() >= 3 || line.len() > 200 {
            break;
        }
        for &child in &tree.nodes[id].children {
            let word = match &tree.nodes[child].kind {
                NodeKind::Literal(name) => name.clone(),
                NodeKind::Argument { kind, .. } => match kind {
                    ArgumentKind::Integer { min, max } => 1.clamp(*min, *max).to_string(),
                    ArgumentKind::Long { min, max } => 1.clamp(*min, *max).to_string(),
                    ArgumentKind::Bool => "true".into(),
                    ArgumentKind::Word | ArgumentKind::Quoted | ArgumentKind::Greedy => {
                        "test".into()
                    }
                    _ => continue,
                },
                NodeKind::Root => continue,
            };
            let next = if line.is_empty() {
                word
            } else {
                format!("{line} {word}")
            };
            if tree.nodes[child].command.is_some() && samples.len() < 3 {
                samples.push(next.clone());
            }
            queue.push_back((child, next));
        }
    }
    // The tree level of each root's `requires` lambda, or why it refused.
    let mut levels = serde_json::Map::new();
    for (_, node) in tree.roots() {
        if let Some(requirement @ horizon_native_java::brigadier::Requirement::Predicate(_)) =
            &node.requirement
        {
            let budget = horizon_native_java::ExecutionBudget::deterministic(
                2_000_000,
                std::time::Duration::from_secs(300),
            );
            let level = match jar.requirement_level(requirement, true, &mut host, &budget) {
                Ok(level) => serde_json::json!(level),
                Err(error) => serde_json::json!(error.to_string()),
            };
            levels.insert(node.kind.name().to_owned(), level);
        }
    }
    serde_json::json!({
        "listeners": listeners.len(),
        "roots": roots,
        "requirement_levels": levels,
        "samples": samples,
        "nodes": tree.nodes.len(),
        "executable": tree.nodes.iter().filter(|n| n.command.is_some()).count(),
        "unmodelled_arguments": unmodelled,
        "refused": refused,
    })
}

/// The probe's view of [`StdHost::game_listeners`]: per event name, how many
/// listeners the game would dispatch, plus `unsupported` registrations by source.
fn game_listener_counts(
    host: &horizon_native_java::StdHost,
    jar: &horizon_native_java::NativeJar,
    server: bool,
) -> serde_json::Value {
    let found = host.game_listeners(jar, server);
    let mut events = std::collections::BTreeMap::<&str, usize>::new();
    for listener in &found.listeners {
        *events.entry(listener.event.name()).or_default() += 1;
    }
    serde_json::json!({
        "events": events,
        "unsupported": found.unsupported,
    })
}

/// Run each client callback once in a canonical in-world frame for the census.
fn frame_census(
    jar: &horizon_native_java::NativeJar,
    host: &mut StdHost,
    layers: &[horizon_native_java::client_surface::HudLayer],
) -> serde_json::Value {
    use horizon_native_java::client_surface::{
        ClientLevel, ClientPlayer, ClientSnapshot, TextMetrics,
    };
    use horizon_native_java::events::{EventContext, EventFacade, EventFiring, GameEvent};
    use std::sync::Arc;
    let snapshot = Arc::new(ClientSnapshot {
        player: Some(ClientPlayer {
            name: "Alex".into(),
            pos: [0.5, 64.0, 0.5],
            health: 20.0,
            max_health: 20.0,
            // These stateful values are not in the census frame snapshot.
            // The façade must count reads rather than invent answers.
            using_item: None,
            sleeping: None,
            ..ClientPlayer::default()
        }),
        level: Some(ClientLevel::default()),
        single_player: true,
        gui_size: [427, 240],
        window_size: [854, 480],
        // The game fills these when it has a live frame; census has no such
        // values, so every corresponding read remains explicitly counted.
        gui_scale: None,
        options: Default::default(),
        hit_result: None,
        fps: 60,
        render_distance: 12,
        metrics: Arc::new(TextMetrics {
            advances: vec![6.0; 128],
            translations: Default::default(),
            answers: Default::default(),
        }),
        ..ClientSnapshot::default()
    });
    let budget = horizon_native_java::ExecutionBudget::UNBOUNDED;
    let keys = vec![Default::default(); host.client_key_mappings().len()];
    let mut out = Vec::new();
    let listeners: Vec<_> = host
        .game_listeners(jar, false)
        .listeners
        .into_iter()
        .filter(|l| {
            l.event.name().starts_with("client_")
                && !matches!(
                    l.event,
                    GameEvent::ClientRegisterKeyMappings
                        | GameEvent::ClientRegisterGuiLayers
                        | GameEvent::ClientRegisterCommands
                )
        })
        .collect();
    for listener in &listeners {
        host.begin_client_frame(snapshot.clone(), &keys);
        let mut firing = EventFiring::new(
            listener.event,
            Arc::new(EventFacade::default()),
            EventContext::default(),
        );
        let result = jar.run_game_listener(listener, &mut firing, host, &budget);
        let draws = host.end_client_frame().draws.len();
        out.push(serde_json::json!({"what": listener.event.name(), "ok": result.is_ok(),
            "error": result.err().map(|e| e.to_string().chars().take(300).collect::<String>()), "draws": draws}));
    }
    for layer in layers {
        host.begin_client_frame(snapshot.clone(), &keys);
        let result = jar.run_hud_layer(layer, host, &budget);
        let draws = host.end_client_frame().draws.len();
        out.push(serde_json::json!({"what": "hud_layer", "ok": result.is_ok(),
            "error": result.err().map(|e| e.to_string().chars().take(300).collect::<String>()), "draws": draws}));
    }
    out.into()
}

/// The threads the jar started whose bodies never ran (`Thread.start` is a
/// counted unknown call): what each would have run, and its name if the jar
/// gave one.
fn parked_threads_json(host: &StdHost) -> serde_json::Value {
    host.parked_threads()
        .iter()
        .map(|thread| serde_json::json!({ "name": thread.name, "runnable": thread.runnable }))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::{
        ClassFile, Cli, MethodRef, MixinInjectionPlan, Path, PathBuf, WeaveReport, read_jar,
        weave_jar, write_woven_jar,
    };
    use std::io::{Read, Write};

    fn parse(args: &[&str]) -> Option<Cli> {
        Cli::parse(args.iter().map(|arg| (*arg).to_owned()))
    }

    #[test]
    fn parity_facts_are_opt_in() {
        let legacy = parse(&["--json", "mod.jar"]).unwrap();
        let parity = parse(&["mod.jar", "--parity-facts"]).unwrap();
        assert!(legacy.json && !legacy.parity_facts);
        assert!(parity.json && parity.parity_facts);
    }

    #[test]
    fn json_flag_is_position_independent() {
        let expected = Cli {
            json: true,
            parity_facts: false,
            mixin_plans: false,
            weave: None,
            links: Vec::new(),
            game_version: None,
            game_block_classes: None,
            client_role: false,
            path: "mod.jar".into(),
            kind: Some("client".into()),
            class: Some("demo.Main".into()),
        };
        assert_eq!(
            parse(&["--json", "mod.jar", "client", "demo.Main"]),
            Some(expected.clone())
        );
        assert_eq!(
            parse(&["mod.jar", "--json", "client", "demo.Main"]),
            Some(expected)
        );
        assert_eq!(
            parse(&["--client-role", "mod.jar", "main"]),
            Some(Cli {
                json: false,
                parity_facts: false,
                mixin_plans: false,
                weave: None,
                links: Vec::new(),
                game_version: None,
                game_block_classes: None,
                client_role: true,
                path: "mod.jar".into(),
                kind: Some("main".into()),
                class: None,
            })
        );
    }

    #[test]
    fn mixin_plan_flag_is_position_independent() {
        let expected = Cli {
            json: false,
            parity_facts: false,
            mixin_plans: true,
            weave: None,
            links: Vec::new(),
            game_version: None,
            game_block_classes: None,
            client_role: false,
            path: "mod.jar".into(),
            kind: None,
            class: None,
        };
        assert_eq!(parse(&["--mixin-plans", "mod.jar"]), Some(expected.clone()));
        assert_eq!(parse(&["mod.jar", "--mixin-plans"]), Some(expected));
    }

    #[test]
    fn weave_flag_takes_its_value_and_is_position_independent() {
        let expected = Cli {
            json: false,
            parity_facts: false,
            mixin_plans: false,
            weave: Some("out.jar".into()),
            links: Vec::new(),
            game_version: None,
            game_block_classes: None,
            client_role: false,
            path: "mod.jar".into(),
            kind: None,
            class: None,
        };
        assert_eq!(
            parse(&["--weave", "out.jar", "mod.jar"]),
            Some(expected.clone())
        );
        assert_eq!(parse(&["mod.jar", "--weave", "out.jar"]), Some(expected));
        // A value is required: `--weave` alone cannot fall back to a positional.
        assert_eq!(parse(&["mod.jar", "--weave"]), None);
    }

    #[test]
    fn link_and_game_version_flags_take_their_values() {
        let expected = Cli {
            json: false,
            parity_facts: false,
            mixin_plans: false,
            weave: None,
            links: vec!["a.jar".into(), "b.jar".into()],
            game_version: Some("26.3".into()),
            game_block_classes: None,
            client_role: false,
            path: "mod.jar".into(),
            kind: Some("neoforge".into()),
            class: None,
        };
        assert_eq!(
            parse(&[
                "--link",
                "a.jar",
                "mod.jar",
                "neoforge",
                "--game-version",
                "26.3",
                "--link",
                "b.jar"
            ]),
            Some(expected.clone())
        );
        // Each value is required: a lone flag cannot fall back to a positional.
        assert_eq!(parse(&["mod.jar", "--link"]), None);
        assert_eq!(parse(&["mod.jar", "--game-version"]), None);
    }

    #[test]
    fn game_block_class_table_flag_takes_its_value() {
        let expected = Cli {
            json: false,
            parity_facts: false,
            mixin_plans: false,
            weave: None,
            links: Vec::new(),
            game_version: None,
            game_block_classes: Some("classes.json".into()),
            client_role: false,
            path: "mod.jar".into(),
            kind: Some("server".into()),
            class: None,
        };
        assert_eq!(
            parse(&["--game-block-classes", "classes.json", "mod.jar", "server"]),
            Some(expected)
        );
        assert_eq!(parse(&["mod.jar", "--game-block-classes"]), None);
    }

    #[test]
    fn bare_jar_is_a_valid_invocation() {
        assert_eq!(
            parse(&["mod.jar"]),
            Some(Cli {
                json: false,
                parity_facts: false,
                mixin_plans: false,
                weave: None,
                links: Vec::new(),
                game_version: None,
                game_block_classes: None,
                client_role: false,
                path: "mod.jar".into(),
                kind: None,
                class: None,
            })
        );
        assert_eq!(parse(&[]), None);
    }

    fn u2(out: &mut Vec<u8>, value: u16) {
        out.extend_from_slice(&value.to_be_bytes());
    }

    fn u4(out: &mut Vec<u8>, value: u32) {
        out.extend_from_slice(&value.to_be_bytes());
    }

    fn utf8(out: &mut Vec<u8>, value: &str) {
        out.push(1);
        u2(out, value.len() as u16);
        out.extend_from_slice(value.as_bytes());
    }

    /// A minimal class with one method `m`, the smallest shape the bounded
    /// weaver accepts: no branches, no exception table, no stack-map frames.
    /// Pool: 1 name, 2 Class 1, 3 `java/lang/Object`, 4 Class 3, 5 `m`,
    /// 6 descriptor, 7 `Code`.
    fn class_bytes(name: &str, access: u16, descriptor: &str, code: &[u8]) -> Vec<u8> {
        let mut out = Vec::new();
        u4(&mut out, 0xCAFE_BABE);
        u2(&mut out, 0);
        u2(&mut out, 52);
        u2(&mut out, 8);
        utf8(&mut out, name);
        out.extend_from_slice(&[7, 0, 1]);
        utf8(&mut out, "java/lang/Object");
        out.extend_from_slice(&[7, 0, 3]);
        utf8(&mut out, "m");
        utf8(&mut out, descriptor);
        utf8(&mut out, "Code");
        u2(&mut out, 0x0021); // access
        u2(&mut out, 2); // this
        u2(&mut out, 4); // super
        u2(&mut out, 0); // interfaces
        u2(&mut out, 0); // fields
        u2(&mut out, 1); // methods
        u2(&mut out, access);
        u2(&mut out, 5);
        u2(&mut out, 6);
        u2(&mut out, 1); // method attributes
        u2(&mut out, 7);
        let mut body = Vec::new();
        u2(&mut body, 1); // max_stack
        u2(&mut body, 1); // max_locals
        u4(&mut body, code.len() as u32);
        body.extend_from_slice(code);
        u2(&mut body, 0); // exception table
        u2(&mut body, 0); // Code attributes
        u4(&mut out, body.len() as u32);
        out.extend_from_slice(&body);
        u2(&mut out, 0); // class attributes
        out
    }

    fn scratch(name: &str) -> PathBuf {
        let root = std::env::temp_dir().join(format!(
            "horizon-native-java-weave-{}-{name}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        root
    }

    fn write_zip(path: &Path, entries: &[(&str, &[u8])]) {
        let mut zip = zip::ZipWriter::new(std::fs::File::create(path).unwrap());
        let options = zip::write::SimpleFileOptions::default();
        for (name, data) in entries {
            zip.start_file(*name, options).unwrap();
            zip.write_all(data).unwrap();
        }
        zip.finish().unwrap();
    }

    fn read_entry(archive: &mut zip::ZipArchive<std::fs::File>, name: &str) -> Vec<u8> {
        let mut entry = archive.by_name(name).unwrap();
        let mut data = Vec::new();
        entry.read_to_end(&mut data).unwrap();
        data
    }

    #[test]
    fn weave_copies_resources_and_plan_free_classes_byte_identically() {
        let root = scratch("plain");
        let input = root.join("in.jar");
        let output = root.join("out.jar");
        let class = class_bytes("demo/Plain", 0x0008, "()V", &[0xb1]);
        let resource = b"# demo resource\n".to_vec();
        write_zip(
            &input,
            &[("demo/Plain.class", &class), ("assets/demo.txt", &resource)],
        );

        let report = weave_jar(&input, &output).expect("plan-free jar weaves");
        assert_eq!(
            report,
            WeaveReport {
                woven_classes: 0,
                untouched_classes: 1,
                woven_plans: 0,
                skipped_plans: 0,
                added_classes: 0,
                out: output.display().to_string(),
            }
        );
        assert_eq!(report.json()["status"], "error");
        let mut archive = zip::ZipArchive::new(std::fs::File::open(&output).unwrap()).unwrap();
        assert_eq!(read_entry(&mut archive, "assets/demo.txt"), resource);
        assert_eq!(read_entry(&mut archive, "demo/Plain.class"), class);
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn weave_reports_a_rejected_plan_without_failing_the_jar() {
        let root = scratch("plans");
        let input = root.join("in.jar");
        let output = root.join("out.jar");
        let target_bytes = class_bytes("demo/T", 0x0008, "(I)V", &[0xb1]);
        let resource = b"{\"id\":\"demo\"}".to_vec();
        write_zip(
            &input,
            &[
                ("demo/T.class", &target_bytes),
                ("fabric.mod.json", &resource),
            ],
        );

        let (entries, classes) = read_jar(&input).unwrap();
        let target = MethodRef {
            owner: "demo/T".into(),
            name: "m".into(),
            descriptor: "(I)V".into(),
        };
        let callback = |name: &str| MethodRef {
            owner: "demo/Cb".into(),
            name: name.into(),
            descriptor: "(I)V".into(),
        };
        // HEAD applies; INVOKE needs the interpreter path, so the weaver must
        // report it as skipped instead of abandoning the whole class.
        let plans = [
            MixinInjectionPlan::inject_at_head(target.clone(), callback("before")),
            MixinInjectionPlan::inject_at_invoke(
                target,
                callback("invoke"),
                MethodRef {
                    owner: "java/lang/System".into(),
                    name: "gc".into(),
                    descriptor: "()V".into(),
                },
            ),
        ];

        let report = write_woven_jar(&output, &entries, &classes, &plans)
            .expect("a rejected plan still writes the jar");
        assert_eq!(report.woven_classes, 1);
        assert_eq!(report.untouched_classes, 0);
        assert_eq!(report.woven_plans, 1);
        assert_eq!(report.skipped_plans, 1);
        assert_eq!(report.status(), "ok");
        let mut archive = zip::ZipArchive::new(std::fs::File::open(&output).unwrap()).unwrap();
        assert_eq!(read_entry(&mut archive, "fabric.mod.json"), resource);
        let woven = read_entry(&mut archive, "demo/T.class");
        assert_ne!(woven, target_bytes, "the HEAD plan must rewrite the class");
        ClassFile::parse(&woven).expect("the woven class still parses");
        let _ = std::fs::remove_dir_all(root);
    }

    /// Executed rather than read back: `demo/Cb` is not in the jar, so each
    /// inserted call crosses the host boundary, which records the order the
    /// woven bytecode really runs them in.
    #[test]
    fn weave_runs_each_anchors_callbacks_in_the_order_given() {
        use horizon_native_java::NativeJar;

        let root = scratch("order");
        let input = root.join("in.jar");
        let output = root.join("out.jar");
        let target_bytes = class_bytes("demo/T", 0x0009, "()V", &[0xb1]);
        write_zip(&input, &[("demo/T.class", &target_bytes)]);

        let (entries, classes) = read_jar(&input).unwrap();
        let target = MethodRef {
            owner: "demo/T".into(),
            name: "m".into(),
            descriptor: "()V".into(),
        };
        let callback = |name: &str| MethodRef {
            owner: "demo/Cb".into(),
            name: name.into(),
            descriptor: "()V".into(),
        };
        // Neither anchor's names are alphabetical, and the anchors are mixed, so
        // reversing or sorting the whole list cannot pass by accident.
        let plans = [
            MixinInjectionPlan::inject_at_head(target.clone(), callback("zulu")),
            MixinInjectionPlan::inject_at_return(target.clone(), callback("yankee")),
            MixinInjectionPlan::inject_at_head(target.clone(), callback("alpha")),
            MixinInjectionPlan::inject_at_return(target, callback("bravo")),
        ];
        let report = write_woven_jar(&output, &entries, &classes, &plans).unwrap();
        assert_eq!(report.woven_plans, 4);
        assert_eq!(report.skipped_plans, 0);

        let jar = NativeJar::from_path(&output).unwrap();
        let mut host = horizon_native_java::StdHost::new();
        jar.execute("demo.T", Some("m"), "main", &mut host).unwrap();
        let ran = host
            .invocations()
            .iter()
            .filter(|invocation| invocation.method.owner == "demo/Cb")
            .map(|invocation| invocation.method.name.as_str())
            .collect::<Vec<_>>();
        assert_eq!(ran, ["zulu", "alpha", "yankee", "bravo"]);
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn mixin_plan_report_carries_configs_and_errors() {
        use super::mixin_plans_json;
        use horizon_native_java::NativeJar;
        use std::io::Write;

        let root = std::env::temp_dir().join(format!(
            "horizon-native-java-plan-report-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        let path = root.join("report.jar");
        let mut zip = zip::ZipWriter::new(std::fs::File::create(&path).unwrap());
        let options = zip::write::SimpleFileOptions::default();
        zip.start_file("fabric.mod.json", options).unwrap();
        zip.write_all(br#"{"schemaVersion":1,"id":"report","mixins":["demo.mixins.json","broken.mixins.json"]}"#)
            .unwrap();
        zip.start_file("demo.mixins.json", options).unwrap();
        zip.write_all(
            br#"{"package":"demo.mixin","mixins":["DemoMixin"],"required":false,"priority":1500}"#,
        )
        .unwrap();
        zip.start_file("broken.mixins.json", options).unwrap();
        zip.write_all(br#"[]"#).unwrap();
        zip.finish().unwrap();

        let jar = NativeJar::from_path(&path).unwrap();
        let report = mixin_plans_json(&jar);
        assert_eq!(report["status"], "ok");
        assert!(report["plans"].as_array().unwrap().is_empty());
        assert!(report["overwrite_plans"].as_array().unwrap().is_empty());
        assert!(
            report["unresolved_overwrite_plans"]
                .as_array()
                .unwrap()
                .is_empty()
        );
        let configs = report["configs"].as_array().unwrap();
        assert_eq!(configs.len(), 1, "unexpected configs: {configs:#?}");
        assert_eq!(configs[0]["path"], "demo.mixins.json");
        assert_eq!(configs[0]["package"], "demo.mixin");
        assert_eq!(
            configs[0]["mixins"],
            serde_json::json!(["demo.mixin.DemoMixin"])
        );
        assert_eq!(configs[0]["required"], false);
        assert_eq!(configs[0]["priority"], 1500);
        assert_eq!(configs[0]["mixin_priority"], serde_json::Value::Null);
        assert_eq!(
            report["class_annotation_warnings"],
            serde_json::json!([]),
            "a clean jar has no class-parse warnings"
        );
        assert_eq!(report["class_annotation_warnings_total"], 0);
        let errors = report["config_errors"].as_array().unwrap();
        assert_eq!(errors.len(), 1, "unexpected errors: {errors:#?}");
        assert_eq!(errors[0][0], "broken.mixins.json");
        assert!(
            errors[0][1].as_str().unwrap().contains("JSON object"),
            "reason names the shape: {}",
            errors[0][1]
        );
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn execution_report_carries_unknown_host_call_counts() {
        use super::execution_json;
        use horizon_native_java::{Entrypoint, Host, NativeJar, StdHost};

        let root = scratch("unknown_host_report");
        let jar_path = root.join("report.jar");
        write_zip(
            &jar_path,
            &[(
                "fabric.mod.json",
                br#"{"schemaVersion":1,"id":"demo","entrypoints":{"main":["demo.Entry"]}}"#,
            )],
        );

        let jar = NativeJar::from_path(&jar_path).unwrap();
        let mut host = StdHost::new();
        let unknown = MethodRef {
            owner: "demo/Unmodelled".into(),
            name: "test".into(),
            descriptor: "()V".into(),
        };
        let _ = host.invoke(&unknown, &[]);

        let entrypoints = vec![Entrypoint {
            class: "demo.Entry".into(),
            method: None,
            adapter: None,
        }];
        let report = execution_json("main", &entrypoints, 1, &host, &jar);
        assert_eq!(report["status"], "ok");
        assert_eq!(report["host_calls"], 1);
        assert_eq!(report["unknown_host_call_count"], 1);
        assert_eq!(
            report["unknown_host_calls"],
            serde_json::json!([["demo/Unmodelled#test()V", 1]])
        );
        let _ = std::fs::remove_dir_all(root);
    }
}
