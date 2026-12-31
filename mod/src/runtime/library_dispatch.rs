//! Dispatch and JDK shapes the config and serialization libraries a mod
//! bundles reach, kept beside the interpreter instead of inside its 40k-line
//! root.
//!
//! Each answer is what the JVM does for the same call; none of them is keyed
//! by a mod's name.

use super::*;
use crate::runtime::host_jdk::{self, JAVA_BASE_MODULE, UNNAMED_MODULE};

impl<H: Host> Runtime<'_, H> {
    /// The library and JDK calls this module answers, or `None` to leave the
    /// call to the rest of the dispatch chain.
    pub(super) fn invoke_library_model(
        &mut self,
        r: &MethodRef,
        receiver: Option<&Value>,
        args: &[Value],
        class: &str,
        method: &str,
    ) -> Result<Option<Value>, NativeError> {
        // Gate default filesystem operations before the attribute, copy,
        // move and writer models, including calls through method references.
        let file_arg = r.descriptor.starts_with("(Ljava/io/File;");
        let filename = file_arg || r.descriptor.starts_with("(Ljava/lang/String;");
        // These overloads open a file, unlike PrintStream(OutputStream)
        // and Formatter(Appendable). They have no sandbox implementation.
        if r.name == "<init>"
            && filename
            && matches!(
                r.owner.as_str(),
                "java/io/RandomAccessFile" | "java/io/PrintStream" | "java/util/Formatter"
            )
        {
            return self.host.unknown_operand_call(r).map(Some);
        }
        if !self.host.sandbox_paths()
            && match r.owner.as_str() {
                "java/nio/file/Files" => true,
                "java/io/File" => matches!(
                    r.name.as_str(),
                    "exists"
                        | "isFile"
                        | "isDirectory"
                        | "length"
                        | "createNewFile"
                        | "delete"
                        | "mkdir"
                        | "mkdirs"
                ),
                "java/io/FileInputStream"
                | "java/io/FileOutputStream"
                | "java/io/FileReader"
                | "java/io/FileWriter" => r.name == "<init>",
                "java/io/PrintWriter" => r.name == "<init>" && filename,
                "java/util/Scanner" => {
                    r.name == "<init>"
                        && (file_arg || r.descriptor.starts_with("(Ljava/nio/file/Path;"))
                }
                _ => false,
            }
        {
            return self.host.unknown_operand_call(r).map(Some);
        }
        // A zip entry and a default-filesystem path can have identical
        // text. Never let the latter's operations consume the former.
        if r.owner == "java/nio/file/Files" && args.iter().any(host_path::is_zip_entry) {
            return match r.name.as_str() {
                "exists" | "isRegularFile" => Ok(Some(Value::Int(1))),
                "notExists" | "isDirectory" => Ok(Some(Value::Int(0))),
                _ => self.host.unknown_operand_call(r).map(Some),
            };
        }
        if r.owner == "java/nio/file/Path"
            && (receiver.is_some_and(host_path::is_zip_entry)
                || args.iter().any(host_path::is_zip_entry))
        {
            return match r.name.as_str() {
                "isAbsolute" => Ok(Some(Value::Int(1))),
                _ => self.host.unknown_operand_call(r).map(Some),
            };
        }
        // `Class.forName` / `ClassLoader.loadClass` of a class real Fabric refuses to load,
        // from a method reference or handle as from a direct call (`mixin_class_loading.rs`).
        if let Some(counted) = self.count_refused_reflective_load(r, receiver, args)? {
            return Ok(Some(counted));
        }
        if let Some(counted) = self.count_refused_reflective_member_load(r, receiver, args)? {
            return Ok(Some(counted));
        }
        // Also a method reference to a fastutil map's method (`map::put`), which reaches the
        // model without the call instruction's dispatch (`iteration_guard.rs`).
        self.note_fastutil_map_call(r, receiver, args);
        if let Some(receiver) = receiver
            && let Some(result) = crate::runtime::commons_fraction::instance_call(r, receiver, args)
        {
            return result.map(Some);
        }
        if let Some(result) = self.invoke_enum_collections(r, receiver, args)? {
            return Ok(Some(result));
        }
        if let Some(receiver) = receiver
            && let Some(value) = crate::runtime::kotlin_stdlib::instance(self, r, receiver, args)
        {
            return value.map(Some);
        }
        if receiver.is_none()
            && let Some(value) = crate::runtime::kotlin_stdlib::invoke(self, r, args)
        {
            return value.map(Some);
        }
        if let Some(value) = string_constructors::value_of(self, r, args)? {
            return Ok(Some(value));
        }
        // Loggers named after a class (`jdk_model.rs`).
        if let Some(value) = self.invoke_logger_factory(r, args)? {
            return Ok(Some(value));
        }
        // `Files.readAttributes`/`isDirectory` (`file_attributes.rs`), also
        // as a method reference (`filter(Files::isDirectory)`).
        if let Some(value) = self.invoke_file_attributes(r, receiver, args)? {
            return Ok(Some(value));
        }
        // Watch services over the file model (`watch_service.rs`), also as a
        // method reference (`service::poll`).
        if let Some(value) = self.invoke_watch_service(r, receiver, args)? {
            return Ok(Some(value));
        }
        // `ServiceLoader` through a method reference (`Provider::get`).
        if let Some(value) = self.invoke_service_loader(r, receiver, args)? {
            return Ok(Some(value));
        }
        // NightConfig's read-with-default (`night_config.rs`).
        if let Some(value) = night_config::invoke(r, args) {
            return Ok(Some(value));
        }
        // Netty caches launch-dependent OS predicates.
        if r.owner == "io/netty/util/internal/PlatformDependent"
            && r.descriptor == "()Z"
            && matches!(r.name.as_str(), "isLinux" | "isOsx" | "isWindows")
        {
            return self.host.unknown_operand_call(r).map(Some);
        }
        // Commons IO text files behind the host's virtual file table.
        if let Some(value) = self.invoke_commons_io(r, args)? {
            return Ok(Some(value));
        }
        // A config library's defaults (`client_config.rs`).
        if let Some(value) = self.invoke_config_library(r, receiver, args)? {
            return Ok(Some(value));
        }
        // Runtime-built method handles (`method_handles.rs`) before the
        // proxy module's lookups, which refuse every JDK member.
        if let Some(value) = self.invoke_method_handle_model(r, receiver, args)? {
            return Ok(Some(value));
        }
        if let Some(value) = self.invoke_reflect_proxy(r, receiver, args, class)? {
            return Ok(Some(value));
        }
        if let Some(value) = self.invoke_array_class(r, receiver)? {
            return Ok(Some(value));
        }
        // Gson's `TypeToken` and its canonical types (`gson_type_token.rs`).
        if let Some(value) = self.invoke_gson_types(r, receiver, args)? {
            return Ok(Some(value));
        }
        if let Some(value) = self.invoke_guava(r, receiver, args)? {
            return Ok(Some(value));
        }
        if let Some(value) = self.invoke_filter_stream(r, receiver, args, class, method)? {
            return Ok(Some(value));
        }
        if let Some(value) = self.invoke_byte_streams(r, receiver, args)? {
            return Ok(Some(value));
        }
        if let Some(value) = self.invoke_reflect_generic(r, receiver)? {
            return Ok(Some(value));
        }
        if let Some(value) = self.invoke_varargs_path(r, args)? {
            return Ok(Some(value));
        }
        if let Some(value) = self.invoke_stack_trace(r, receiver) {
            return Ok(Some(value));
        }
        if let Some(value) = self.invoke_array_views(r, receiver, args)? {
            return Ok(Some(value));
        }
        if let Some(value) = self.invoke_module(r, receiver, args)? {
            return Ok(Some(value));
        }
        if let Some(value) = unboxed_to_string(r, receiver) {
            return Ok(Some(value));
        }
        if let Some(value) = self.invoke_class_is_instance(r, receiver, args)? {
            return Ok(Some(value));
        }
        if let Some(value) = self.invoke_fastutil_live_iterator(r, receiver)? {
            return Ok(Some(value));
        }
        if let Some(value) = self.invoke_fastutil_entry_iterator(r, receiver, args)? {
            return Ok(Some(value));
        }
        if let Some(value) = self.invoke_fastutil_primitive(r, receiver, args)? {
            return Ok(Some(value));
        }
        if let Some(value) = self.invoke_simple_entry(r, receiver, args)? {
            return Ok(Some(value));
        }
        if let Some(value) = self.invoke_mapped_registry(r, receiver, args) {
            return Ok(Some(value));
        }
        if let Some(value) = self.invoke_creative_tab_and_items(r, receiver, args, class, method)? {
            return Ok(Some(value));
        }
        // Gson's JSON tree, for a method reference and `String.valueOf`.
        if let Some(value) = self.invoke_gson_tree(r, receiver, args)? {
            return Ok(Some(value));
        }
        Ok(None)
    }

    /// Fabric creative-tab output collection, `ItemStack` constructors/`toString`/`isItemEnabled`,
    /// `Item.Properties.requiredFeatures(FeatureFlag...)`, and `FeatureFlagSet.of(flag, flags...)`
    /// where the interpreter owns array elements and jar overrides (`asItem`, `isEnabled`,
    /// `toString`).
    fn invoke_creative_tab_and_items(
        &mut self,
        r: &MethodRef,
        receiver: Option<&Value>,
        args: &[Value],
        class: &str,
        method: &str,
    ) -> Result<Option<Value>, NativeError> {
        // `FeatureFlagSet.of(FeatureFlag, FeatureFlag...)` (`server-26.3.jar` offsets 0..40).
        if receiver.is_none()
            && r.owner == "net/minecraft/world/flag/FeatureFlagSet"
            && r.name == "of"
            && r.descriptor
                == "(Lnet/minecraft/world/flag/FeatureFlag;[Lnet/minecraft/world/flag/FeatureFlag;)Lnet/minecraft/world/flag/FeatureFlagSet;"
            && let [first, rest] = args
        {
            // Offset 1: `flags.length` throws NPE before `flag` is read.
            if matches!(rest, Value::Ref(None)) {
                return Err(NativeError::UncaughtException {
                    class: "java/lang/NullPointerException".into(),
                    message: Some("Cannot read the array length because \"flags\" is null".into()),
                    frame: None,
                });
            }
            let Ok(elements) = self.array(rest).map(std::borrow::Cow::into_owned) else {
                return self.host.unknown_operand_call(r).map(Some);
            };
            // Offset 2: `ifne 12`; empty `flags` reads `flag.mask` (offset 6),
            // non-empty `flags` reads `flag.universe` first (offset 13).
            if matches!(first, Value::Ref(None)) {
                let field = if elements.is_empty() {
                    "mask"
                } else {
                    "universe"
                };
                return Err(NativeError::UncaughtException {
                    class: "java/lang/NullPointerException".into(),
                    message: Some(format!(
                        "Cannot read field \"{field}\" because \"flag\" is null"
                    )),
                    frame: None,
                });
            }
            let Some(mut mask) = crate::runtime::host_creative_tab::feature_flag_mask(first) else {
                return self.host.unknown_operand_call(r).map(Some);
            };
            for element in elements {
                // `computeMask` offset 33: reads `f.universe` (slot 5 named `f`).
                if matches!(element, Value::Ref(None)) {
                    return Err(NativeError::UncaughtException {
                        class: "java/lang/NullPointerException".into(),
                        message: Some(
                            "Cannot read field \"universe\" because \"f\" is null".into(),
                        ),
                        frame: None,
                    });
                }
                let Some(bit) = crate::runtime::host_creative_tab::feature_flag_mask(&element) else {
                    return self.host.unknown_operand_call(r).map(Some);
                };
                mask |= bit;
            }
            return match self.host.new_feature_flag_set(mask) {
                Some(set) => Ok(Some(set)),
                None => self.host.unknown_operand_call(r).map(Some),
            };
        }
        // `Item$Properties.requiredFeatures(FeatureFlag...)` (`server-26.3.jar` offsets 0..12).
        if let Some(receiver) = receiver
            && r.owner == "net/minecraft/world/item/Item$Properties"
            && r.name == "requiredFeatures"
            && r.descriptor
                == "([Lnet/minecraft/world/flag/FeatureFlag;)Lnet/minecraft/world/item/Item$Properties;"
            && let [array_val] = args
        {
            if matches!(array_val, Value::Ref(None)) {
                return Err(NativeError::UncaughtException {
                    class: "java/lang/NullPointerException".into(),
                    message: Some("Cannot read the array length because \"flags\" is null".into()),
                    frame: None,
                });
            }
            let mask = match self.array(array_val).map(std::borrow::Cow::into_owned) {
                Ok(elements) => {
                    let mut bits = 0u64;
                    let mut all_known = true;
                    for element in elements {
                        if matches!(element, Value::Ref(None)) {
                            return Err(NativeError::UncaughtException {
                                class: "java/lang/NullPointerException".into(),
                                message: Some(
                                    "Cannot read field \"universe\" because \"flag\" is null"
                                        .into(),
                                ),
                                frame: None,
                            });
                        }
                        match crate::runtime::host_creative_tab::feature_flag_mask(&element) {
                            Some(bit) => bits |= bit,
                            None => all_known = false,
                        }
                    }
                    all_known.then_some(bits)
                }
                Err(_) => None,
            };
            self.host
                .set_item_properties_required_features(receiver, mask);
            return Ok(Some(receiver.clone()));
        }
        // `ItemStack.<init>(ItemLike)` / `<init>(ItemLike, int)` (`server-26.3.jar` offsets 0..14)
        // outside client frames (client frames keep their own `client_surface.rs` stack table).
        if !self.host.in_client_frame()
            && let Some(receiver) = receiver
            && r.owner == "net/minecraft/world/item/ItemStack"
            && r.name == "<init>"
            && matches!(
                receiver,
                Value::Host(handle) if handle.kind() == crate::runtime::host_ref::HostKind::ItemStack
            )
        {
            let count = match (r.descriptor.as_str(), args) {
                ("(Lnet/minecraft/world/level/ItemLike;)V", [_]) => Some(1),
                ("(Lnet/minecraft/world/level/ItemLike;I)V", [_, Value::Int(count)]) => {
                    Some(*count)
                }
                _ => None,
            };
            if let Some(count) = count {
                let Some(item) = self.resolve_item_like_value(&args[0])? else {
                    return self.host.unknown_operand_call(r).map(Some);
                };
                if self.host.record_jar_item_stack(receiver, item, count) {
                    return Ok(Some(Value::Void));
                }
                return self.host.unknown_operand_call(r).map(Some);
            }
        }
        // `ItemStack.toString()` (`server-26.3.jar` offsets 0..16) on jar-allocated `ItemStack`
        // outside client frames, honouring jar `Item.toString()` overrides.
        if !self.host.in_client_frame()
            && let Some(receiver) = receiver
            && r.owner == "net/minecraft/world/item/ItemStack"
            && r.name == "toString"
            && r.descriptor == "()Ljava/lang/String;"
            && args.is_empty()
            && self.host.read_item_stack(receiver).is_some()
        {
            return match self.item_stack_to_string_opt(receiver, class, method)? {
                Some(text) => Ok(Some(Value::Ref(Some(text)))),
                None => self.host.unknown_operand_call(r).map(Some),
            };
        }
        // `ItemStack.isItemEnabled(FeatureFlagSet)` (`server-26.3.jar` offsets 0..23):
        // offsets 0..4 short-circuit to `true` when `this.isEmpty()` before touching `flags`;
        // offsets 7..23 delegate to `this.getItem().isEnabled(flags)`.
        if !self.host.in_client_frame()
            && let Some(receiver) = receiver
            && r.owner == "net/minecraft/world/item/ItemStack"
            && r.name == "isItemEnabled"
            && r.descriptor == "(Lnet/minecraft/world/flag/FeatureFlagSet;)Z"
            && let [flags] = args
            && let Some((item, _, is_empty)) = self.host.read_item_stack(receiver)
        {
            if is_empty {
                return Ok(Some(Value::Int(1)));
            }
            return match self.item_is_enabled_value(&item, flags)? {
                Some(enabled) => Ok(Some(Value::Int(i32::from(enabled)))),
                None => self.host.unknown_operand_call(r).map(Some),
            };
        }
        // `FabricCreativeModeTabOutput.accept(...)` and `prepend(...)`
        // (`fabric-creative-tab-api-v1` 5.0.21 offsets 0..171, `checkStack` 0..42, and
        // `CreativeModeTab$Output` defaults 0..17).
        if let Some(receiver) = receiver
            && matches!(r.name.as_str(), "accept" | "prepend")
            && let Some((enabled_features, _)) = self.host.creative_tab_output_context(receiver)
        {
            let is_prepend = r.name == "prepend";
            let (stack, visibility_arg) = match (r.descriptor.as_str(), args) {
                ("(Lnet/minecraft/world/item/ItemStack;)V", [stack]) => (stack.clone(), None),
                (
                    "(Lnet/minecraft/world/item/ItemStack;Lnet/minecraft/world/item/CreativeModeTab$TabVisibility;)V",
                    [stack, vis],
                ) => (stack.clone(), Some(vis)),
                ("(Lnet/minecraft/world/level/ItemLike;)V", [item_like]) => {
                    let Some(item) = self.resolve_item_like_value(item_like)? else {
                        return self.host.unknown_operand_call(r).map(Some);
                    };
                    let Some(stack) = self.host.make_host_item_stack(item, 1) else {
                        return self.host.unknown_operand_call(r).map(Some);
                    };
                    (stack, None)
                }
                (
                    "(Lnet/minecraft/world/level/ItemLike;Lnet/minecraft/world/item/CreativeModeTab$TabVisibility;)V",
                    [item_like, vis],
                ) => {
                    let Some(item) = self.resolve_item_like_value(item_like)? else {
                        return self.host.unknown_operand_call(r).map(Some);
                    };
                    let Some(stack) = self.host.make_host_item_stack(item, 1) else {
                        return self.host.unknown_operand_call(r).map(Some);
                    };
                    (stack, Some(vis))
                }
                _ => return Ok(None),
            };
            if matches!(stack, Value::Ref(None)) {
                return Err(NativeError::UncaughtException {
                    class: "java/lang/NullPointerException".into(),
                    message: Some(
                        "Cannot invoke \"net.minecraft.world.item.ItemStack.getItem()\" because \"stack\" is null"
                            .into(),
                    ),
                    frame: None,
                });
            }
            let Some((item, count, is_empty)) = self.host.read_item_stack(&stack) else {
                return self.host.unknown_operand_call(r).map(Some);
            };
            // Offsets 0..5: `if (!this.isEnabled(stack)) return;` (runs BEFORE `checkStack`).
            let Some(is_enabled) = self.item_is_enabled_mask(&item, enabled_features)? else {
                return self.host.unknown_operand_call(r).map(Some);
            };
            if !is_enabled {
                return Ok(Some(Value::Void));
            }
            // Offsets 8..9 → `checkStack` offsets 0..16.
            if is_empty {
                return Err(NativeError::UncaughtException {
                    class: "java/lang/IllegalArgumentException".into(),
                    message: Some("Cannot add empty stack".into()),
                    frame: None,
                });
            }
            // `checkStack` offsets 17..41.
            if count != 1 {
                let Some(item_text) = self.item_to_string_opt(&item, false, class, method)? else {
                    return self.host.unknown_operand_call(r).map(Some);
                };
                return Err(NativeError::UncaughtException {
                    class: "java/lang/IllegalArgumentException".into(),
                    message: Some(format!(
                        "Stack size must be exactly 1 for stack: {count} {item_text}"
                    )),
                    frame: None,
                });
            }
            // Offsets 12..98: `visibility.ordinal()` throws NPE on null, then appends/prepends.
            let visibility = match visibility_arg {
                None => crate::runtime::host_creative_tab::TabVisibility::ParentAndSearchTabs,
                Some(Value::Ref(None)) => {
                    return Err(NativeError::UncaughtException {
                        class: "java/lang/NullPointerException".into(),
                        message: Some(
                            "Cannot invoke \"net.minecraft.world.item.CreativeModeTab$TabVisibility.ordinal()\" because \"visibility\" is null"
                                .into(),
                        ),
                        frame: None,
                    });
                }
                Some(vis) => {
                    let Some(parsed) = crate::runtime::host_creative_tab::TabVisibility::from_value(vis)
                    else {
                        return self.host.unknown_operand_call(r).map(Some);
                    };
                    parsed
                }
            };
            let ok = if is_prepend {
                self.host.creative_tab_output_prepend_verified(
                    receiver,
                    stack,
                    visibility.ordinal(),
                )
            } else {
                self.host
                    .creative_tab_output_accept_verified(receiver, stack, visibility.ordinal())
            };
            if ok {
                return Ok(Some(Value::Void));
            }
            return self.host.unknown_operand_call(r).map(Some);
        }
        // `FabricCreativeModeTabOutput.insertBefore(...)` and `insertAfter(...)`
        // (`fabric-creative-tab-api-v1` 5.0.21 offsets 173..801). Predicate overloads remain
        // unmodelled (counted).
        if let Some(receiver) = receiver
            && matches!(r.name.as_str(), "insertBefore" | "insertAfter")
            && let Some((enabled_features, _)) = self.host.creative_tab_output_context(receiver)
        {
            let before = r.name == "insertBefore";
            enum RawItems {
                StackArray,
                ItemLikeArray,
                Collection,
            }
            let (anchor_arg, anchor_is_stack, raw_kind, items_arg, visibility_arg) = match (
                r.descriptor.as_str(),
                args,
            ) {
                (
                    "(Lnet/minecraft/world/level/ItemLike;[Lnet/minecraft/world/item/ItemStack;)V",
                    [a, items],
                ) => (a, false, RawItems::StackArray, items, None),
                (
                    "(Lnet/minecraft/world/item/ItemStack;[Lnet/minecraft/world/item/ItemStack;)V",
                    [a, items],
                ) => (a, true, RawItems::StackArray, items, None),
                (
                    "(Lnet/minecraft/world/level/ItemLike;[Lnet/minecraft/world/level/ItemLike;)V",
                    [a, items],
                ) => (a, false, RawItems::ItemLikeArray, items, None),
                (
                    "(Lnet/minecraft/world/item/ItemStack;[Lnet/minecraft/world/level/ItemLike;)V",
                    [a, items],
                ) => (a, true, RawItems::ItemLikeArray, items, None),
                ("(Lnet/minecraft/world/level/ItemLike;Ljava/util/Collection;)V", [a, items]) => {
                    (a, false, RawItems::Collection, items, None)
                }
                ("(Lnet/minecraft/world/item/ItemStack;Ljava/util/Collection;)V", [a, items]) => {
                    (a, true, RawItems::Collection, items, None)
                }
                (
                    "(Lnet/minecraft/world/level/ItemLike;Ljava/util/Collection;Lnet/minecraft/world/item/CreativeModeTab$TabVisibility;)V",
                    [a, items, vis],
                ) => (a, false, RawItems::Collection, items, Some(vis)),
                (
                    "(Lnet/minecraft/world/item/ItemStack;Ljava/util/Collection;Lnet/minecraft/world/item/CreativeModeTab$TabVisibility;)V",
                    [a, items, vis],
                ) => (a, true, RawItems::Collection, items, Some(vis)),
                _ => return Ok(None),
            };
            // Convert varargs or Collection<ItemStack> to `Vec<Value>` with Fabric's exact null checks.
            let raw_stacks: Vec<Value> = match raw_kind {
                RawItems::StackArray => {
                    if matches!(items_arg, Value::Ref(None)) {
                        return Err(NativeError::UncaughtException {
                            class: "java/lang/NullPointerException".into(),
                            message: None,
                            frame: None,
                        });
                    }
                    let Ok(elements) = self.array(items_arg).map(std::borrow::Cow::into_owned)
                    else {
                        return self.host.unknown_operand_call(r).map(Some);
                    };
                    elements
                }
                RawItems::ItemLikeArray => {
                    if matches!(items_arg, Value::Ref(None)) {
                        return Err(NativeError::UncaughtException {
                            class: "java/lang/NullPointerException".into(),
                            message: Some(
                                "Cannot read the array length because \"array\" is null".into(),
                            ),
                            frame: None,
                        });
                    }
                    let Ok(elements) = self.array(items_arg).map(std::borrow::Cow::into_owned)
                    else {
                        return self.host.unknown_operand_call(r).map(Some);
                    };
                    let mut stacks = Vec::with_capacity(elements.len());
                    for item_like in &elements {
                        let Some(item) = self.resolve_item_like_value(item_like)? else {
                            return self.host.unknown_operand_call(r).map(Some);
                        };
                        let Some(stack) = self.host.make_host_item_stack(item, 1) else {
                            return self.host.unknown_operand_call(r).map(Some);
                        };
                        stacks.push(stack);
                    }
                    stacks
                }
                RawItems::Collection => {
                    if matches!(items_arg, Value::Ref(None)) {
                        return Err(NativeError::UncaughtException {
                            class: "java/lang/NullPointerException".into(),
                            message: Some(
                                "Cannot invoke \"java.util.Collection.stream()\" because \"newStacks\" is null"
                                    .into(),
                            ),
                            frame: None,
                        });
                    }
                    let Ok(elements) = runtime_collection_values(&*self.host, items_arg) else {
                        return self.host.unknown_operand_call(r).map(Some);
                    };
                    elements
                }
            };
            // `getEnabledStacks`: filters out disabled stacks before visibility/checkStacks/anchor.
            let mut enabled: Vec<(Value, Value, i32, bool)> = Vec::with_capacity(raw_stacks.len());
            for stack in raw_stacks {
                if matches!(stack, Value::Ref(None)) {
                    return Err(NativeError::UncaughtException {
                        class: "java/lang/NullPointerException".into(),
                        message: Some(
                            "Cannot invoke \"net.minecraft.world.item.ItemStack.getItem()\" because \"stack\" is null"
                                .into(),
                        ),
                        frame: None,
                    });
                }
                let Some((item, count, is_empty)) = self.host.read_item_stack(&stack) else {
                    return self.host.unknown_operand_call(r).map(Some);
                };
                let Some(is_enabled) = self.item_is_enabled_mask(&item, enabled_features)? else {
                    return self.host.unknown_operand_call(r).map(Some);
                };
                if is_enabled {
                    enabled.push((stack, item, count, is_empty));
                }
            }
            if enabled.is_empty() {
                return Ok(Some(Value::Void));
            }
            // `visibility.ordinal()` runs before `checkStacks` and anchor lookup.
            let visibility = match visibility_arg {
                None => crate::runtime::host_creative_tab::TabVisibility::ParentAndSearchTabs,
                Some(Value::Ref(None)) => {
                    return Err(NativeError::UncaughtException {
                        class: "java/lang/NullPointerException".into(),
                        message: Some(
                            "Cannot invoke \"net.minecraft.world.item.CreativeModeTab$TabVisibility.ordinal()\" because \"visibility\" is null"
                                .into(),
                        ),
                        frame: None,
                    });
                }
                Some(vis) => {
                    let Some(parsed) = crate::runtime::host_creative_tab::TabVisibility::from_value(vis)
                    else {
                        return self.host.unknown_operand_call(r).map(Some);
                    };
                    parsed
                }
            };
            // `checkStacks(newStacks)` runs before `anchor.asItem()` / list scan.
            let mut stacks = Vec::with_capacity(enabled.len());
            for (stack, item, count, is_empty) in enabled {
                if is_empty {
                    return Err(NativeError::UncaughtException {
                        class: "java/lang/IllegalArgumentException".into(),
                        message: Some("Cannot add empty stack".into()),
                        frame: None,
                    });
                }
                if count != 1 {
                    let Some(item_text) = self.item_to_string_opt(&item, false, class, method)?
                    else {
                        return self.host.unknown_operand_call(r).map(Some);
                    };
                    return Err(NativeError::UncaughtException {
                        class: "java/lang/IllegalArgumentException".into(),
                        message: Some(format!(
                            "Stack size must be exactly 1 for stack: {count} {item_text}"
                        )),
                        frame: None,
                    });
                }
                stacks.push(stack);
            }
            let resolved_anchor = if anchor_is_stack {
                anchor_arg.clone()
            } else {
                if matches!(anchor_arg, Value::Ref(None)) {
                    return Err(NativeError::UncaughtException {
                        class: "java/lang/NullPointerException".into(),
                        message: Some(
                            "Cannot invoke \"net.minecraft.world.level.ItemLike.asItem()\" because \"anchor\" is null"
                                .into(),
                        ),
                        frame: None,
                    });
                }
                let Some(item) = self.resolve_item_like_value(anchor_arg)? else {
                    return self.host.unknown_operand_call(r).map(Some);
                };
                item
            };
            match self.host.creative_tab_output_insert_relative(
                receiver,
                &resolved_anchor,
                anchor_is_stack,
                stacks,
                visibility.ordinal(),
                before,
            )? {
                Some(true) => return Ok(Some(Value::Void)),
                Some(false) | None => return self.host.unknown_operand_call(r).map(Some),
            }
        }
        Ok(None)
    }

    /// Resolve `ItemLike.asItem()` (`ItemStack.<init>(ItemLike)` offsets 0..14), invoking a jar's
    /// own `asItem()` override when declared and otherwise asking the host.
    fn resolve_item_like_value(&mut self, item_like: &Value) -> Result<Option<Value>, NativeError> {
        if matches!(item_like, Value::Ref(None)) {
            return Err(NativeError::UncaughtException {
                class: "java/lang/NullPointerException".into(),
                message: Some(
                    "Cannot invoke \"net.minecraft.world.level.ItemLike.asItem()\" because \"item\" is null"
                        .into(),
                ),
                frame: None,
            });
        }
        if let Some(class) = crate::runtime::jar_object::object_class(item_like)
            && self.class(class).is_some()
            && let Some((owner, true)) =
                self.member_owner(class, "asItem", "()Lnet/minecraft/world/item/Item;")
        {
            let item = self.invoke(
                &owner,
                "asItem",
                "()Lnet/minecraft/world/item/Item;",
                Some(item_like.clone()),
                &[],
            )?;
            if matches!(item, Value::Ref(None)) {
                return Err(NativeError::UncaughtException {
                    class: "java/lang/NullPointerException".into(),
                    message: Some(
                        "Cannot invoke \"net.minecraft.world.item.Item.builtInRegistryHolder()\" because the return value of \"net.minecraft.world.level.ItemLike.asItem()\" is null"
                            .into(),
                    ),
                    frame: None,
                });
            }
            return Ok(Some(item));
        }
        Ok(self.host.resolve_host_item_like(item_like))
    }

    fn item_is_enabled_value(
        &mut self,
        item: &Value,
        flags: &Value,
    ) -> Result<Option<bool>, NativeError> {
        if let Some(class) = crate::runtime::jar_object::object_class(item)
            && self.class(class).is_some()
            && let Some((owner, true)) = self.member_owner(
                class,
                "isEnabled",
                "(Lnet/minecraft/world/flag/FeatureFlagSet;)Z",
            )
        {
            let result = self.invoke(
                &owner,
                "isEnabled",
                "(Lnet/minecraft/world/flag/FeatureFlagSet;)Z",
                Some(item.clone()),
                std::slice::from_ref(flags),
            )?;
            return Ok(match result {
                Value::Int(v) => Some(v != 0),
                _ => None,
            });
        }
        let Some(req) = self.host.item_required_features_mask(item) else {
            return Ok(None);
        };
        if req == 0 {
            return Ok(Some(true));
        }
        if matches!(flags, Value::Ref(None)) {
            return Err(NativeError::UncaughtException {
                class: "java/lang/NullPointerException".into(),
                message: Some("Cannot read field \"universe\" because \"set\" is null".into()),
                frame: None,
            });
        }
        let Some(enabled) = crate::runtime::host_creative_tab::feature_flag_set_mask(flags) else {
            return Ok(None);
        };
        Ok(Some((req & !enabled) == 0))
    }

    fn item_is_enabled_mask(
        &mut self,
        item: &Value,
        enabled_features: u64,
    ) -> Result<Option<bool>, NativeError> {
        if let Some(class) = crate::runtime::jar_object::object_class(item)
            && self.class(class).is_some()
            && let Some((owner, true)) = self.member_owner(
                class,
                "isEnabled",
                "(Lnet/minecraft/world/flag/FeatureFlagSet;)Z",
            )
        {
            let flags = if enabled_features == crate::runtime::host_creative_tab::FEATURE_VANILLA_SET {
                crate::runtime::host_creative_tab::vanilla_feature_flag_set()
            } else {
                let Some(set) = self.host.new_feature_flag_set(enabled_features) else {
                    return Ok(None);
                };
                set
            };
            let result = self.invoke(
                &owner,
                "isEnabled",
                "(Lnet/minecraft/world/flag/FeatureFlagSet;)Z",
                Some(item.clone()),
                &[flags],
            )?;
            return Ok(match result {
                Value::Int(v) => Some(v != 0),
                _ => None,
            });
        }
        Ok(self
            .host
            .item_required_features_mask(item)
            .map(|req| (req & !enabled_features) == 0))
    }

    fn item_to_string_opt(
        &mut self,
        item: &Value,
        is_empty: bool,
        _class: &str,
        _method: &str,
    ) -> Result<Option<String>, NativeError> {
        if is_empty {
            return Ok(Some("minecraft:air".to_owned()));
        }
        if let Some(item_class) = crate::runtime::jar_object::packaged_object_class(item)
            && self.class(item_class).is_some()
            && let Some((owner, true)) =
                self.member_owner(item_class, "toString", "()Ljava/lang/String;")
        {
            return match self.invoke(
                &owner,
                "toString",
                "()Ljava/lang/String;",
                Some(item.clone()),
                &[],
            )? {
                Value::Ref(Some(text)) => Ok(Some(text)),
                Value::Ref(None) => Ok(Some("null".to_owned())),
                _ => Ok(None),
            };
        }
        Ok(self.host.registered_item_id(item))
    }

    /// `ItemStack.toString()` (`server-26.3.jar` offsets 0..16) for a tracked stack, also called
    /// by `jar_text.rs::runtime_value_of` for `String.valueOf` / concat on `new ItemStack(...)`.
    pub(crate) fn item_stack_to_string_opt(
        &mut self,
        stack: &Value,
        class: &str,
        method: &str,
    ) -> Result<Option<String>, NativeError> {
        if self.host.in_client_frame() {
            return Ok(None);
        }
        let Some((item, count, is_empty)) = self.host.read_item_stack(stack) else {
            return Ok(None);
        };
        let Some(item_text) = self.item_to_string_opt(&item, is_empty, class, method)? else {
            return Ok(None);
        };
        Ok(Some(format!("{count} {item_text}")))
    }

    /// A registry a mod constructs itself (`new MappedRegistry<>(key, ...)`,
    /// `new DefaultedMappedRegistry<>(default, key, ...)`) keeps its key, so
    /// `FabricRegistryBuilder.from(registry)` names the same `registry/<id>`
    /// marker `createSimple(key)` would (moderner_beta's registry helper).
    fn invoke_mapped_registry(
        &mut self,
        r: &MethodRef,
        receiver: Option<&Value>,
        args: &[Value],
    ) -> Option<Value> {
        const KEY_FIELD: &str = "|net/minecraft/core/MappedRegistry#key";
        match (r.owner.as_str(), r.name.as_str()) {
            (
                "net/minecraft/core/MappedRegistry" | "net/minecraft/core/DefaultedMappedRegistry",
                "<init>",
            ) => {
                let marker = expect_ref(receiver?)?.clone();
                // The default id comes first in `DefaultedMappedRegistry`.
                // Its registry key (`ResourceKey[minecraft:root / <id>]`).
                let key = args
                    .iter()
                    .find(|value| {
                        crate::runtime::host_ids::named_id(value).is_some()
                            && crate::runtime::host_ids::is_resource_key(value)
                    })?
                    .clone();
                self.fields.insert(format!("{marker}{KEY_FIELD}"), key);
                Some(Value::Void)
            }
            ("net/fabricmc/fabric/api/event/registry/FabricRegistryBuilder", "from") => {
                let registry = expect_ref(args.first()?)?;
                let key = self.fields.get(&format!("{registry}{KEY_FIELD}"))?;
                let id = crate::runtime::host_ids::named_id(key)?;
                // A `MappedRegistry` (or its defaulted subclass) the jar built:
                // `buildAndRegister` answers the registry handle for its id,
                // which later `Registry.register` calls name, and counts it,
                // because it is not the jar's own object (#182 P4).
                Some(crate::runtime::fabric_registry::stand_in_builder(
                    crate::runtime::host_registry::built_registry(crate::runtime::host_registry::MAPPED, &id),
                ))
            }
            _ => None,
        }
    }

    /// The key and value a `new SimpleEntry`/`SimpleImmutableEntry` holds.
    pub(crate) fn simple_entry_parts(&self, value: &Value) -> Option<(Value, Value)> {
        let marker = crate::runtime::jar_object::instance_key(value)?;
        let class = crate::runtime::jar_object::marker_class(marker)?;
        if class != host_map_entry::SIMPLE_ENTRY && class != host_map_entry::SIMPLE_IMMUTABLE_ENTRY
        {
            return None;
        }
        let part = |name: &str| {
            let field = format!("{marker}|{class}#{name}Ljava/lang/Object;");
            self.fields.get(&field).cloned().unwrap_or(Value::Ref(None))
        };
        Some((part("key"), part("value")))
    }

    /// `AbstractMap.SimpleEntry` and `SimpleImmutableEntry`, the entries
    /// library code builds itself (DazzleConf's `mapEntryOf`). The key and
    /// value live in the object's own `key`/`value` fields; `getKey`,
    /// `getValue`, `setValue` (the immutable one throws) and `toString`
    /// answer from them. A call typed as `Map.Entry` on one reaches here too,
    /// before the host's entry model (`host_map_entry.rs`) counts the object.
    pub(crate) fn invoke_simple_entry(
        &mut self,
        r: &MethodRef,
        receiver: Option<&Value>,
        args: &[Value],
    ) -> Result<Option<Value>, NativeError> {
        const SIMPLE: &str = "java/util/AbstractMap$SimpleEntry";
        const IMMUTABLE: &str = "java/util/AbstractMap$SimpleImmutableEntry";
        if r.owner
            .starts_with("it/unimi/dsi/fastutil/objects/Object2Boolean")
            && matches!(r.name.as_str(), "getKey" | "getValue" | "getBooleanValue")
        {
            let method = if r.name == "getKey" {
                "getKey"
            } else {
                "getValue"
            };
            let entry_receiver = receiver.expect("entry receiver");
            let value = self.host.invoke_instance(
                &MethodRef {
                    owner: "java/util/Map$Entry".into(),
                    name: method.into(),
                    descriptor: "()Ljava/lang/Object;".into(),
                },
                entry_receiver,
                args,
            )?;
            let answer = if r.name == "getBooleanValue" {
                unbox_primitive("Z", &value)
            } else {
                value.clone()
            };
            return Ok(Some(answer));
        }
        let Some(marker) = receiver.and_then(crate::runtime::jar_object::instance_key) else {
            return Ok(None);
        };
        let Some(class) = crate::runtime::jar_object::marker_class(marker) else {
            return Ok(None);
        };
        if class != SIMPLE && class != IMMUTABLE {
            return Ok(None);
        }
        let immutable = class == IMMUTABLE;
        let key = format!("{marker}|{class}#keyLjava/lang/Object;");
        let value_key = format!("{marker}|{class}#valueLjava/lang/Object;");
        if r.name == "<init>" && (r.owner == SIMPLE || r.owner == IMMUTABLE) {
            let (entry_key, entry_value) = match r.descriptor.as_str() {
                "(Ljava/lang/Object;Ljava/lang/Object;)V" => (
                    args.first().cloned().unwrap_or(Value::Ref(None)),
                    args.get(1).cloned().unwrap_or(Value::Ref(None)),
                ),
                "(Ljava/util/Map$Entry;)V" => {
                    let entry = args.first().cloned().unwrap_or(Value::Ref(None));
                    let get = |name: &str| MethodRef {
                        owner: "java/util/Map$Entry".into(),
                        name: name.into(),
                        descriptor: "()Ljava/lang/Object;".into(),
                    };
                    let k = match self.invoke_simple_entry(&get("getKey"), Some(&entry), &[])? {
                        Some(k) => k,
                        None => self.host.invoke_instance(&get("getKey"), &entry, &[])?,
                    };
                    let v = match self.invoke_simple_entry(&get("getValue"), Some(&entry), &[])? {
                        Some(v) => v,
                        None => self.host.invoke_instance(&get("getValue"), &entry, &[])?,
                    };
                    (k, v)
                }
                _ => return Ok(None),
            };
            self.fields.insert(key, entry_key);
            self.fields.insert(value_key, entry_value);
            return Ok(Some(Value::Void));
        }
        let stored =
            |this: &Self, field: &str| this.fields.get(field).cloned().unwrap_or(Value::Ref(None));
        Ok(Some(match (r.name.as_str(), r.descriptor.as_str()) {
            ("getKey", "()Ljava/lang/Object;") => stored(self, &key),
            ("getValue", "()Ljava/lang/Object;") => stored(self, &value_key),
            ("setValue", "(Ljava/lang/Object;)Ljava/lang/Object;") => {
                if immutable {
                    return Err(NativeError::UncaughtException {
                        class: "java/lang/UnsupportedOperationException".into(),
                        message: None,
                        frame: None,
                    });
                }
                let old = stored(self, &value_key);
                self.fields
                    .insert(value_key, args.first().cloned().unwrap_or(Value::Ref(None)));
                old
            }
            _ => return Ok(None),
        }))
    }

    /// The iterator of a linked fastutil map's entry set, and its cursor.
    ///
    /// `Object2BooleanLinkedOpenHashMap.object2BooleanEntrySet()` is a
    /// `FastSortedEntrySet` whose `iterator()` walks the entries in insertion
    /// order, one new entry per `next()`, and whose `hasNext`/`next`/`remove`
    /// are `Iterator`'s: a bare `NoSuchElementException` past the end, a bare
    /// `IllegalStateException` for a `remove` with no entry to remove. The
    /// entry set is the host's `Map.entrySet()` view of the map (the call that
    /// made it, above), so its iterator is the host's, guarded
    /// (`iteration_guard.rs`) because fastutil's iterator reads its map live
    /// and never fails fast: a map changed under it is counted.
    ///
    /// Only the linked hash maps return a `FastSortedEntrySet`: the tree maps'
    /// entry set is an unrelated `ObjectSortedSet` in natural key order, which
    /// the host's insertion-ordered map table does not model, so their calls
    /// stay counted. `fastIterator()` stays counted too: it reuses one entry
    /// object for every `next()`, where the host makes one per element.
    fn invoke_fastutil_entry_iterator(
        &mut self,
        r: &MethodRef,
        receiver: Option<&Value>,
        args: &[Value],
    ) -> Result<Option<Value>, NativeError> {
        const FAST_SORTED: &str =
            "it/unimi/dsi/fastutil/objects/Object2BooleanSortedMap$FastSortedEntrySet";
        const BIDIRECTIONAL: &str = "it/unimi/dsi/fastutil/objects/ObjectBidirectionalIterator";
        let Some(receiver) = receiver else {
            return Ok(None);
        };
        if r.owner == FAST_SORTED
            && r.name == "iterator"
            && r.descriptor == "()Lit/unimi/dsi/fastutil/objects/ObjectBidirectionalIterator;"
        {
            if !self.is_linked_fastutil_entry_set(receiver) {
                return Ok(None);
            }
            // fastutil makes a new entry object for every `next()`; the host's copy of the
            // entry set holds one per key, which every iterator over the copy returns. A
            // second iterator over one entry set, with no `object2BooleanEntrySet()` call
            // between (which makes the copy's entries anew), would hand out the entries of the
            // first (`==`, an identity map and a set of entries tell them apart in Java):
            // counted.
            if self.host.note_fastutil_entry_set_iterated(receiver, true) {
                return Ok(None);
            }
            let iterator = self.host.invoke_instance(
                &MethodRef {
                    owner: "java/util/Set".into(),
                    name: "iterator".into(),
                    descriptor: "()Ljava/util/Iterator;".into(),
                },
                receiver,
                &[],
            )?;
            self.guard_fastutil_iterator(&iterator, receiver)?;
            return Ok(Some(iterator));
        }
        // `hasNext`/`next`/`remove` typed as the fastutil iterator are
        // `Iterator`'s, on an iterator this model made (a fastutil-guarded one).
        if r.owner == BIDIRECTIONAL
            && matches!(
                (r.name.as_str(), r.descriptor.as_str()),
                ("hasNext", "()Z") | ("next", "()Ljava/lang/Object;") | ("remove", "()V")
            )
            && crate::runtime::host_iterator::marker(receiver)
                .and_then(|marker| self.host.iterator_guard(marker))
                .is_some_and(|guard| guard.fastutil)
        {
            let iterator = MethodRef {
                owner: "java/util/Iterator".into(),
                name: r.name.clone(),
                descriptor: r.descriptor.clone(),
            };
            // Through the iteration guard first: a map changed under the iterator is counted
            // whatever type the program gives the iterator.
            if let Some(answer) =
                self.invoke_iteration_guard(&iterator, 0xb9, Some(receiver), args)?
            {
                return Ok(Some(answer));
            }
            return self
                .host
                .invoke_instance(&iterator, receiver, args)
                .map(Some);
        }
        Ok(None)
    }

    /// The kind of the collection `value` is, when the host holds it. A
    /// fastutil object is known by its class's name.
    fn held_collection_kind(&self, value: &Value) -> Option<crate::runtime::object_methods::CollectionKind> {
        use crate::runtime::object_methods::CollectionKind;
        self.host_collection_kind(value).or_else(|| {
            let class = crate::runtime::jar_object::marker_class(crate::runtime::expect_ref(value)?)?;
            let kind = match fastutil_kind(class)? {
                "map" => CollectionKind::Map,
                "set" => CollectionKind::Set,
                _ => CollectionKind::List,
            };
            self.host.holds_collection(value).then_some(kind)
        })
    }

    /// The entries a fastutil map constructor is given. A source map is copied
    /// as `putAll` copies it, so the copy answers as a map filled that way
    /// does. Counted: arrays that hold anything, a source that is not a map the
    /// host holds, and a copy that would answer differently: from a sorted map
    /// (its comparator goes with it, even when it is empty, unless it is a
    /// `TreeMap` known to have none), into a `Reference`
    /// map (it compares by identity) or into a subclass, whose own `put` Java
    /// would call. So is a key or value a primitive side of the map cannot
    /// hold, which Java's `put` would not cast.
    fn fill_fastutil_map(
        &mut self,
        r: &MethodRef,
        receiver: &Value,
        args: &[Value],
    ) -> Result<(), NativeError> {
        let parameters = descriptor_arguments(&r.descriptor);
        let (Some(first), Some(source)) = (parameters.first(), args.first()) else {
            return Ok(());
        };
        if first.starts_with('[') {
            let source = self.materialize_host_array(source.clone());
            // `ArrayMap(keys, values, size)` may use none of the arrays.
            let unused = matches!(args.get(2), Some(Value::Int(0)))
                || self
                    .owned_array(&source)
                    .is_some_and(|keys| keys.is_empty());
            if !unused {
                self.count_and_continue(r)?;
            }
            return Ok(());
        }
        if !first.ends_with("Map;") {
            return Ok(());
        }
        let is_map =
            self.held_collection_kind(source) == Some(crate::runtime::object_methods::CollectionKind::Map);
        // So does the comparator of a sorted source.
        let comparator = first.ends_with("SortedMap;") && !self.is_naturally_ordered(source);
        // Otherwise there is nothing to copy from an empty source. A jar's own
        // map may fill itself as it is read, so only a library one is trusted
        // to be as empty as the host holds it.
        if is_map
            && is_library_object(source)
            && !comparator
            && !self.collection_uncertain(source)
            && self.collection_elements(source)?.is_empty()
        {
            return Ok(());
        }
        // A load factor may follow the map.
        if !is_map
            || !is_class(receiver, &r.owner)
            || first.ends_with("SortedMap;")
            || r.owner.contains("Reference")
            || parameters[1..].iter().any(|parameter| *parameter != "F")
        {
            self.count_and_continue(r)?;
            return Ok(());
        }
        // `Int2ObjectOpenHashMap` names what its keys and values are.
        let name = r.owner.rsplit('/').next().unwrap_or(&r.owner);
        if let Some((key, value)) = name.split_once('2')
            && !self
                .collection_elements(source)?
                .as_chunks::<2>()
                .0
                .iter()
                .all(|[k, v]| fastutil_map_holds(key, k) && fastutil_map_holds(value, v))
        {
            self.count_and_continue(r)?;
            return Ok(());
        }
        let put_all = MethodRef {
            owner: "java/util/Map".into(),
            name: "putAll".into(),
            descriptor: "(Ljava/util/Map;)V".into(),
        };
        let mut call = [source.clone()];
        if self
            .invoke_collection_dispatch(&put_all, 0xb9, Some(receiver), &mut call, &[], "", "")?
            .is_none()
        {
            self.host.invoke_instance(&put_all, receiver, &call)?;
        }
        Ok(())
    }

    /// Whether the host keeps the set `source` in an order Java does not walk
    /// it in, with no table to tell: a `Set.copyOf` is as salted as a
    /// `Set.of`, and a `newKeySet()` is held in insertion order.
    fn order_not_javas(&mut self, source: &Value) -> bool {
        // An unmodifiable or synchronized view walks the set behind it.
        let root = self.root_map_of_view(source.clone()).0;
        self.host.is_new_key_set(&root)
            || matches!(
                self.host_collection_class(&root).as_deref(),
                Some(
                    "java/util/ImmutableCollections$SetN" | "java/util/ImmutableCollections$Set12"
                )
            )
    }

    /// The elements a fastutil set or list constructor is given. A source
    /// collection the host holds is copied as `addAll` (a list) or `add` (a
    /// set) takes it, so the copy answers as one filled that way does.
    /// Counted: arrays that hold anything, iterators, a source whose order the
    /// host does not know, a source a jar class made (it may fill itself as it
    /// is read) or a counted call may have changed, elements a collection of
    /// primitives cannot hold, and a copy that would answer differently: elements with their own `equals`, a tree set (the
    /// host does not sort it, and one made from a sorted set keeps its
    /// comparator), a `Reference` collection (it compares by identity), a big
    /// list, or a subclass, whose own `add` Java would call.
    fn fill_fastutil_collection(
        &mut self,
        r: &MethodRef,
        receiver: &Value,
        args: &[Value],
    ) -> Result<(), NativeError> {
        let parameters = descriptor_arguments(&r.descriptor);
        let (Some(first), Some(source)) = (parameters.first(), args.first()) else {
            return Ok(());
        };
        if first.starts_with('[') {
            let array = self.materialize_host_array(source.clone());
            // The `int`s after the array are `offset, length` or a size.
            let ints: Vec<i32> = parameters
                .iter()
                .zip(args)
                .filter_map(|(parameter, argument)| match argument {
                    Value::Int(int) if *parameter == "I" => Some(*int),
                    _ => None,
                })
                .collect();
            let none_taken = self.owned_array(&array).is_some_and(|array| {
                let (offset, taken) = match ints[..] {
                    [offset, length] => (offset, i64::from(length)),
                    [size] => (0, i64::from(size)),
                    _ => (0, array.len() as i64),
                };
                taken == 0 && usize::try_from(offset).is_ok_and(|offset| offset <= array.len())
            });
            if !none_taken {
                self.count_and_continue(r)?;
            }
            return Ok(());
        }
        // A capacity is no source, and a `null` comparator or strategy is none.
        if !first.starts_with('L') || first.ends_with("Comparator;") || first.ends_with("Strategy;")
        {
            return Ok(());
        }
        // A target that keeps no insertion order shows nothing of its source's:
        // its own order reads are counted (`fastutil_order.rs`). An unordered
        // fastutil source of any other target is counted there too, at this call.
        let keeps_order = !crate::runtime::fastutil_order::unordered_class(&r.owner);
        let mut unordered = false;
        let elements = if matches!(
            self.held_collection_kind(source),
            Some(
                crate::runtime::object_methods::CollectionKind::List
                    | crate::runtime::object_methods::CollectionKind::Set
            )
        ) && is_library_object(source)
            && !self.collection_uncertain(source)
        {
            // A hash source is read in the order it iterates, which some runs
            // do not repeat.
            self.refresh_set_from_map(source)?;
            unordered = keeps_order && self.order_arguments(std::slice::from_ref(source))?;
            let elements = self.collection_elements(source).ok();
            unordered |= keeps_order
                && elements.as_ref().is_some_and(|elements| elements.len() > 1)
                && self.order_not_javas(source);
            elements
        } else {
            None
        };
        let comparator = first.ends_with("SortedSet;") && !self.is_naturally_ordered(source);
        if !comparator && elements.as_ref().is_some_and(Vec::is_empty) {
            return Ok(());
        }
        let class = r.owner.rsplit('/').next().unwrap_or(&r.owner);
        let set = fastutil_kind(&r.owner) == Some("set");
        // A load factor may follow the source. The host's fastutil collections
        // do not find an element by the `equals` of its class, as Java's do.
        let exact = is_class(receiver, &r.owner)
            && !self.holds_value_keys(source)
            && !class.contains("Reference")
            && !class.contains("Tree")
            && !class.ends_with("BigList")
            && parameters[1..].iter().all(|parameter| *parameter == "F");
        let Some(elements) = elements.filter(|elements| {
            exact
                && elements
                    .iter()
                    .all(|element| fastutil_holds(class, element))
        }) else {
            self.count_and_continue(r)?;
            return Ok(());
        };
        // The host's order may not be the one Java walks the source in.
        if unordered {
            self.count_and_continue(r)?;
        }
        // A list takes the source whole; a set adds one element at a time, as
        // its `add` keeps each element once.
        let (owner, name, descriptor, calls) = if set {
            ("java/util/Set", "add", "(Ljava/lang/Object;)Z", elements)
        } else {
            (
                "java/util/List",
                "addAll",
                "(Ljava/util/Collection;)Z",
                vec![source.clone()],
            )
        };
        let add = MethodRef {
            owner: owner.into(),
            name: name.into(),
            descriptor: descriptor.into(),
        };
        for argument in calls {
            let mut call = [argument];
            if self
                .invoke_collection_dispatch(&add, 0xb9, Some(receiver), &mut call, &[], "", "")?
                .is_none()
            {
                self.host.invoke_instance(&add, receiver, &call)?;
            }
        }
        Ok(())
    }

    /// A fastutil collection's primitive overloads, answered through the
    /// `java.util` method they specialise.
    ///
    /// `Object2IntOpenHashMap.put(Object, int)`, `getInt(Object)`,
    /// `IntArrayList.add(int)` and their kin box the primitive, call the
    /// boxed `Map`/`List`/`Set` method the host models, and unbox the answer,
    /// with fastutil's default return value (`0`/`false`) for a missing
    /// entry. `addTo` is `put(k, get(k) + n)` answering the old value. The
    /// collection is the host's ordinary mutable one, so `entrySet()`,
    /// iteration and `Map.get` see the same entries.
    fn invoke_fastutil_primitive(
        &mut self,
        r: &MethodRef,
        receiver: Option<&Value>,
        args: &[Value],
    ) -> Result<Option<Value>, NativeError> {
        let Some(kind) = fastutil_kind(&r.owner) else {
            return Ok(None);
        };
        let Some(receiver) = receiver.cloned() else {
            return Ok(None);
        };
        if r.name == "<init>" {
            if crate::runtime::expect_ref(&receiver).is_some() {
                self.host.register_mutable_collection(&receiver, kind);
                if kind == "map" {
                    // Only a no-arg constructor leaves the host table equal to the Java
                    // map (the copy constructors fill the Java map, never the host's).
                    self.host.mark_exact_fastutil_map(
                        &receiver,
                        r.owner == LINKED_OBJECT2BOOLEAN_MAP && r.descriptor == "()V",
                    );
                }
            }
            // A comparator or a hash strategy stays with the collection, however
            // few entries it is given, and neither is modelled. A `null`
            // comparator is natural order.
            let keeps = descriptor_arguments(&r.descriptor).iter().zip(args).any(
                |(parameter, argument)| {
                    (parameter.ends_with("Comparator;") || parameter.ends_with("Strategy;"))
                        && *argument != Value::Ref(None)
                },
            );
            if keeps {
                self.count_and_continue(r)?;
            } else if kind == "map" {
                self.fill_fastutil_map(r, &receiver, args)?;
            } else {
                self.fill_fastutil_collection(r, &receiver, args)?;
            }
            return Ok(Some(Value::Void));
        }
        if kind == "map" && !self.host.holds_collection(&receiver) {
            self.host.register_mutable_collection(&receiver, kind);
        }
        let parameters = descriptor_arguments(&r.descriptor);
        let result = return_desc(&r.descriptor).to_owned();
        if kind == "map"
            && r.name == "object2BooleanEntrySet"
            && (r.descriptor
                == "()Lit/unimi/dsi/fastutil/objects/Object2BooleanSortedMap$FastSortedEntrySet;"
                || r.descriptor == "()Ljava/lang/Iterable;")
        {
            let set = self
                .host
                .invoke_instance(&java_map_entry_set(), &receiver, &[])?;
            // The host's copy of the set is made again, with new entry objects.
            self.host.note_fastutil_entry_set_iterated(&set, false);
            return Ok(Some(set));
        }
        let primitive = |descriptor: &str| descriptor.len() == 1 && descriptor != "V";
        if !parameters.iter().any(|parameter| primitive(parameter)) && !primitive(&result) {
            return Ok(None);
        }
        let java = |name: &str, descriptor: &str| MethodRef {
            owner: format!(
                "java/util/{}",
                match kind {
                    "map" => "Map",
                    "list" => "List",
                    _ => "Set",
                }
            ),
            name: name.into(),
            descriptor: descriptor.into(),
        };
        // Box every argument the java.util method takes as `Object`; a `List`
        // index stays an `int`.
        let boxed = |this: &mut Self, keep_index: bool| -> Result<Vec<Value>, NativeError> {
            parameters
                .iter()
                .zip(args)
                .enumerate()
                .map(|(index, (parameter, value))| {
                    if keep_index && index == 0 {
                        Ok(value.clone())
                    } else {
                        this.box_primitive(parameter, value)
                    }
                })
                .collect()
        };
        let name = r.name.as_str();
        let base = name
            .strip_suffix("Int")
            .or_else(|| name.strip_suffix("Long"))
            .or_else(|| name.strip_suffix("Double"))
            .or_else(|| name.strip_suffix("Float"))
            .or_else(|| name.strip_suffix("Boolean"))
            .or_else(|| name.strip_suffix("Short"))
            .or_else(|| name.strip_suffix("Byte"))
            .or_else(|| name.strip_suffix("Char"))
            .filter(|base| matches!(*base, "get" | "remove" | "put" | "add" | "set"))
            .unwrap_or(name);
        let answer = match (kind, base, parameters.len()) {
            ("map", "put", 2) => {
                let call = boxed(self, false)?;
                if let Some(mut entries) = self.host.mutable_collection_entries(&receiver) {
                    let old = entries.chunks(2).position(|p| p.first() == call.first());
                    let previous = old
                        .and_then(|i| entries.get(i * 2 + 1).cloned())
                        .unwrap_or(Value::Ref(None));
                    if let Some(i) = old {
                        entries[i * 2 + 1] = call[1].clone();
                    } else {
                        entries.extend(call.clone());
                    }
                    self.host.replace_mutable_collection(&receiver, entries);
                    previous
                } else {
                    return Ok(None);
                }
            }
            ("map", "get" | "remove" | "containsKey" | "containsValue", 1) => {
                let call = boxed(self, false)?;
                let descriptor = if base.starts_with("contains") {
                    "(Ljava/lang/Object;)Z"
                } else {
                    "(Ljava/lang/Object;)Ljava/lang/Object;"
                };
                self.host
                    .invoke_instance(&java(base, descriptor), &receiver, &call)?
            }
            ("map", "getOrDefault", 2) => {
                let call = boxed(self, false)?;
                self.host.invoke_instance(
                    &java(
                        "getOrDefault",
                        "(Ljava/lang/Object;Ljava/lang/Object;)Ljava/lang/Object;",
                    ),
                    &receiver,
                    &call,
                )?
            }
            ("map", "addTo", 2) => {
                let call = boxed(self, false)?;
                let old = self.host.invoke_instance(
                    &java("get", "(Ljava/lang/Object;)Ljava/lang/Object;"),
                    &receiver,
                    &call[..1],
                )?;
                let old = unbox_primitive(&result, &old);
                let sum = match (&old, args.get(1)) {
                    (Value::Int(old), Some(Value::Int(add))) => Value::Int(old.wrapping_add(*add)),
                    (Value::Long(old), Some(Value::Long(add))) => {
                        Value::Long(old.wrapping_add(*add))
                    }
                    (Value::Float(old), Some(Value::Float(add))) => Value::Float(old + add),
                    _ => return Ok(None),
                };
                let sum = self.box_primitive(&result, &sum)?;
                self.host.invoke_instance(
                    &java(
                        "put",
                        "(Ljava/lang/Object;Ljava/lang/Object;)Ljava/lang/Object;",
                    ),
                    &receiver,
                    &[call[0].clone(), sum],
                )?;
                return Ok(Some(old));
            }
            ("list", "add", 1) | ("set", "add" | "contains" | "remove", 1) => {
                let call = boxed(self, false)?;
                self.host
                    .invoke_instance(&java(base, "(Ljava/lang/Object;)Z"), &receiver, &call)?
            }
            ("list", "contains", 1) => {
                let call = boxed(self, false)?;
                self.host.invoke_instance(
                    &java("contains", "(Ljava/lang/Object;)Z"),
                    &receiver,
                    &call,
                )?
            }
            ("list", "indexOf" | "lastIndexOf", 1) => {
                let call = boxed(self, false)?;
                self.host
                    .invoke_instance(&java(base, "(Ljava/lang/Object;)I"), &receiver, &call)?
            }
            ("list", "add", 2) => {
                let call = boxed(self, true)?;
                self.host.invoke_instance(
                    &java("add", "(ILjava/lang/Object;)V"),
                    &receiver,
                    &call,
                )?
            }
            ("list", "get" | "remove", 1) if parameters[0] == "I" => {
                self.host
                    .invoke_instance(&java(base, "(I)Ljava/lang/Object;"), &receiver, args)?
            }
            ("list", "set", 2) => {
                let call = boxed(self, true)?;
                self.host.invoke_instance(
                    &java("set", "(ILjava/lang/Object;)Ljava/lang/Object;"),
                    &receiver,
                    &call,
                )?
            }
            _ => return Ok(None),
        };
        Ok(Some(if primitive(&result) {
            unbox_primitive(&result, &answer)
        } else {
            answer
        }))
    }

    /// The boxed value `Integer.valueOf`/`Long.valueOf`/... answers for one
    /// primitive of `descriptor`; a reference passes through.
    pub(super) fn box_primitive(
        &mut self,
        descriptor: &str,
        value: &Value,
    ) -> Result<Value, NativeError> {
        let (owner, call) = match descriptor {
            "I" => ("java/lang/Integer", "(I)Ljava/lang/Integer;"),
            "J" => ("java/lang/Long", "(J)Ljava/lang/Long;"),
            "D" => ("java/lang/Double", "(D)Ljava/lang/Double;"),
            "F" => ("java/lang/Float", "(F)Ljava/lang/Float;"),
            "Z" => ("java/lang/Boolean", "(Z)Ljava/lang/Boolean;"),
            "S" => ("java/lang/Short", "(S)Ljava/lang/Short;"),
            "B" => ("java/lang/Byte", "(B)Ljava/lang/Byte;"),
            "C" => ("java/lang/Character", "(C)Ljava/lang/Character;"),
            _ => return Ok(value.clone()),
        };
        self.host.invoke(
            &MethodRef {
                owner: owner.into(),
                name: "valueOf".into(),
                descriptor: call.into(),
            },
            std::slice::from_ref(value),
        )
    }

    /// The text `String.valueOf(value)` gives for an object one of the
    /// library models answers `toString` for; `None` for anything else
    /// (strings, boxes and plain markers keep the concatenation's own text).
    pub(super) fn library_to_string(
        &mut self,
        value: &Value,
        class: &str,
        method: &str,
    ) -> Result<Option<String>, NativeError> {
        let Some(marker) = expect_ref(value) else {
            return Ok(None);
        };
        if !marker.contains('#') {
            return Ok(None);
        }
        let to_string = MethodRef {
            owner: "java/lang/Object".into(),
            name: "toString".into(),
            descriptor: "()Ljava/lang/String;".into(),
        };
        // A commons-lang3 pair prints `(left,right)` (`commons_pair.rs`).
        if let Some(Value::Ref(Some(text))) =
            self.invoke_commons_pair(&to_string, Some(value), &[])?
        {
            return Ok(Some(text));
        }
        Ok(
            match self.invoke_library_model(&to_string, Some(value), &[], class, method)? {
                Some(Value::Ref(Some(text))) => Some(text),
                _ => None,
            },
        )
    }

    /// The `instanceof` answers this module and the proxy model add to the
    /// opcode's own: unboxed boxes and proxies.
    pub(super) fn library_instance_of(&self, value: &Value, wanted: &str) -> bool {
        // A host handle answers by its kind's row (`host_ref.rs`); an unknown
        // answer is `instance_of_is_guess`'s to count.
        // A handle answers by its kind's row; an object's "yes" is its
        // class's chain (a Mixin-added interface, a JDK supertype), and any
        // other answer goes on to the object paths below.
        if let Some(instance) = self.host.map_entry_is_instance_of(value, wanted) {
            return instance;
        }
        if let Value::Host(handle) = value {
            let row = handle.instance_of(wanted, self) == Some(true);
            if row || !crate::runtime::jar_object::is_object_handle(handle) {
                return row;
            }
        }
        // Every array is a handle: no other value is one, however spelled.
        if wanted.starts_with('[') {
            return false;
        }
        // A `String` spelling an object's key is a `String`, nothing else.
        if let Value::Ref(Some(text)) = value
            && crate::runtime::jar_object::spells_key(value)
        {
            return crate::runtime::value_class::string_instance_of(text, wanted);
        }
        unboxed_instance_of(value, wanted)
            || expect_ref(value).is_some_and(|marker| {
                self.proxy_instance_of(marker, wanted)
                    || matches!(value, Value::Ref(_))
                        && crate::runtime::value_class::string_instance_of(marker, wanted)
                    || crate::runtime::gson_tree::instance_of(value, wanted)
            })
    }

    /// `value instanceof wanted`, by the same rules the `instanceof` opcode
    /// applies.
    pub(super) fn value_instance_of(&self, value: &Value, wanted: &str) -> bool {
        // A `String` is an instance of `String`'s supertypes only, however it
        // is spelled (`"java/lang/Class"` is no `Class`, #156 P13c).
        if let Value::Ref(Some(text)) = value
            && crate::runtime::value_class::is_plain_string(text)
        {
            return crate::runtime::value_class::string_instance_of(text, wanted);
        }
        self.library_instance_of(value, wanted)
            || !crate::runtime::jar_object::spells_key(value)
                && expect_ref(value).is_some_and(|marker| {
                    self.live_stream_instance_of(marker, wanted) == Some(true)
                        || self.object_is_instance_of(marker, wanted)
                        || self.host.host_instance_of(marker, wanted)
                        || crate::runtime::jdk_model::platform_instance_of(marker, wanted)
                        || (wanted == "java/lang/Class" && crate::runtime::host_class::is_class(value))
                })
    }

    /// `Class.isInstance(value)` and `Class.cast(value)` with the
    /// `instanceof` opcode's rules. The host had no model for either, so
    /// `Map.class.isInstance(map)` was always false and a config library
    /// refused its own default ("must be an instance of the return type").
    fn invoke_class_is_instance(
        &mut self,
        r: &MethodRef,
        receiver: Option<&Value>,
        args: &[Value],
    ) -> Result<Option<Value>, NativeError> {
        if r.owner != "java/lang/Class" {
            return Ok(None);
        }
        let wanted = match (r.name.as_str(), r.descriptor.as_str()) {
            ("isInstance", "(Ljava/lang/Object;)Z")
            | ("cast", "(Ljava/lang/Object;)Ljava/lang/Object;") => {
                reflection_class_name(receiver, r)?.replace('.', "/")
            }
            _ => return Ok(None),
        };
        let value = args.first().cloned().unwrap_or(Value::Ref(None));
        let is_null = matches!(value, Value::Ref(None));
        // A primitive class has no instances: its `cast` of any object throws
        // (`int.class.cast(1)`: `Cannot cast java.lang.Integer to int`).
        if r.name == "cast" && !is_null && crate::runtime::host_class::is_primitive(&wanted) {
            let Some(class) = crate::runtime::class_of_value(&value).or_else(|| {
                expect_ref(&value)
                    .filter(|text| crate::runtime::value_class::is_plain_string(text))
                    .map(|_| "java/lang/String".to_owned())
            }) else {
                return self.host.unknown_operand_call(r).map(Some);
            };
            return Err(NativeError::UncaughtException {
                class: "java/lang/ClassCastException".into(),
                message: Some(format!(
                    "Cannot cast {} to {wanted}",
                    crate::runtime::host_class::binary_name(&class)
                )),
                frame: None,
            });
        }
        // A `String` (plain text, or text spelling an object's key): a final
        // class whose supertypes are known, so both answer exactly, and a
        // failed `cast` throws Java's `Cannot cast java.lang.String to X`.
        if let Value::Ref(Some(text)) = &value
            && crate::runtime::value_class::is_plain_string(text)
        {
            let instance = wanted == "java/lang/Object"
                || crate::runtime::value_class::string_instance_of(text, &wanted);
            if r.name == "isInstance" {
                return Ok(Some(Value::Int(i32::from(instance))));
            }
            if instance {
                return Ok(Some(value));
            }
            return Err(NativeError::UncaughtException {
                class: "java/lang/ClassCastException".into(),
                message: Some(format!(
                    "Cannot cast java.lang.String to {}",
                    wanted.replace('/', ".")
                )),
                frame: None,
            });
        }
        // A primitive class has no instances; `int.class.isInstance(1)` is
        // false on the JVM too. A host handle answers by its kind's row, an
        // unknown answer counted (`checkcast.rs`).
        // A Gson tree value or a `LinkedTreeMap` in either form: decided from the class,
        // whose whole hierarchy `gson_tree` lists, as the `checkcast` path decides it.
        if let Some(class) = crate::runtime::jar_object::object_class(&value)
            .filter(|class| {
                crate::runtime::gson_tree::is_tree(&value) || *class == crate::runtime::gson_tree::TREE_MAP
            })
            .map(str::to_owned)
        {
            let instance = crate::runtime::gson_tree::class_instance_of(&class, &wanted);
            if r.name == "isInstance" {
                return Ok(Some(Value::Int(i32::from(instance))));
            }
            if instance || is_null {
                return Ok(Some(value));
            }
            return Err(NativeError::UncaughtException {
                class: "java/lang/ClassCastException".into(),
                message: Some(format!(
                    "Cannot cast {} to {}",
                    class.replace('/', "."),
                    wanted.replace('/', ".")
                )),
                frame: None,
            });
        }
        let instance = match &value {
            Value::Host(handle) if !crate::runtime::jar_object::is_object_handle(handle) => {
                self.handle_instance_of(handle, &wanted)?
            }
            // An object of a JDK class against a JDK type: Java 25's table, or
            // counted when the class is outside it (`checkcast.rs`).
            Value::Host(handle)
                if !self.value_instance_of(&value, &wanted)
                    && self.jdk_object_instance_of(&value, &wanted).is_some() =>
            {
                self.handle_instance_of(handle, &wanted)?
            }
            _ => {
                !is_null
                    && !PRIMITIVE_CLASSES.contains(&wanted.as_str())
                    && self.value_instance_of(&value, &wanted)
            }
        };
        if r.name == "isInstance" {
            return Ok(Some(Value::Int(i32::from(instance))));
        }
        if is_null || instance {
            return Ok(Some(value));
        }
        // A host handle, or a cast to a handle kind's class (`checkcast.rs`):
        // `Cannot cast <getClass().getName()> to <getName()>`, or counted.
        match self.host_cast(&value, &wanted) {
            Some(crate::runtime::checkcast::HostCast::Throws(class)) => {
                return Err(NativeError::UncaughtException {
                    class: "java/lang/ClassCastException".into(),
                    message: Some(format!(
                        "Cannot cast {} to {}",
                        class.replace('/', "."),
                        wanted.replace('/', ".")
                    )),
                    frame: None,
                });
            }
            Some(crate::runtime::checkcast::HostCast::Unknown) => {
                self.count_cast(&value, &wanted)?;
                return Ok(Some(value));
            }
            Some(crate::runtime::checkcast::HostCast::FailsCounted) => {
                self.count_cast(&value, &wanted)?;
                return Err(crate::runtime::checkcast::cast_failed_counted(&wanted));
            }
            Some(crate::runtime::checkcast::HostCast::Fits) | None => {}
        }
        // A stream's class is a pipeline stage's own: the cast fails (it is
        // no `instance` above), counted, its marker never put in a message.
        if expect_ref(&value).is_some_and(|marker| self.is_live_stream(marker)) {
            self.count_cast(&value, &wanted)?;
            return Err(crate::runtime::checkcast::cast_failed_counted(&wanted));
        }
        // Only a class the runtime can judge throws; anything else keeps the
        // value, as the opcode-level `checkcast` does.
        if self.class(&wanted).is_some() {
            return Err(NativeError::UncaughtException {
                class: "java/lang/ClassCastException".into(),
                message: Some(format!(
                    "Cannot cast {} to {}",
                    describe_value(&value),
                    wanted.replace('/', ".")
                )),
                frame: None,
            });
        }
        Ok(Some(value))
    }

    /// `Class.getModule()` and the `java.lang.Module` queries access checks
    /// make.
    ///
    /// A mod's classes (and a library it bundles) load in the class loader's
    /// unnamed module, which exports and opens every package to everyone and
    /// sits in no layer; the JDK's `java.*` classes are in the named
    /// `java.base`, which exports its `java.*` packages. DazzleConf checks
    /// `type.getModule().isExported(type.getPackageName(), self)` on every
    /// config return type once it finds `java.lang.Module`, and refused the
    /// config ("inaccessible return type boolean") on the null module the host
    /// answered. A primitive or array type is reported in `java.base`, as the
    /// JVM does.
    fn invoke_module(
        &mut self,
        r: &MethodRef,
        receiver: Option<&Value>,
        args: &[Value],
    ) -> Result<Option<Value>, NativeError> {
        let Some(receiver) = receiver else {
            return Ok(None);
        };
        if r.owner == "java/lang/Class"
            && r.name == "getModule"
            && r.descriptor == "()Ljava/lang/Module;"
        {
            let Some(class) = crate::runtime::host_class::class_name(receiver) else {
                return Ok(None);
            };
            // An array is in its element type's module, a primitive (and a
            // primitive array) in `java.base`, a JDK class in the module
            // Java 25 puts its package in (`jdk_closure::module_of`).
            let element = if class.starts_with('[') {
                erased_field_type(class.trim_start_matches('['))
            } else {
                class.to_owned()
            };
            let module = if PRIMITIVE_CLASSES.contains(&element.as_str()) {
                Some(JAVA_BASE_MODULE)
            } else if self.has_class(&element) {
                None
            } else {
                crate::runtime::jdk_closure::module_of(&element)
            };
            return Ok(Some(host_jdk::module_value(
                module.unwrap_or(UNNAMED_MODULE),
            )));
        }
        // A primitive's package is `java.lang` and an array's is its
        // element's, as `Class.getPackageName` documents; the host's name
        // split answered "" for both.
        if r.owner == "java/lang/Class"
            && r.name == "getPackageName"
            && r.descriptor == "()Ljava/lang/String;"
        {
            let Some(class) = crate::runtime::host_class::class_name(receiver) else {
                return Ok(None);
            };
            let element = class.trim_start_matches('[');
            let element = if class.starts_with('[') {
                erased_field_type(element)
            } else {
                element.to_owned()
            };
            if PRIMITIVE_CLASSES.contains(&element.as_str()) {
                return Ok(Some(Value::Ref(Some("java.lang".into()))));
            }
            if class.starts_with('[') {
                let package = element.rsplit_once('/').map_or("", |(package, _)| package);
                return Ok(Some(Value::Ref(Some(package.replace('/', ".")))));
            }
            return Ok(None);
        }
        if r.owner != "java/lang/Module" {
            return Ok(None);
        }
        let Some(name) = host_jdk::module_name(receiver).map(str::to_owned) else {
            return Ok(None);
        };
        let named = name != UNNAMED_MODULE;
        let java_base = name == JAVA_BASE_MODULE;
        Ok(Some(match (r.name.as_str(), r.descriptor.as_str()) {
            ("isNamed", "()Z") => Value::Int(i32::from(named)),
            ("getName", "()Ljava/lang/String;") => Value::Ref(named.then_some(name)),
            // Every system module is in the boot layer; an unnamed module is
            // in none.
            ("getLayer", "()Ljava/lang/ModuleLayer;") => {
                Value::Ref(named.then(|| "module-layer/boot".to_owned()))
            }
            // A named module's descriptor is an object the runtime does not
            // model: counted. An unnamed module has none.
            ("getDescriptor", "()Ljava/lang/module/ModuleDescriptor;") if named => {
                return self.host.unknown_operand_call(r).map(Some);
            }
            ("getDescriptor", "()Ljava/lang/module/ModuleDescriptor;") => Value::Ref(None),
            // `java.base` is the bootstrap loader's (`null`); another system
            // module may be the platform loader's: counted.
            ("getClassLoader", "()Ljava/lang/ClassLoader;") if java_base => Value::Ref(None),
            ("getClassLoader", "()Ljava/lang/ClassLoader;") if !named => {
                Value::Ref(Some("classloader/bootstrap".to_owned()))
            }
            (
                "isExported" | "isOpen",
                "(Ljava/lang/String;)Z" | "(Ljava/lang/String;Ljava/lang/Module;)Z",
            ) if java_base || !named => {
                // `java.base` exports `java.*`; it opens none of them to an
                // unnamed module. An unnamed module exports and opens all.
                let package = args.first().and_then(expect_ref).map(String::as_str);
                Value::Int(i32::from(if java_base {
                    r.name == "isExported"
                        && package.is_some_and(|package| package.starts_with("java."))
                } else {
                    true
                }))
            }
            ("canRead", "(Ljava/lang/Module;)Z") => Value::Int(1),
            // Another system module's loader and exports are not modelled.
            ("getClassLoader" | "isExported" | "isOpen", _) => {
                return self.host.unknown_operand_call(r).map(Some);
            }
            _ => return Ok(None),
        }))
    }

    /// A jar subclass of `java.io.FilterInputStream` reads through the
    /// stream it wraps.
    ///
    /// The super constructor stores the wrapped stream in the protected `in`
    /// field, and every `read`/`skip`/`available`/`close` the subclass does
    /// not override forwards to it, as the JDK's `FilterInputStream` does.
    /// The host answered those calls with a neutral `0`, so a subclass's
    /// `readFully` loop (emotecraft's `LittleEndianInputStream`) never saw
    /// end of stream and ran until its budget.
    fn invoke_filter_stream(
        &mut self,
        r: &MethodRef,
        receiver: Option<&Value>,
        args: &[Value],
        class: &str,
        method: &str,
    ) -> Result<Option<Value>, NativeError> {
        const FILTER: &str = "java/io/FilterInputStream";
        const IN_FIELD: &str = "#inLjava/io/InputStream;";
        let is_init = r.name == "<init>"
            && matches!(
                r.descriptor.as_str(),
                "(Ljava/io/InputStream;)V" | "(Ljava/io/InputStream;I)V"
            );
        let forwarded = !is_init
            && matches!(
                (r.name.as_str(), r.descriptor.as_str()),
                ("read", "()I" | "([B)I" | "([BII)I")
                    | ("skip", "(J)J")
                    | ("available", "()I")
                    | ("close" | "mark" | "reset", "()V" | "(I)V")
                    | ("markSupported", "()Z")
                    | ("readAllBytes" | "readNBytes", "()[B")
            );
        if !is_init && !forwarded {
            return Ok(None);
        }
        let Some(marker) = receiver
            .and_then(crate::runtime::jar_object::instance_key)
            .map(str::to_owned)
        else {
            return Ok(None);
        };
        let Some(receiver_class) = crate::runtime::jar_object::marker_class(&marker) else {
            return Ok(None);
        };
        let receiver_class = receiver_class.to_owned();
        // The JDK's own filter streams forward the same way; a buffer size
        // changes nothing a bounded read can observe.
        let jdk_filter = matches!(
            r.owner.as_str(),
            "java/io/BufferedInputStream"
                | "java/io/DataInputStream"
                | "java/io/PushbackInputStream"
        );
        if is_init && (r.owner == FILTER || jdk_filter) {
            // `new BufferedInputStream(in)` builds the JDK class itself; a
            // `FilterInputStream` super call comes from a jar subclass.
            if !(jdk_filter && receiver_class == r.owner) && !self.has_class(&receiver_class) {
                return Ok(None);
            }
            let wrapped = args.first().cloned().unwrap_or(Value::Ref(None));
            // A raw read of a file stream a filter was built over is not the filter's next
            // byte in Java (the filter buffers), so such a read is counted (`io_read_guard`).
            if let Some(inner) = expect_ref(&wrapped)
                && crate::runtime::jar_object::key_class(inner) == Some("java/io/FileInputStream")
            {
                self.io_mem.wrap_input(inner);
            }
            // The JVM's field is `FilterInputStream.in`; a subclass's own
            // `getfield in` resolves under its own name here, so both keys
            // hold the stream.
            self.fields
                .insert(format!("{marker}|{FILTER}{IN_FIELD}"), wrapped.clone());
            self.fields
                .insert(format!("{marker}|{receiver_class}{IN_FIELD}"), wrapped);
            return Ok(Some(Value::Void));
        }
        if !forwarded {
            return Ok(None);
        }
        let Some(mut wrapped) = self
            .fields
            .get(&format!("{marker}|{FILTER}{IN_FIELD}"))
            .cloned()
        else {
            return Ok(None);
        };
        // A body the subclass declares (or inherits from a jar class) runs
        // instead; only the JDK's own forwarding is modelled here.
        if self
            .member_owner(&receiver_class, &r.name, &r.descriptor)
            .is_some_and(|(_, jar_owned)| jar_owned)
        {
            return Ok(None);
        }
        // Filters stack (`new Reader(new BufferedInputStream(resource))`):
        // forward through every JDK filter until a stream that reads itself.
        for _ in 0..MAX_FILTER_CHAIN {
            let Some(next) = crate::runtime::jar_object::instance_key(&wrapped)
                .and_then(|inner| self.fields.get(&format!("{inner}|{FILTER}{IN_FIELD}")))
                .cloned()
            else {
                break;
            };
            let wrapped_class = crate::runtime::jar_object::object_class(&wrapped)
                .map(str::to_owned)
                .unwrap_or_default();
            if self
                .member_owner(&wrapped_class, &r.name, &r.descriptor)
                .is_some_and(|(_, jar_owned)| jar_owned)
            {
                break;
            }
            wrapped = next;
        }
        if wrapped == Value::Ref(None) {
            return Err(NativeError::UncaughtException {
                class: "java/lang/NullPointerException".into(),
                message: None,
                frame: None,
            });
        }
        let inner = MethodRef {
            owner: "java/io/InputStream".into(),
            name: r.name.clone(),
            descriptor: r.descriptor.clone(),
        };
        if let Some(value) = self.invoke_io(&inner, Some(&wrapped), args, class, method)? {
            return Ok(Some(value));
        }
        if let Some(value) = self.invoke_byte_streams(&inner, Some(&wrapped), args)? {
            return Ok(Some(value));
        }
        // A wrapped jar stream runs its own body.
        if let Some(wrapped_class) = crate::runtime::jar_object::object_class(&wrapped).map(str::to_owned)
            && let Some((owner, true)) = self.member_owner(&wrapped_class, &r.name, &r.descriptor)
        {
            return self
                .invoke(&owner, &r.name, &r.descriptor, Some(wrapped), args)
                .map(Some);
        }
        self.host.invoke_instance(&inner, &wrapped, args).map(Some)
    }

    /// Byte-exact reads into runtime-owned arrays: a host resource stream
    /// (`getResourceAsStream`) through `readAllBytes`/`readNBytes`/
    /// `read(byte[]...)`, and a `ByteArrayInputStream` over a runtime array.
    ///
    /// The host's stream table holds a resource's bytes but cannot write a
    /// runtime array, so these reads used to fail as missing methods; a
    /// `ByteArrayInputStream` built over a jar's own `byte[]` was opaque to the
    /// host. The latter keeps the JDK's own fields (`buf`, `pos`, `count`) on
    /// the object, so a jar subclass reading them sees the same state.
    fn invoke_byte_streams(
        &mut self,
        r: &MethodRef,
        receiver: Option<&Value>,
        args: &[Value],
    ) -> Result<Option<Value>, NativeError> {
        const BAIS: &str = "java/io/ByteArrayInputStream";
        if !matches!(
            r.owner.as_str(),
            "java/io/InputStream" | BAIS | "java/io/FilterInputStream"
        ) {
            return Ok(None);
        }
        let Some(marker) = receiver.and_then(expect_ref).cloned() else {
            return Ok(None);
        };
        let field = |name: &str, descriptor: &str| format!("{marker}|{BAIS}#{name}{descriptor}");
        if r.owner == BAIS && r.name == "<init>" {
            let Some(array) = args.first().cloned() else {
                return Ok(None);
            };
            let Ok(length) = self
                .array_data(&array)
                .map(crate::runtime::array_data::ArrayData::len)
            else {
                return Ok(None);
            };
            let (offset, count) = match r.descriptor.as_str() {
                "([B)V" => (0, length),
                "([BII)V" => {
                    let offset = args.get(1).and_then(boxed_integer).unwrap_or(0).max(0) as usize;
                    let count = args.get(2).and_then(boxed_integer).unwrap_or(0).max(0) as usize;
                    (offset.min(length), offset.saturating_add(count).min(length))
                }
                _ => return Ok(None),
            };
            self.fields.insert(field("buf", "[B"), array);
            self.fields
                .insert(field("pos", "I"), Value::Int(offset as i32));
            self.fields
                .insert(field("mark", "I"), Value::Int(offset as i32));
            self.fields
                .insert(field("count", "I"), Value::Int(count as i32));
            return Ok(Some(Value::Void));
        }
        // What the stream yields next: the array-backed stream's slice, or the
        // host resource stream's bytes.
        let array_stream = self.fields.get(&field("buf", "[B")).cloned();
        // The stream reads its array live: what an opaque callee may have
        // written in it is not known (`tainted_arrays.rs`).
        if let Some(array) = &array_stream
            && (r.name.starts_with("read") || r.name == "transferTo")
            && self.holds_unknown_elements(array)
        {
            return self.host.refused_call(r).map(Some);
        }
        let take = |this: &mut Self, limit: Option<usize>| -> Option<Vec<u8>> {
            match &array_stream {
                Some(array) => {
                    let pos = match this.fields.get(&field("pos", "I")) {
                        Some(Value::Int(pos)) => (*pos).max(0) as usize,
                        _ => 0,
                    };
                    let count = match this.fields.get(&field("count", "I")) {
                        Some(Value::Int(count)) => (*count).max(0) as usize,
                        _ => 0,
                    };
                    let values = this.owned_array(array)?;
                    let end = limit.map_or(count, |limit| pos.saturating_add(limit).min(count));
                    let bytes = values
                        .get(pos.min(end)..end)
                        .unwrap_or_default()
                        .iter()
                        .map(|value| match value {
                            Value::Int(byte) => *byte as u8,
                            _ => 0,
                        })
                        .collect::<Vec<_>>();
                    this.fields
                        .insert(field("pos", "I"), Value::Int(end.max(pos) as i32));
                    Some(bytes)
                }
                None => this.host.resource_stream_bytes(&marker, limit),
            }
        };
        let value = match (r.name.as_str(), r.descriptor.as_str()) {
            ("readAllBytes", "()[B") | ("readNBytes", "()[B") => {
                let Some(bytes) = take(self, None) else {
                    return Ok(None);
                };
                self.io_bytes_array(bytes)
            }
            ("readNBytes", "(I)[B") => {
                let wanted = args.first().and_then(boxed_integer).unwrap_or(0);
                if wanted < 0 {
                    return Err(NativeError::UncaughtException {
                        class: "java/lang/IllegalArgumentException".into(),
                        message: Some("len < 0".into()),
                        frame: None,
                    });
                }
                let Some(bytes) = take(self, Some(wanted as usize)) else {
                    return Ok(None);
                };
                self.io_bytes_array(bytes)
            }
            ("read", "()I") if array_stream.is_some() => {
                let bytes = take(self, Some(1)).unwrap_or_default();
                Value::Int(bytes.first().map_or(-1, |byte| i32::from(*byte)))
            }
            ("available", "()I") if array_stream.is_some() => {
                let pos = match self.fields.get(&field("pos", "I")) {
                    Some(Value::Int(pos)) => *pos,
                    _ => 0,
                };
                let count = match self.fields.get(&field("count", "I")) {
                    Some(Value::Int(count)) => *count,
                    _ => 0,
                };
                Value::Int((count - pos).max(0))
            }
            ("skip", "(J)J") if array_stream.is_some() => {
                let Some(amount) = args.first().and_then(boxed_long) else {
                    return Ok(None);
                };
                let amount = amount.max(0) as usize;
                let pos = match self.fields.get(&field("pos", "I")) {
                    Some(Value::Int(pos)) => (*pos).max(0) as usize,
                    _ => 0,
                };
                let count = match self.fields.get(&field("count", "I")) {
                    Some(Value::Int(count)) => (*count).max(0) as usize,
                    _ => 0,
                };
                let skipped = amount.min(count.saturating_sub(pos));
                self.fields.insert(
                    field("pos", "I"),
                    Value::Int(pos.saturating_add(skipped) as i32),
                );
                Value::Long(skipped as i64)
            }
            ("read", "([B)I" | "([BII)I") => {
                let target = match args.first() {
                    None | Some(Value::Ref(None)) => {
                        return Err(NativeError::UncaughtException {
                            class: "java/lang/NullPointerException".into(),
                            message: None,
                            frame: None,
                        });
                    }
                    Some(target) => match host_array::array_key(target) {
                        Some(key) => key.to_owned(),
                        None => return Ok(None),
                    },
                };
                let Some(capacity) = self
                    .arrays
                    .get(&target)
                    .map(crate::runtime::array_data::ArrayData::len)
                else {
                    return Ok(None);
                };
                let (offset, length) = if r.descriptor == "([B)I" {
                    (0, capacity)
                } else {
                    let offset = args.get(1).and_then(boxed_integer).unwrap_or(0);
                    let length = args.get(2).and_then(boxed_integer).unwrap_or(0);
                    if offset < 0 || length < 0 || offset as usize + length as usize > capacity {
                        return Err(NativeError::UncaughtException {
                            class: "java/lang/IndexOutOfBoundsException".into(),
                            message: Some(format!(
                                "Range [{offset}, {offset} + {length}) out of bounds for length {capacity}",
                            )),
                            frame: None,
                        });
                    }
                    (offset as usize, length as usize)
                };
                if length == 0 {
                    Value::Int(0)
                } else {
                    let Some(bytes) = take(self, Some(length)) else {
                        return Ok(None);
                    };
                    if bytes.is_empty() {
                        Value::Int(-1)
                    } else {
                        let read = bytes.len();
                        if let Some(array) = self.array_data_mut(&target) {
                            for (index, byte) in bytes.into_iter().enumerate() {
                                array.store(offset + index, Value::Int(i32::from(byte as i8)));
                            }
                        }
                        Value::Int(read as i32)
                    }
                }
            }
            ("close", "()V") if array_stream.is_some() => Value::Void,
            _ => return Ok(None),
        };
        Ok(Some(value))
    }

    /// `Collection.toArray` into a runtime-owned array, and
    /// `Arrays.asList` over one.
    ///
    /// The two meet in every "copy this collection" helper (DazzleConf's
    /// `ImmutableCollections.listOf(Collection)` is
    /// `unmodifiableList(asList(c.toArray().clone()))`). The host held no
    /// `toArray` and kept the whole array as `asList`'s single element, so
    /// the copy lost every element. `asList` answers the JDK's fixed-size
    /// view over the array, which writes through both ways
    /// (`array_views.rs`).
    fn invoke_array_views(
        &mut self,
        r: &MethodRef,
        receiver: Option<&Value>,
        args: &[Value],
    ) -> Result<Option<Value>, NativeError> {
        if r.owner == "java/util/Arrays"
            && r.name == "asList"
            && r.descriptor == "([Ljava/lang/Object;)Ljava/util/List;"
        {
            let Some(array) = args.first() else {
                return Ok(None);
            };
            return self.as_list(r, array).map(Some);
        }
        if r.name != "toArray"
            || !is_collection_owner(&r.owner)
            || is_map_owner(&r.owner)
            || !matches!(
                r.descriptor.as_str(),
                "()[Ljava/lang/Object;"
                    | "([Ljava/lang/Object;)[Ljava/lang/Object;"
                    | "(Ljava/util/function/IntFunction;)[Ljava/lang/Object;"
            )
        {
            return Ok(None);
        }
        let Some(receiver) = receiver else {
            return Ok(None);
        };
        let Ok(items) = runtime_collection_values(&*self.host, receiver) else {
            return Ok(None);
        };
        let entry_set_root = expect_ref(receiver)
            .filter(|marker| self.host.view_copy_kind(marker).as_deref() == Some("entrySet"))
            .and_then(|marker| self.host.view_copy_source(marker))
            .map(|source| self.root_map_of_view(crate::runtime::jar_object::stored_value(&source)));
        if let Some((root_map, _)) = entry_set_root.as_ref()
            && self.collection_uncertain(root_map)
        {
            return self.host.unknown_operand_call(r).map(Some);
        }
        // JDK 25 `entrySet().toArray` behavior per root map behind any chain of
        // `Collections.unmodifiableMap` / `Collections.synchronizedMap` views:
        // - `UnmodifiableEntrySet.toArray()` and `toArray(T[])` wrap every entry
        //   in `UnmodifiableEntry` (`Life::Wrapped`, already in `items`).
        // - `UnmodifiableCollection.toArray(IntFunction)` (and `SynchronizedCollection`)
        //   delegates to the root map's `entrySet().toArray(T[])`:
        //   - `IdentityHashMap`, `EnumMap`, and `WeakHashMap` return detached
        //     `AbstractMap$SimpleEntry` copies (both directly and via `IntFunction`).
        //   - The verified map types below return their own entries (unwrapped from
        //     `Life::Wrapped` when reached through `toArray(IntFunction)`).
        //   - Any other non-empty entrySet root is counted instead of guessed.
        let by_generator = r.descriptor == "(Ljava/util/function/IntFunction;)[Ljava/lang/Object;";
        let values = if let Some((root_map, saw_unmodifiable)) = entry_set_root {
            if saw_unmodifiable && !by_generator {
                items
            } else {
                match self.map_root_class(&root_map).as_deref() {
                    Some(
                        "java/util/IdentityHashMap" | "java/util/EnumMap" | "java/util/WeakHashMap",
                    ) => {
                        let mut detached = Vec::with_capacity(items.len());
                        for entry in items {
                            let Some((key, value)) = self.host.map_entry_parts(&entry) else {
                                return self.host.unknown_operand_call(r).map(Some);
                            };
                            detached.push(self.host.mint_map_entry(
                                None,
                                &key,
                                &value,
                                host_map_entry::EntryMade::SimpleEntry,
                            ));
                        }
                        detached
                    }
                    Some(
                        "java/util/HashMap"
                        | "java/util/LinkedHashMap"
                        | "java/util/TreeMap"
                        | "java/util/Hashtable"
                        | "java/util/concurrent/ConcurrentHashMap"
                        | "java/util/concurrent/ConcurrentSkipListMap"
                        | "java/util/Collections$SingletonMap"
                        | "java/util/Collections$EmptyMap"
                        | "java/util/ImmutableCollections$Map1"
                        | "java/util/ImmutableCollections$MapN"
                        | crate::runtime::gson_tree::TREE_MAP
                        | "com/google/common/collect/RegularImmutableMap"
                        | "com/google/common/collect/SingletonImmutableBiMap"
                        | "com/google/common/collect/RegularImmutableBiMap",
                    ) => {
                        if saw_unmodifiable {
                            items
                                .into_iter()
                                .map(|mut entry| {
                                    while let Some(inner) = self.host.unwrapped_view_entry(&entry) {
                                        entry = inner;
                                    }
                                    entry
                                })
                                .collect()
                        } else {
                            items
                        }
                    }
                    _ if items.is_empty() => items,
                    _ => return self.host.unknown_operand_call(r).map(Some),
                }
            }
        } else {
            items
        };
        // `toArray(IntFunction)` is `toArray(generator.apply(0))`
        // (`Collection`'s default): the generated array names the class.
        let target = match r.descriptor.as_str() {
            "()[Ljava/lang/Object;" => None,
            "([Ljava/lang/Object;)[Ljava/lang/Object;" => args.first().cloned(),
            _ => {
                let Some(generator) = args.first() else {
                    return Ok(None);
                };
                self.invoke_callback(generator, &[Value::Int(0)])?
            }
        };
        let class = match &target {
            None => "[Ljava/lang/Object;".to_owned(),
            Some(target) => match host_array::exact_class(target) {
                Some(class) => class.to_owned(),
                None => return Ok(None),
            },
        };
        // Each element is stored into a `T[]` (`array_store.rs`).
        // `ArrayList.toArray(a)` copies its `Object[]` with
        // `System.arraycopy`: into `a` itself, up to the first element that
        // does not fit, when `a` is large enough. Another collection's
        // message and partial writes are its own: counted.
        if let Some(component) = value_class::component_of_array_class(&class)
            && let Some(misfit) = self.first_misfit(&class, &component, &values)?
        {
            let array_list =
                crate::runtime::jar_object::packaged_object_class(receiver) == Some("java/util/ArrayList");
            let error = array_list
                .then(|| self.arraycopy_store_exception("java/lang/Object", &component))
                .flatten();
            let Some(error) = error else {
                return self.host.unknown_operand_call(r).map(Some);
            };
            if let Some(target) = &target
                && let Some(slots) = host_array::array_key(target)
                    .and_then(|key| self.array_data_mut(key))
                    .and_then(crate::runtime::array_data::ArrayData::refs_mut)
                && slots.len() >= values.len()
            {
                for (slot, value) in slots.iter_mut().zip(&values[..misfit]) {
                    *slot = value.clone();
                }
            }
            if let Some(key) = target.as_ref().and_then(host_array::array_key) {
                let key = key.to_owned();
                self.push_array_views(&key);
            }
            return Err(error);
        }
        // `toArray(T[] a)` fills `a` when it is large enough and nulls the
        // slot after the last element, as the JDK's `AbstractCollection` does;
        // otherwise it answers a new array of `a`'s class.
        if let Some(target) = target
            && let Some(slots) = host_array::array_key(&target)
                .and_then(|key| self.array_data_mut(key))
                .and_then(crate::runtime::array_data::ArrayData::refs_mut)
            && slots.len() >= values.len()
        {
            let length = values.len();
            for (slot, value) in slots.iter_mut().zip(values) {
                *slot = value;
            }
            if let Some(after) = slots.get_mut(length) {
                *after = Value::Ref(None);
            }
            if let Some(key) = host_array::array_key(&target) {
                let key = key.to_owned();
                self.push_array_views(&key);
            }
            return Ok(Some(target));
        }
        Ok(Some(self.new_array_value(&class, values)))
    }

    /// `Throwable.getStackTrace()` / `Thread.getStackTrace()` and the
    /// `StackTraceElement`s they hand out, from the interpreter's own jar
    /// frames, innermost first.
    ///
    /// Loggers name their caller from a fixed index (voxy's
    /// `new Throwable().getStackTrace()[2]`); the empty array the host
    /// answered made that an `ArrayIndexOutOfBoundsException`. A native run
    /// has no Java frames below the entrypoint, so frames past the jar's own
    /// are not invented. `Thread.getStackTrace` lists its own JDK frame
    /// first, as the JVM does. Line numbers are not tracked (`-1`, the JVM's
    /// "unknown"), and the file name is null; `toString`, which prints both,
    /// is counted (`host_jdk.rs`).
    fn invoke_stack_trace(&mut self, r: &MethodRef, receiver: Option<&Value>) -> Option<Value> {
        if r.owner == "java/lang/StackTraceElement" {
            let (class, method) = host_jdk::frame_parts(receiver?, HostKind::StackTraceElement)?;
            let binary = class.replace('/', ".");
            return Some(match (r.name.as_str(), r.descriptor.as_str()) {
                ("getClassName", "()Ljava/lang/String;") => Value::Ref(Some(binary)),
                ("getMethodName", "()Ljava/lang/String;") => Value::Ref(Some(method)),
                ("getLineNumber", "()I") => Value::Int(-1),
                ("getFileName" | "getModuleName" | "getModuleVersion", "()Ljava/lang/String;") => {
                    Value::Ref(None)
                }
                ("isNativeMethod", "()Z") => Value::Int(0),
                _ => return None,
            });
        }
        if r.name != "getStackTrace" || r.descriptor != "()[Ljava/lang/StackTraceElement;" {
            return None;
        }
        let thread = r.owner == "java/lang/Thread";
        // A jar class that declares its own `getStackTrace` keeps its body.
        if !thread
            && self
                .class(&r.owner)
                .is_some_and(|file| file.method(&r.name, &r.descriptor).is_some())
        {
            return None;
        }
        if !thread && !r.owner.starts_with("java/lang/") && self.class(&r.owner).is_none() {
            return None;
        }
        let mut frames = Vec::new();
        if thread {
            frames.push(stack_trace_element("java/lang/Thread", "getStackTrace"));
        }
        frames.extend(
            crate::runtime::stack_walk::snapshot()
                .iter()
                .map(|(class, method)| stack_trace_element(class, method)),
        );
        Some(self.new_array_value("[Ljava/lang/StackTraceElement;", frames))
    }

    /// `Paths.get(first, more...)` / `Path.of(first, more...)`: the parts
    /// joined with the separator, skipping empty ones, which is what the
    /// default filesystem's `getPath` does. The `String[]` is a runtime-owned
    /// array, so the host's single-argument model could not answer it and a
    /// null path reached the mod (emotecraft resolves its config folder from
    /// `Paths.get("")`).
    fn invoke_varargs_path(
        &mut self,
        r: &MethodRef,
        args: &[Value],
    ) -> Result<Option<Value>, NativeError> {
        if !matches!(
            (r.owner.as_str(), r.name.as_str()),
            ("java/nio/file/Paths", "get") | ("java/nio/file/Path", "of")
        ) || r.descriptor != "(Ljava/lang/String;[Ljava/lang/String;)Ljava/nio/file/Path;"
        {
            return Ok(None);
        }
        let first = match args.first() {
            Some(Value::Ref(Some(text))) => text.clone(),
            _ => {
                return Err(NativeError::UncaughtException {
                    class: "java/lang/NullPointerException".into(),
                    message: None,
                    frame: None,
                });
            }
        };
        let more = match args.get(1) {
            Some(value @ Value::Host(_)) => self.array(value)?.into_owned(),
            _ => Vec::new(),
        };
        let mut parts = vec![first];
        for part in more {
            match part {
                Value::Ref(Some(text)) => parts.push(text),
                _ => {
                    return Err(NativeError::UncaughtException {
                        class: "java/lang/NullPointerException".into(),
                        message: None,
                        frame: None,
                    });
                }
            }
        }
        if !parts.iter().all(|part| host_path::encodable(part)) {
            self.host.unknown_operand_call(r)?;
        }
        // `UnixFileSystem.getPath`: `first`, then each non-empty part after
        // a `/` (none before the first text); `path_value` normalizes.
        let mut joined = String::new();
        for part in parts.iter().filter(|part| !part.is_empty()) {
            if !joined.is_empty() {
                joined.push('/');
            }
            joined.push_str(part);
        }
        Ok(Some(path_value(&joined)))
    }

    /// Whether `owner` (a jar class or interface) inherits an abstract
    /// declaration of `name descriptor` from one of its superinterfaces.
    ///
    /// `invokeinterface IWriter.getExtension()` names an interface that only
    /// extends `ISerializer`, which declares the method abstract. The JVM's
    /// method resolution searches the superinterfaces, so the call is a
    /// virtual dispatch on the receiver; without this the walk stopped at
    /// `Object` and the host answered a neutral null for a body the receiver
    /// ships. The search is breadth first and bounded by
    /// [`MAX_SUPERCLASS_WALK`] interfaces.
    pub(super) fn inherits_abstract(&self, owner: &str, name: &str, descriptor: &str) -> bool {
        let mut queue = std::collections::VecDeque::new();
        let mut current = owner.to_owned();
        for _ in 0..MAX_SUPERCLASS_WALK {
            let Some(file) = self.class(&current) else {
                break;
            };
            queue.extend(file.interface_names());
            if file.super_name.is_empty() || file.super_name == current {
                break;
            }
            current = file.super_name.clone();
        }
        let mut seen = std::collections::BTreeSet::new();
        while let Some(interface) = queue.pop_front() {
            if seen.len() >= MAX_SUPERCLASS_WALK {
                break;
            }
            if !seen.insert(interface.clone()) {
                continue;
            }
            let Some(file) = self.class(&interface) else {
                continue;
            };
            if let Some(method) = file.method(name, descriptor) {
                return method.code.is_none() && !method.is_static();
            }
            queue.extend(file.interface_names());
        }
        false
    }

    /// `Files.exists`/`isDirectory`/`isRegularFile`/`list`/`walk` under a
    /// mod container's root (`ModContainer.getRootPaths()`), answered from the
    /// running jar's own class entries.
    ///
    /// A real Fabric root is the jar's zip filesystem, and config scanners
    /// walk it to find their own classes (voxy lists `me/cortex/voxy/**` for
    /// config types). The native runtime never opens the jar file again, so
    /// the class table it already parsed is the listing. The root names the
    /// container by id only; a path under another mod's root that also matches
    /// the running jar's packages is answered from the running jar, which no
    /// real mod relies on. A path no own class sits under falls through to the
    /// virtual file table unchanged.
    pub(super) fn jar_root_files(
        &mut self,
        r: &MethodRef,
        path: &str,
        class: &str,
        method: &str,
    ) -> Result<Option<Value>, NativeError> {
        let Some(after) = path.strip_prefix(MOD_ROOT_PREFIX) else {
            return Ok(None);
        };
        let (root_id, rest) = after.split_once('/').unwrap_or((after, ""));
        if root_id.is_empty() {
            return Ok(None);
        }
        let rest = rest.trim_matches('/');
        // The root itself is also a name under the mods folder
        // (`getModsDir().resolve("x.jar")`), so only a path inside it is
        // answered here.
        if rest.is_empty() {
            return Ok(None);
        }
        let entries = self
            .classes
            .keys()
            .map(|name| format!("{name}.class"))
            .collect::<Vec<_>>();
        let under = |entry: &str| entry.starts_with(&format!("{rest}/"));
        let is_file = entries.iter().any(|entry| entry == rest);
        let is_directory = entries.iter().any(|entry| under(entry));
        if !is_file && !is_directory {
            return Ok(None);
        }
        let root = format!("{MOD_ROOT_PREFIX}{root_id}");
        let full = |relative: &str| format!("{root}/{relative}");
        let descriptor = r.descriptor.as_str();
        if !descriptor.starts_with("(Ljava/nio/file/Path;") {
            return Ok(None);
        }
        Ok(Some(match r.name.as_str() {
            "exists" => Value::Int(1),
            "notExists" => Value::Int(0),
            "isDirectory" => Value::Int(i32::from(is_directory)),
            "isRegularFile" => Value::Int(i32::from(is_file)),
            "isReadable" => Value::Int(1),
            "list" | "walk" if descriptor.ends_with(")Ljava/util/stream/Stream;") => {
                // `list` yields the direct children, `walk` the start path
                // and every descendant, directories included, in sorted order.
                // The root itself is never answered here (see above).
                let mut found = std::collections::BTreeSet::new();
                for entry in entries.iter().filter(|entry| under(entry)) {
                    let relative = &entry[rest.len() + 1..];
                    let parts = relative.split('/').collect::<Vec<_>>();
                    let depth = if r.name == "list" { 1 } else { parts.len() };
                    for end in 1..=depth.min(parts.len()) {
                        let child = parts[..end].join("/");
                        found.insert(format!("{rest}/{child}"));
                    }
                    if found.len() > crate::runtime::jdk_model::MAX_SPLITERATOR_ELEMENTS {
                        return Err(NativeError::Metadata(format!(
                            "Files.{} under {path} holds more than {} entries",
                            r.name,
                            crate::runtime::jdk_model::MAX_SPLITERATOR_ELEMENTS
                        )));
                    }
                }
                let mut values = Vec::with_capacity(found.len() + 1);
                if r.name == "walk" {
                    values.push(path_value(&full(rest)));
                }
                values.extend(found.iter().map(|relative| path_value(&full(relative))));
                // `spliteratorUnknownSize` over the directory iterator: not
                // `SIZED` (never `mark_sized`).
                self.new_stream(class, method, values)
            }
            _ => return Ok(None),
        }))
    }
}

