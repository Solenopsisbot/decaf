//! Full-universe operations require independently captured completeness facts.
//! Sparse collections may still hold verified known constants of a partial
//! model. Unknown members and unknown observations count and taint their results.

use super::*;

enum EnumUniverse {
    Exact(Vec<Value>),
    Partial(Vec<Value>),
    NotEnum,
    Unknown,
}

const NULL_ENUM_CLASS: &str =
    "Cannot invoke \"java.lang.Class.getEnumConstantsShared()\" because \"klass\" is null";

impl<H: Host> Runtime<'_, H> {
    fn enum_collection_null(
        &mut self,
        r: &MethodRef,
        receiver: Option<&Value>,
        message: &str,
    ) -> Result<Value, NativeError> {
        // Without operand provenance a null after a counted call may be its
        // placeholder, not a Java null. Do not manufacture a Java exception.
        if self.host.unknown_call_count() != 0 {
            return match receiver {
                Some(receiver) => self.count_and_taint_collection(r, receiver),
                None => self.counted_enum_result(r),
            };
        }
        Err(NativeError::UncaughtException {
            class: "java/lang/NullPointerException".into(),
            message: Some(message.to_owned()),
            frame: None,
        })
    }

    #[inline(never)]
    fn enum_universe(&mut self, class: &str) -> Result<EnumUniverse, NativeError> {
        if let Some(file) = self.class(class).cloned() {
            if file.super_name != "java/lang/Enum" {
                return Ok(EnumUniverse::NotEnum);
            }
            self.ensure_initialized(class)?;
            let before = self.host.unknown_call_count();
            let values = match self.invoke(class, "values", &format!("()[L{class};"), None, &[]) {
                Ok(array) => array,
                Err(NativeError::UncaughtException { .. } | NativeError::MissingMethod(_)) => {
                    return Ok(EnumUniverse::Unknown);
                }
                Err(error) => return Err(error),
            };
            if self.host.unknown_call_count() != before {
                return Ok(EnumUniverse::Unknown);
            }
            return Ok(self
                .owned_array(&values)
                .map(|values| EnumUniverse::Exact(values.into_owned()))
                .unwrap_or(EnumUniverse::Unknown));
        }

        if let Some(values) = crate::runtime::host_jdk_constant::enum_values(class) {
            return Ok(EnumUniverse::Exact(values));
        }
        if class == crate::runtime::host_path::FML_PATHS_CLASS {
            return Ok(EnumUniverse::Partial(
                crate::runtime::enum_universes_263::FML_PATH_MEMBERS
                    .iter()
                    .map(|name| crate::runtime::host_path::fml_path_value(name))
                    .collect(),
            ));
        }
        // The values() model is not a completeness authority. Check its named
        // inventory against a separate real-jar capture before trusting it.
        let expected = if class.starts_with("net/minecraft/") {
            let Some(expected) = crate::runtime::enum_universes_263::game_constants(class) else {
                return Ok(EnumUniverse::Unknown);
            };
            let model = crate::runtime::game_enum_constants(class)
                .or_else(|| crate::runtime::entity_registration::enum_constant_names(class))
                .or_else(|| crate::runtime::vanilla_values::enum_constant_names(class));
            if model != Some(expected) {
                return Ok(EnumUniverse::Unknown);
            }
            Some(expected.len())
        } else {
            // Independently captured JDK / loader inventories (their model
            // modules cite the API/version). No arbitrary successful values()
            // implementation can opt a new class into this boundary.
            match class {
                "java/nio/file/StandardOpenOption" => Some(10),
                "java/nio/file/LinkOption" => Some(1),
                "java/nio/file/StandardCopyOption" => Some(3),
                "java/util/stream/Collector$Characteristics" => Some(3),
                "org/slf4j/event/Level" => Some(5),
                "net/fabricmc/loader/api/metadata/ModOrigin$Kind" => Some(3),
                "net/fabricmc/loader/api/metadata/ModEnvironment" => Some(3),
                "net/fabricmc/loader/api/metadata/CustomValue$CvType" => Some(6),
                "net/fabricmc/api/EnvType" => Some(2),
                "net/neoforged/fml/config/ModConfig$Type" => Some(4),
                _ => None,
            }
        };
        if let Some(expected) = expected {
            let values = MethodRef {
                owner: class.to_owned(),
                name: "values".into(),
                descriptor: format!("()[L{class};"),
            };
            let before = self.host.unknown_call_count();
            if let Some(array) = self.invoke_game_enum_values(&values) {
                if self.host.unknown_call_count() != before {
                    return Ok(EnumUniverse::Unknown);
                }
                return Ok(self
                    .owned_array(&array)
                    .filter(|values| values.len() == expected)
                    .map(|values| EnumUniverse::Exact(values.into_owned()))
                    .unwrap_or(EnumUniverse::Unknown));
            }
        }
        if crate::runtime::jvm_dispatch::jdk_skeleton_proves_not_enum(class) {
            Ok(EnumUniverse::NotEnum)
        } else {
            Ok(EnumUniverse::Unknown)
        }
    }

    // A jar constant can have a constant-specific subclass; Enum.getDeclaringClass
    // walks back to the enum itself. Host handles supply their own class, and
    // legacy enum markers are accepted only for captured game/loader constants.
    fn enum_value_class(&self, value: &Value) -> Option<String> {
        if let Some(class) = crate::runtime::jar_object::object_class(value) {
            let declaring = self.enum_declaring_class(class);
            if self
                .class(&declaring)
                .is_some_and(|file| file.super_name == "java/lang/Enum")
            {
                return Some(declaring);
            }
            return Some(class.to_owned());
        }
        if let Value::Host(handle) = value {
            return handle.class().map(str::to_owned);
        }
        let marker = expect_ref(value)?;
        let class = marker.strip_prefix("enum/")?.rsplit_once('/')?.0;
        (crate::runtime::game_enum_constants(class).is_some()
            || crate::runtime::fabric_mods::enum_constants(class).is_some())
        .then(|| class.to_owned())
    }

    fn enum_type_field(&self, marker: &str, field: &str) -> Option<String> {
        match self.fields.get(&format!("{marker}|{field}"))? {
            Value::Ref(Some(class)) => Some(class.clone()),
            value => host_class::class_name(value).map(str::to_owned),
        }
    }

    pub(crate) fn enum_map_knows_key(
        &mut self,
        map: &Value,
        key: &Value,
    ) -> Result<Option<bool>, NativeError> {
        let Some(class) = crate::runtime::jar_object::object_key(map)
            .and_then(|marker| self.enum_type_field(marker, "enum-map-type"))
        else {
            return Ok(None);
        };
        let members = match self.enum_universe(&class)? {
            EnumUniverse::Exact(values) | EnumUniverse::Partial(values) => values,
            _ => return Ok(Some(false)),
        };
        Ok(Some(members.contains(key)))
    }

    fn make_enum_set(&mut self, class: &str, values: Vec<Value>) -> Option<Value> {
        let set = self.host.make_collection("java/util/EnumSet", values)?;
        if let Some(marker) = crate::runtime::jar_object::object_key(&set) {
            self.fields.insert(
                format!("{marker}|enum-set-type"),
                Value::Ref(Some(class.to_owned())),
            );
        }
        Some(set)
    }

    pub(crate) fn counted_enum_result(&mut self, r: &MethodRef) -> Result<Value, NativeError> {
        let value = self.host.unknown_operand_call(r)?;
        let value = if matches!(value, Value::Ref(None)) {
            self.host
                .make_collection("java/util/EnumSet", Vec::new())
                .unwrap_or(value)
        } else {
            value
        };
        self.mark_collection_uncertain(&value);
        Ok(value)
    }

    fn enum_set_from_values(
        &mut self,
        r: &MethodRef,
        class: &str,
        universe: &[Value],
        values: &[Value],
    ) -> Result<Value, NativeError> {
        // Missing constants, foreign values and counted null placeholders do not
        // establish a universe. Leave their failure details at the counted boundary.
        if values.iter().any(|value| !universe.contains(value)) {
            return self.counted_enum_result(r);
        }
        let ordered = universe
            .iter()
            .filter(|candidate| values.iter().any(|value| value == *candidate))
            .cloned()
            .collect();
        self.make_enum_set(class, ordered)
            .ok_or_else(|| NativeError::UnknownHostCall(r.clone()))
    }

    #[inline(never)]
    pub(crate) fn invoke_enum_collections(
        &mut self,
        r: &MethodRef,
        receiver: Option<&Value>,
        args: &[Value],
    ) -> Result<Option<Value>, NativeError> {
        // RegularEnumSet/JumboEnumSet.typeCheck is part of the public
        // Collection contract: null is NPE and a constant from another enum
        // is CCE. The host's generic collection row cannot enforce that
        // element type, so enforce it at the model boundary before add.
        if let Some(receiver) = receiver
            && matches!(
                r.name.as_str(),
                "add" | "addAll" | "retainAll" | "removeAll" | "removeIf"
            )
            && let Some(marker) = crate::runtime::jar_object::object_key(receiver)
            && marker.starts_with("java/util/EnumSet#")
            && let Some(Value::Ref(Some(enum_class))) =
                self.fields.get(&format!("{marker}|enum-set-type")).cloned()
        {
            // The bulk mutators need the exact Regular/Jumbo bit-vector
            // paths to enforce their element type. Keep them COUNTED until
            // those paths are modelled; never let the generic host list
            // silently accept a foreign enum.
            if r.name == "addAll" {
                if self.collection_uncertain(receiver) {
                    return self.count_and_taint_collection(r, receiver).map(Some);
                }
                let Some(source) = args.first() else {
                    return self.count_and_taint_collection(r, receiver).map(Some);
                };
                let typed_source = crate::runtime::jar_object::object_key(source)
                    .and_then(|marker| self.enum_type_field(marker, "enum-set-type"))
                    .is_some();
                if !typed_source || self.collection_uncertain(source) {
                    return self.count_and_taint_collection(r, receiver).map(Some);
                }
                let universe = match self.enum_universe(&enum_class)? {
                    EnumUniverse::Exact(values) | EnumUniverse::Partial(values) => values,
                    _ => return self.count_and_taint_collection(r, receiver).map(Some),
                };
                let (Some(mut values), Some(incoming)) = (
                    self.host.mutable_collection_values(receiver),
                    self.host.mutable_collection_values(source),
                ) else {
                    return self.count_and_taint_collection(r, receiver).map(Some);
                };
                if incoming.iter().any(|value| !universe.contains(value)) {
                    return self.count_and_taint_collection(r, receiver).map(Some);
                }
                let old_len = values.len();
                for value in incoming {
                    if !values.contains(&value) {
                        values.push(value);
                    }
                }
                values.sort_by_key(|value| universe.iter().position(|constant| constant == value));
                let changed = values.len() != old_len;
                self.host.replace_mutable_collection(receiver, values);
                return Ok(Some(Value::Int(i32::from(changed))));
            }
            if matches!(
                r.name.as_str(),
                "addAll" | "retainAll" | "removeAll" | "removeIf"
            ) {
                return self.count_and_taint_collection(r, receiver).map(Some);
            }
            if r.name == "add" && r.descriptor == "(Ljava/lang/Object;)Z" {
                let element = args.first().unwrap_or(&Value::Ref(None));
                if matches!(element, Value::Ref(None)) {
                    return Err(NativeError::UncaughtException {
                        class: "java/lang/NullPointerException".into(),
                        message: None,
                        frame: None,
                    });
                }
                let Some(element_class) = self.enum_value_class(element) else {
                    return Err(NativeError::UncaughtException {
                        class: "java/lang/ClassCastException".into(),
                        message: Some(format!("class java.lang.Object != class {enum_class}")),
                        frame: None,
                    });
                };
                let valid = element_class == enum_class;
                if !valid {
                    return Err(NativeError::UncaughtException {
                        class: "java/lang/ClassCastException".into(),
                        message: Some(format!(
                            "class {} != class {}",
                            element_class.replace('/', "."),
                            enum_class.replace('/', ".")
                        )),
                        frame: None,
                    });
                }
                if self.collection_uncertain(receiver) {
                    return self.count_and_taint_collection(r, receiver).map(Some);
                }
                let universe = match self.enum_universe(&enum_class)? {
                    EnumUniverse::Exact(values) | EnumUniverse::Partial(values) => values,
                    _ => return self.count_and_taint_collection(r, receiver).map(Some),
                };
                let Some(mut values) = self.host.mutable_collection_values(receiver) else {
                    return self.count_and_taint_collection(r, receiver).map(Some);
                };
                if !universe.contains(element) {
                    return self.count_and_taint_collection(r, receiver).map(Some);
                }
                let changed = !values.contains(element);
                if changed {
                    values.push(element.clone());
                    values.sort_by_key(|value| {
                        universe.iter().position(|constant| constant == value)
                    });
                    self.host.replace_mutable_collection(receiver, values);
                }
                return Ok(Some(Value::Int(i32::from(changed))));
            }
        }
        if r.owner == "java/util/EnumMap" && r.name == "<init>" {
            let Some(receiver) = receiver else {
                return Ok(None);
            };
            if r.descriptor == "(Ljava/lang/Class;)V" {
                let Some(argument) = args.first() else {
                    return Ok(None);
                };
                let Some(class) = host_class::class_name(argument) else {
                    return self
                        .enum_collection_null(r, Some(receiver), NULL_ENUM_CLASS)
                        .map(Some);
                };
                return Ok(Some(match self.enum_universe(class)? {
                    EnumUniverse::Exact(_) | EnumUniverse::Partial(_) => {
                        self.host.register_mutable_collection(receiver, "map");
                        if let Some(marker) = crate::runtime::jar_object::object_key(receiver) {
                            self.fields.insert(
                                format!("{marker}|enum-map-type"),
                                Value::Ref(Some(class.to_owned())),
                            );
                        }
                        Value::Void
                    }
                    EnumUniverse::NotEnum => {
                        return self.count_and_taint_collection(r, receiver).map(Some);
                    }
                    EnumUniverse::Unknown => {
                        let value = self.host.unknown_operand_call(r)?;
                        self.mark_collection_uncertain(receiver);
                        value
                    }
                }));
            }
            if matches!(
                r.descriptor.as_str(),
                "(Ljava/util/Map;)V" | "(Ljava/util/EnumMap;)V"
            ) {
                let Some(source) = args.first() else {
                    return Ok(None);
                };
                if matches!(source, Value::Ref(None)) {
                    let message = if r.descriptor == "(Ljava/util/EnumMap;)V" {
                        "Cannot read field \"keyType\" because \"m\" is null"
                    } else {
                        "Cannot invoke \"java.util.Map.isEmpty()\" because \"m\" is null"
                    };
                    return self
                        .enum_collection_null(r, Some(receiver), message)
                        .map(Some);
                }
                if self.collection_uncertain(source)
                    || crate::runtime::jar_object::object_class(source)
                        .is_some_and(|class| self.class(class).is_some())
                {
                    return self.count_and_taint_collection(r, receiver).map(Some);
                }
                let Some(source_values) = self.host.mutable_collection_values(source) else {
                    return self.count_and_taint_collection(r, receiver).map(Some);
                };
                let source_class = crate::runtime::jar_object::object_key(source)
                    .and_then(|marker| self.enum_type_field(marker, "enum-map-type"))
                    .or_else(|| {
                        source_values
                            .first()
                            .and_then(|value| self.enum_value_class(value))
                    });
                let Some(class) = source_class else {
                    let source_is_enum_map =
                        crate::runtime::jar_object::object_class(source) == Some("java/util/EnumMap");
                    if source_values.is_empty()
                        && r.descriptor == "(Ljava/util/Map;)V"
                        && !source_is_enum_map
                    {
                        return Err(NativeError::UncaughtException {
                            class: "java/lang/IllegalArgumentException".into(),
                            message: Some("Specified map is empty".into()),
                            frame: None,
                        });
                    }
                    let value = self.host.unknown_operand_call(r)?;
                    self.mark_collection_uncertain(receiver);
                    return Ok(Some(value));
                };
                return Ok(Some(match self.enum_universe(&class)? {
                    EnumUniverse::Exact(universe) | EnumUniverse::Partial(universe) => {
                        if source_values
                            .chunks(2)
                            .any(|pair| pair.len() != 2 || !universe.contains(&pair[0]))
                        {
                            return self.count_and_taint_collection(r, receiver).map(Some);
                        }
                        let mut pairs: Vec<_> = source_values
                            .as_chunks::<2>()
                            .0
                            .iter()
                            .map(|pair| pair.to_vec())
                            .collect();
                        pairs.sort_by_key(|pair| {
                            universe.iter().position(|constant| constant == &pair[0])
                        });
                        self.host.register_mutable_collection(receiver, "map");
                        self.host.replace_mutable_collection(
                            receiver,
                            pairs.into_iter().flatten().collect(),
                        );
                        if let Some(marker) = crate::runtime::jar_object::object_key(receiver) {
                            self.fields
                                .insert(format!("{marker}|enum-map-type"), Value::Ref(Some(class)));
                        }
                        Value::Void
                    }
                    EnumUniverse::NotEnum => {
                        return self.count_and_taint_collection(r, receiver).map(Some);
                    }
                    EnumUniverse::Unknown => {
                        let value = self.host.unknown_operand_call(r)?;
                        self.mark_collection_uncertain(receiver);
                        value
                    }
                }));
            }
            return Ok(None);
        }
        if r.owner != "java/util/EnumSet"
            || receiver.is_some()
            || !matches!(
                r.name.as_str(),
                "allOf" | "noneOf" | "of" | "range" | "copyOf" | "complementOf"
            )
        {
            return Ok(None);
        }
        let Some(argument) = args.first() else {
            return Ok(None);
        };
        if matches!(argument, Value::Ref(None)) {
            if !matches!(r.name.as_str(), "allOf" | "noneOf") {
                return Ok(Some(self.counted_enum_result(r)?));
            }
            return self
                .enum_collection_null(r, None, NULL_ENUM_CLASS)
                .map(Some);
        }
        let class_arg = || host_class::class_name(argument);
        let result = if matches!(r.name.as_str(), "allOf" | "noneOf")
            && r.descriptor == "(Ljava/lang/Class;)Ljava/util/EnumSet;"
        {
            let Some(class) = class_arg() else {
                return Ok(Some(self.counted_enum_result(r)?));
            };
            match self.enum_universe(class)? {
                EnumUniverse::Exact(values) => self
                    .make_enum_set(
                        class,
                        if r.name == "allOf" {
                            values
                        } else {
                            Vec::new()
                        },
                    )
                    .ok_or_else(|| NativeError::UnknownHostCall(r.clone()))?,
                EnumUniverse::NotEnum => {
                    return Err(NativeError::UncaughtException {
                        class: "java/lang/ClassCastException".into(),
                        message: Some(format!("class {} not an enum", class.replace('/', "."))),
                        frame: None,
                    });
                }
                EnumUniverse::Partial(_) if r.name == "noneOf" => self
                    .make_enum_set(class, Vec::new())
                    .ok_or_else(|| NativeError::UnknownHostCall(r.clone()))?,
                EnumUniverse::Partial(_) | EnumUniverse::Unknown => self.counted_enum_result(r)?,
            }
        } else if r.name == "range"
            && r.descriptor == "(Ljava/lang/Enum;Ljava/lang/Enum;)Ljava/util/EnumSet;"
        {
            let from = args.first().unwrap();
            let to = args.get(1).unwrap_or(&Value::Ref(None));
            let Some(class) = self.enum_value_class(from) else {
                return Ok(Some(self.counted_enum_result(r)?));
            };
            let universe = match self.enum_universe(&class)? {
                EnumUniverse::Exact(values) => values,
                EnumUniverse::Partial(_) | EnumUniverse::Unknown => {
                    return Ok(Some(self.counted_enum_result(r)?));
                }
                EnumUniverse::NotEnum => return Ok(Some(self.counted_enum_result(r)?)),
            };
            let (Some(start), Some(end)) = (
                universe.iter().position(|v| v == from),
                universe.iter().position(|v| v == to),
            ) else {
                return Ok(Some(self.counted_enum_result(r)?));
            };
            if start > end {
                let before = self.host.unknown_call_count();
                let from_text = self.java_text(from, "Ljava/lang/Object;", "enum-set", "range")?;
                let to_text = self.java_text(to, "Ljava/lang/Object;", "enum-set", "range")?;
                let (Some(from_text), Some(to_text)) = (from_text, to_text) else {
                    return Ok(Some(self.counted_enum_result(r)?));
                };
                if self.host.unknown_call_count() != before {
                    return Ok(Some(self.counted_enum_result(r)?));
                }
                return Err(NativeError::UncaughtException {
                    class: "java/lang/IllegalArgumentException".into(),
                    message: Some(format!("{from_text} > {to_text}")),
                    frame: None,
                });
            }
            self.make_enum_set(&class, universe[start..=end].to_vec())
                .ok_or_else(|| NativeError::UnknownHostCall(r.clone()))?
        } else if r.name == "complementOf"
            && r.descriptor == "(Ljava/util/EnumSet;)Ljava/util/EnumSet;"
        {
            let source = argument;
            let Some(marker) = crate::runtime::jar_object::object_key(source) else {
                return Ok(Some(self.counted_enum_result(r)?));
            };
            let Some(class) = self.enum_type_field(marker, "enum-set-type") else {
                return Ok(Some(self.counted_enum_result(r)?));
            };
            if self.collection_uncertain(source)
                || crate::runtime::jar_object::object_class(source)
                    .is_some_and(|class| self.class(class).is_some())
            {
                return Ok(Some(self.counted_enum_result(r)?));
            }
            let Some(values) = self.host.mutable_collection_values(source) else {
                return Ok(Some(self.counted_enum_result(r)?));
            };
            let universe = match self.enum_universe(&class)? {
                EnumUniverse::Exact(values) => values,
                _ => return Ok(Some(self.counted_enum_result(r)?)),
            };
            let complement = universe
                .into_iter()
                .filter(|value| !values.iter().any(|current| current == value))
                .collect();
            self.make_enum_set(&class, complement)
                .ok_or_else(|| NativeError::UnknownHostCall(r.clone()))?
        } else if r.name == "copyOf"
            && matches!(
                r.descriptor.as_str(),
                "(Ljava/util/Collection;)Ljava/util/EnumSet;"
                    | "(Ljava/util/EnumSet;)Ljava/util/EnumSet;"
            )
        {
            let source = argument;
            if self.collection_uncertain(source)
                || crate::runtime::jar_object::object_class(source)
                    .is_some_and(|class| self.class(class).is_some())
            {
                return Ok(Some(self.counted_enum_result(r)?));
            }
            let Some(values) = self.host.mutable_collection_values(source) else {
                return Ok(Some(self.counted_enum_result(r)?));
            };
            let source_class = crate::runtime::jar_object::object_key(source)
                .and_then(|marker| self.enum_type_field(marker, "enum-set-type"))
                .or_else(|| {
                    values
                        .first()
                        .and_then(|value| self.enum_value_class(value))
                });
            let Some(class) = source_class else {
                if values.is_empty()
                    && r.descriptor == "(Ljava/util/Collection;)Ljava/util/EnumSet;"
                {
                    return Err(NativeError::UncaughtException {
                        class: "java/lang/IllegalArgumentException".into(),
                        message: Some("Collection is empty".into()),
                        frame: None,
                    });
                }
                return Ok(Some(self.counted_enum_result(r)?));
            };
            let universe = match self.enum_universe(&class)? {
                EnumUniverse::Exact(values) | EnumUniverse::Partial(values) => values,
                EnumUniverse::Unknown => return Ok(Some(self.counted_enum_result(r)?)),
                EnumUniverse::NotEnum => return Ok(Some(self.counted_enum_result(r)?)),
            };
            self.enum_set_from_values(r, &class, &universe, &values)?
        } else if r.name == "of" && r.descriptor.contains("Ljava/util/EnumSet;") {
            let mut values = Vec::new();
            if let Some(first) = args.first() {
                values.push(first.clone());
            }
            if r.descriptor.contains("[Ljava/lang/Enum;") {
                let Some(array) = args.get(1).and_then(|value| self.owned_array(value)) else {
                    return Ok(Some(self.counted_enum_result(r)?));
                };
                values.extend(array.iter().cloned());
            } else {
                values.extend(args.iter().skip(1).cloned());
            }
            let Some(first) = values.first() else {
                return Ok(None);
            };
            let Some(class) = self.enum_value_class(first) else {
                return Ok(Some(self.counted_enum_result(r)?));
            };
            let universe = match self.enum_universe(&class)? {
                EnumUniverse::Exact(values) | EnumUniverse::Partial(values) => values,
                EnumUniverse::Unknown => return Ok(Some(self.counted_enum_result(r)?)),
                EnumUniverse::NotEnum => return Ok(Some(self.counted_enum_result(r)?)),
            };
            self.enum_set_from_values(r, &class, &universe, &values)?
        } else {
            return Ok(None);
        };
        Ok(Some(result))
    }
}