/// Whether `Class.forName` finds `internal` in the JDK the game runs on.
///
/// Feature probes load a JDK class by name and branch on the
/// `ClassNotFoundException` (DazzleConf asks for `java.lang.Module` to decide
/// whether the module system exists). The game requires Java 25, so the
/// `java.*` and `javax.*` packages are present; a probe for a JDK-internal
/// package (`sun.*`, `jdk.internal.*`) keeps the not-found answer, as a
/// mod's class loader would see it without `--add-opens`.
pub(super) fn jdk_class_exists(internal: &str) -> bool {
    (internal.starts_with("java/") || internal.starts_with("javax/"))
        && !internal.is_empty()
        && internal.split('/').all(|part| {
            !part.is_empty()
                && part
                    .chars()
                    .all(|c| c.is_alphanumeric() || c == '$' || c == '_')
        })
}

/// `toString()` on a box the runtime keeps as a primitive value, typed as
/// `Object` or `Number` at the call site: `Double.toString`/`Long.toString`/
/// `Integer.toString` of the value. The host answered the text `null`.
fn unboxed_to_string(r: &MethodRef, receiver: Option<&Value>) -> Option<Value> {
    if r.name != "toString"
        || r.descriptor != "()Ljava/lang/String;"
        || !matches!(
            r.owner.as_str(),
            "java/lang/Object" | "java/lang/Number" | "java/lang/Comparable"
        )
    {
        return None;
    }
    Some(Value::Ref(Some(match receiver? {
        Value::Float(number) => format_java_float(*number),
        Value::Long(number) => number.to_string(),
        Value::Int(number) => number.to_string(),
        _ => return None,
    })))
}

fn java_map_entry_set() -> MethodRef {
    MethodRef {
        owner: "java/util/Map".into(),
        name: "entrySet".into(),
        descriptor: "()Ljava/util/Set;".into(),
    }
}

/// One boxed answer unboxed to `descriptor`, with fastutil's default return
/// value (zero, `false`) for null.
fn unbox_primitive(descriptor: &str, value: &Value) -> Value {
    match descriptor {
        "J" => Value::Long(boxed_long(value).unwrap_or(0)),
        "D" | "F" => Value::Float(boxed_float(value).unwrap_or(0.0)),
        "Z" => Value::Int(i32::from(boxed_boolean(value).unwrap_or(false))),
        "I" | "S" | "B" | "C" => Value::Int(boxed_integer(value).unwrap_or(0)),
        _ => value.clone(),
    }
}

/// The one fastutil map class whose host table is modelled exactly enough to answer its entry set's
/// iterator (`invoke_fastutil_entry_iterator`).
pub(crate) const LINKED_OBJECT2BOOLEAN_MAP: &str =
    "it/unimi/dsi/fastutil/objects/Object2BooleanLinkedOpenHashMap";

/// Whether `value`'s class is `class` itself, not a subclass of it.
fn is_class(value: &Value, class: &str) -> bool {
    crate::runtime::expect_ref(value).and_then(|marker| crate::runtime::jar_object::marker_class(marker))
        == Some(class)
}

/// Whether `value` is an object of a JDK or fastutil class, whose contents the
/// host holds in full.
fn is_library_object(value: &Value) -> bool {
    crate::runtime::expect_ref(value)
        .and_then(|marker| crate::runtime::jar_object::marker_class(marker))
        .is_some_and(|class| class.starts_with("java/") || class.starts_with("it/unimi/"))
}

/// The first word of a class name's side: `Int` of `IntArrayList`.
fn first_word(side: &str) -> &str {
    side.char_indices()
        .skip(1)
        .find(|(_, letter)| letter.is_ascii_uppercase())
        .map_or(side, |(end, _)| &side[..end])
}

/// [`fastutil_holds`] for an entry of a map a constructor copies, which may
/// also be what a method ref returned: that is held unboxed, a `boolean`,
/// `byte`, `short` or `char` as an `int` in its range and a `float` as a
/// `double` it can hold. The elements of a set or list are printed, so their
/// copy does not take these.
fn fastutil_map_holds(side: &str, element: &Value) -> bool {
    let unboxed = match (first_word(side), element) {
        ("Boolean", Value::Int(number)) => matches!(number, 0 | 1),
        ("Byte", Value::Int(number)) => i8::try_from(*number).is_ok(),
        ("Short", Value::Int(number)) => i16::try_from(*number).is_ok(),
        ("Char", Value::Int(number)) => u16::try_from(*number).is_ok(),
        ("Float", Value::Float(number)) => number.is_nan() || f64::from(*number as f32) == *number,
        _ => false,
    };
    unboxed || fastutil_holds(side, element)
}

/// Whether fastutil holds `element` as it is where a class name says `side`:
/// the start of a collection's (`IntArrayList`), or of either side of a map's
/// (`Int2ObjectOpenHashMap`). A primitive side takes only its own box, and no
/// `null`; `Object` and `Reference` take anything.
fn fastutil_holds(side: &str, element: &Value) -> bool {
    let element = &*crate::runtime::boxed::canonical(element);
    match first_word(side) {
        "Int" => matches!(element, Value::Int(_)),
        "Long" => matches!(element, Value::Long(_)),
        "Double" => matches!(element, Value::Float(_)),
        "Float" => matches!(element, Value::Boxed(Boxed::Float(_))),
        "Short" => matches!(element, Value::Boxed(Boxed::Short(_))),
        "Byte" => matches!(element, Value::Boxed(Boxed::Byte(_))),
        "Char" => matches!(element, Value::Boxed(Boxed::Character(_))),
        "Boolean" => matches!(element, Value::Boxed(Boxed::Boolean(_))),
        _ => true,
    }
}
/// The `java.util` collection kind (`map`, `list`, `set`) a fastutil
/// collection class implements, from its name; a fastutil iterator, function
/// or comparator is none of them.
pub(crate) fn fastutil_kind(class: &str) -> Option<&'static str> {
    let name = class.strip_prefix("it/unimi/dsi/fastutil/")?;
    let simple = name.rsplit('/').next().unwrap_or(name);
    // Nested entry, view and iterator types (`Object2IntMap$Entry`) are not
    // collections themselves.
    if simple.contains('$') {
        return None;
    }
    if simple.ends_with("Map") {
        Some("map")
    } else if simple.ends_with("List") {
        Some("list")
    } else if simple.ends_with("Set") {
        Some("set")
    } else {
        None
    }
}

/// `instanceof` for the fastutil collections the game ships
/// (`Object2IntOpenHashMap`, `IntArrayList`, `ObjectOpenHashSet`...). Every
/// fastutil map implements `java.util.Map`, every list `java.util.List` and
/// every set `java.util.Set`, boxed for primitive keys; the kind is in the
/// class name.
pub(crate) fn fastutil_instance_of(class: &str, wanted: &str) -> bool {
    let Some(kind) = fastutil_kind(class) else {
        return false;
    };
    let supertypes: &[&str] = match kind {
        "map" => &[
            "java/util/Map",
            "java/util/AbstractMap",
            "java/io/Serializable",
            "java/lang/Cloneable",
        ],
        "list" => &[
            "java/util/List",
            "java/util/Collection",
            "java/lang/Iterable",
            "java/util/SequencedCollection",
            "java/util/RandomAccess",
            "java/io/Serializable",
            "java/lang/Cloneable",
        ],
        _ => &[
            "java/util/Set",
            "java/util/Collection",
            "java/lang/Iterable",
            "java/io/Serializable",
            "java/lang/Cloneable",
        ],
    };
    class == wanted || supertypes.contains(&wanted)
}

/// `instanceof` on a box the runtime keeps as a primitive value.
///
/// The operand of `instanceof` is always a reference, so a `Float` value there
/// is a boxed `Double` (or `Float`), a `Long` a boxed `Long` and an `Int` a
/// boxed `Integer`; the boxing calls answer these unboxed (`Double.valueOf`).
/// A `float` box stores an already-rounded value, so `Float` is claimed only
/// for a value a `float` holds exactly. DazzleConf's number serialiser asks
/// `value instanceof Number` on a `@DefaultDouble` and reported the default
/// as null.
pub(super) fn unboxed_instance_of(value: &Value, wanted: &str) -> bool {
    let shared = matches!(
        wanted,
        "java/lang/Object"
            | "java/lang/Number"
            | "java/lang/Comparable"
            | "java/io/Serializable"
            | "java/lang/constant/Constable"
            | "java/lang/constant/ConstantDesc"
    );
    match value {
        // A `Float` is a `Boxed::Float`; a bare floating-point value is a
        // `Double`.
        Value::Float(_) => shared || wanted == "java/lang/Double",
        Value::Long(_) => shared || wanted == "java/lang/Long",
        Value::Int(_) => shared || wanted == "java/lang/Integer",
        Value::Boxed(boxed) => crate::runtime::jdk_model::class_instance_of(boxed.class(), wanted),
        // A host handle is `library_instance_of`'s (it needs the hierarchy).
        Value::Host(_) => false,
        _ => false,
    }
}

/// Filter streams one read forwards through before the chain is treated as
/// malformed; a real stack of wrappers is two or three deep.
const MAX_FILTER_CHAIN: usize = 16;

/// The class markers of the primitive types and `void`.
const PRIMITIVE_CLASSES: &[&str] = &[
    "boolean", "byte", "char", "short", "int", "long", "float", "double", "void",
];

fn stack_trace_element(class: &str, method: &str) -> Value {
    host_jdk::frame_value(HostKind::StackTraceElement, class, method)
}

/// Where `ModContainer.getRootPaths()` puts each mod's root in the virtual
/// filesystem.
pub(super) const MOD_ROOT_PREFIX: &str = "/horizon/mods/";
