//! `java.lang.reflect.Proxy` over interfaces the running jar (or a library
//! linked beside it) declares, and the `MethodHandle` subset a proxy's
//! handler uses to run an interface's default methods.
//!
//! Config libraries hand out their settings as proxies: DazzleConf builds one
//! `Proxy.newProxyInstance(loader, new Class[] {MainConfig.class}, handler)`
//! per config section, and every `config.someKey()` the mod calls later is a
//! call on the proxy. The JVM routes such a call to
//! `handler.invoke(proxy, method, args)` with a `Method` for the interface
//! method and the arguments boxed into an `Object[]` (null when there are
//! none); the handler's answer is unboxed to the method's return type. That
//! is what happens here: the `Method` is the same handle (`host_reflect.rs`)
//! the reflection surface hands out, so `getName`, `getDeclaringClass`,
//! `getReturnType` and `isDefault` answer from the class file.
//!
//! `Object`'s `equals`, `hashCode` and `toString` on a proxy also go to the
//! handler, with `java.lang.Object` as the declaring class, as on the JVM.
//!
//! Method handles: `MethodHandles.lookup()`/`publicLookup()`/
//! `privateLookupIn` (`Lookup` handles, `host_invoke.rs`), and
//! `Lookup.unreflect`/`unreflectSpecial`/`findStatic`/`findVirtual`/
//! `findConstructor` over jar classes, which hand out `method_handles.rs`'s
//! direct handles: those answer `bindTo`, `invokeWithArguments` and the rest.
//! A special handle runs the named class's own body (a default method on the
//! proxy), never a virtual override; a virtual one on a proxy goes to its
//! handler.

use super::*;

/// The class of every proxy object; markers are `jdk/proxy/$Proxy#<n>`.
const PROXY_CLASS: &str = "jdk/proxy/$Proxy";
/// Interfaces one proxy may implement; `newProxyInstance` itself refuses
/// more than 65535, a real config section names one.
const MAX_PROXY_INTERFACES: usize = 64;

/// The field descriptor of a class marker: a primitive's letter, an array
/// descriptor as is, `L...;` for anything else.
fn class_type_descriptor(name: &str) -> String {
    match name {
        "boolean" => "Z".into(),
        "byte" => "B".into(),
        "char" => "C".into(),
        "short" => "S".into(),
        "int" => "I".into(),
        "long" => "J".into(),
        "float" => "F".into(),
        "double" => "D".into(),
        "void" => "V".into(),
        array if array.starts_with('[') => array.to_owned(),
        other => format!("L{};", other.replace('.', "/")),
    }
}

fn proxy_field(marker: &str, name: &str) -> String {
    format!("{marker}|{PROXY_CLASS}#{name}")
}

pub(super) fn is_proxy(marker: &str) -> bool {
    marker
        .strip_prefix(PROXY_CLASS)
        .is_some_and(|rest| rest.starts_with('#'))
}

fn npe(message: Option<&str>) -> NativeError {
    NativeError::UncaughtException {
        class: "java/lang/NullPointerException".into(),
        message: message.map(str::to_owned),
        frame: None,
    }
}

/// `NoSuchMethodException` for a reserved method name rejected by Java's
/// `Lookup.checkMethodName` before member resolution.
fn illegal_lookup_name(name: &str) -> NativeError {
    NativeError::UncaughtException {
        class: "java/lang/NoSuchMethodException".into(),
        message: Some(format!("illegal method name: {name}")),
        frame: None,
    }
}

/// The invocation kind Java's `NoSuchMethodException` names: static lookups
/// use `invokeStatic`; virtual lookups use `invokeInterface` only when the
/// owner is known to be an interface.
fn lookup_kind(wanted_static: bool, interface: Option<bool>) -> Option<&'static str> {
    if wanted_static {
        return Some("Static");
    }
    match interface {
        Some(true) => Some("Interface"),
        Some(false) => Some("Virtual"),
        None => None,
    }
}

/// The Java 25 `NoSuchMethodException` message for a definite lookup miss,
/// including the method type and invocation kind. `None` when the message
/// cannot be produced exactly (for example a nested jar class whose simple
/// name is not readable here); callers count the lookup instead.
fn no_such_lookup_method(
    class: &str,
    name: &str,
    descriptor: &str,
    kind: &str,
) -> Option<NativeError> {
    lookup_method_failure(
        "java/lang/NoSuchMethodException",
        class,
        name,
        descriptor,
        kind,
    )
}

/// The Java 25 `IllegalAccessException` for a lookup that resolves to a member
/// of the wrong kind (a static/virtual mismatch or an `Object` instance method
/// found by `findStatic`). Its message uses the same "no such method" text as
/// the `NoSuchMethodException` miss.
fn illegal_access_lookup_method(
    class: &str,
    name: &str,
    descriptor: &str,
    kind: &str,
) -> Option<NativeError> {
    lookup_method_failure(
        "java/lang/IllegalAccessException",
        class,
        name,
        descriptor,
        kind,
    )
}

fn lookup_method_failure(
    error_class: &str,
    class: &str,
    name: &str,
    descriptor: &str,
    kind: &str,
) -> Option<NativeError> {
    let signature = host_invoke::method_type_text(descriptor)?;
    Some(NativeError::UncaughtException {
        class: error_class.into(),
        message: Some(format!(
            "no such method: {}.{name}{signature}/invoke{kind}",
            class.replace('/', ".")
        )),
        frame: None,
    })
}

/// The Java 25 `NoSuchMethodException` message for a definite constructor
/// miss, including the constructor type and invocation kind.
fn no_such_constructor(class: &str, descriptor: &str) -> Option<NativeError> {
    let signature = host_invoke::method_type_text(descriptor)?;
    Some(NativeError::UncaughtException {
        class: "java/lang/NoSuchMethodException".into(),
        message: Some(format!(
            "no such constructor: {}.<init>{signature}/newInvokeSpecial",
            class.replace('/', ".")
        )),
        frame: None,
    })
}

/// `java.lang.Object`'s 12 declared methods (JDK 25), as `(name, descriptor)`.
/// A virtual miss on a held class whose lookup type is one of these can resolve
/// on `Object`; a miss on any other name cannot.
const OBJECT_DECLARED_METHODS: &[(&str, &str)] = &[
    ("equals", "(Ljava/lang/Object;)Z"),
    ("toString", "()Ljava/lang/String;"),
    ("hashCode", "()I"),
    ("getClass", "()Ljava/lang/Class;"),
    ("notify", "()V"),
    ("notifyAll", "()V"),
    ("wait", "()V"),
    ("wait", "(J)V"),
    ("wait", "(JI)V"),
    ("clone", "()Ljava/lang/Object;"),
    ("finalize", "()V"),
    ("wait0", "(J)V"),
];

impl<H: Host> Runtime<'_, H> {
    /// Whether a lookup that misses on this held class would continue into a
    /// supertype or superinterface that is not held, or declares a matching
    /// method of its own (so the miss is not certain). Superinterfaces matter
    /// for both lookup kinds: static methods are not inherited from them, but
    /// a superinterface's non-static method still resolves during `findStatic`
    /// (and is rejected as the wrong kind), so an unheld superinterface may
    /// declare one.
    fn has_unheld_supertype(
        &self,
        file: &crate::runtime::ClassFile,
        wanted_static: bool,
        method_name: &str,
        descriptor: &str,
    ) -> bool {
        let mut pending: Vec<String> = Vec::new();
        if !file.super_name.is_empty() {
            pending.push(file.super_name.clone());
        }
        pending.extend(file.interfaces().iter().cloned());
        let mut seen = std::collections::HashSet::new();
        while let Some(super_name) = pending.pop() {
            if !seen.insert(super_name.clone()) {
                continue;
            }
            if let Some(parent) = self.class(&super_name) {
                let parent_is_interface = crate::runtime::jdk_model::class_access_flags(parent)
                    .is_some_and(|flags| flags & 0x0200 != 0);
                // A method declared on a held supertype may be the answer; the
                // bounded runtime cannot build that inherited handle, so count.
                // Static and private interface methods are not inherited.
                if parent.methods.iter().any(|method| {
                    method.name == method_name
                        && method.descriptor == descriptor
                        && (!parent_is_interface
                            || (!method.is_static() && method.access & 0x0002 == 0))
                }) {
                    return true;
                }
                if !parent.super_name.is_empty() {
                    pending.push(parent.super_name.clone());
                }
                pending.extend(parent.interfaces().iter().cloned());
            } else if super_name == "java/lang/Object" {
                // Object has no static methods. Its declared instance methods
                // are handled as the wrong kind by findStatic; for virtual
                // lookups they are the only names that can make the miss
                // uncertain. An interface owner resolves only Object's public
                // methods: protected clone/finalize and private wait0 are a
                // plain miss, not an uncertain inherited lookup.
                let interface = crate::runtime::jdk_model::class_access_flags(file)
                    .is_some_and(|flags| flags & 0x0200 != 0);
                if !wanted_static
                    && OBJECT_DECLARED_METHODS.iter().any(|(name, desc)| {
                        *name == method_name
                            && *desc == descriptor
                            && (!interface
                                || !matches!(method_name, "clone" | "finalize" | "wait0"))
                    })
                {
                    return true;
                }
            } else {
                // Any other supertype is not held, including host-modelled JDK
                // and game types whose class files are not in this jar.
                return true;
            }
        }
        false
    }

    /// Whether `Lookup` can definitely access `class`: a primitive type, a
    /// held class with `ACC_PUBLIC`, or an unheld JDK class proven public and
    /// exported. The generated `object_members` table holds every public
    /// non-interface class of an exported package; the explicit interface rows
    /// are all public exported interfaces. Any other class (a package-private
    /// JDK type, a game or library type) is not proven accessible, so callers
    /// count instead of guessing an error.
    fn lookup_target_is_accessible(&self, class: &str) -> bool {
        if crate::runtime::host_class::is_primitive(class) {
            return true;
        }
        if let Some(file) = self.class(class) {
            return crate::runtime::jdk_model::class_access_flags(file)
                .is_some_and(|flags| flags & 0x0001 != 0);
        }
        crate::runtime::jdk_closure::object_members(class).is_some()
            || crate::runtime::jdk_closure::class(class).is_some_and(|row| row.is_interface)
    }

    /// Whether a full-privilege lookup recorded on one held class can reach
    /// `class` through package access: a different class in the same runtime
    /// package (both held in this jar) is accessible through the lookup's
    /// `PACKAGE` mode, even when it is not the recorded lookup target.
    fn lookup_package_target_is_accessible(&self, value: &Value, class: &str) -> bool {
        let Some(target) = host_invoke::lookup_class(value) else {
            return false;
        };
        if self.class(class).is_none() || self.class(&target).is_none() {
            return false;
        }
        match (target.rsplit_once('/'), class.rsplit_once('/')) {
            (Some((target_package, _)), Some((class_package, _))) => {
                target_package == class_package
            }
            (None, None) => true,
            _ => false,
        }
    }

    /// The proxy and method-handle calls this module answers, or `None`.
    pub(super) fn invoke_reflect_proxy(
        &mut self,
        r: &MethodRef,
        receiver: Option<&Value>,
        args: &[Value],
    ) -> Result<Option<Value>, NativeError> {
        if let Some(marker) = receiver.and_then(expect_ref)
            && is_proxy(marker)
            && r.name != "<init>"
        {
            let marker = marker.clone();
            return self.invoke_on_proxy(&marker, r, args).map(Some);
        }
        match (r.owner.as_str(), r.name.as_str(), r.descriptor.as_str()) {
            (
                "java/lang/reflect/Proxy",
                "newProxyInstance",
                "(Ljava/lang/ClassLoader;[Ljava/lang/Class;Ljava/lang/reflect/InvocationHandler;)Ljava/lang/Object;",
            ) => self.new_proxy(args).map(Some),
            (
                "java/lang/reflect/Proxy",
                "getInvocationHandler",
                "(Ljava/lang/Object;)Ljava/lang/reflect/InvocationHandler;",
            ) => {
                let target = args.first().and_then(expect_ref).cloned();
                match target {
                    Some(marker) if is_proxy(&marker) => Ok(Some(
                        self.fields
                            .get(&proxy_field(&marker, "h"))
                            .cloned()
                            .unwrap_or(Value::Ref(None)),
                    )),
                    _ => Err(NativeError::UncaughtException {
                        class: "java/lang/IllegalArgumentException".into(),
                        message: Some("not a proxy instance".into()),
                        frame: None,
                    }),
                }
            }
            ("java/lang/reflect/Proxy", "isProxyClass", "(Ljava/lang/Class;)Z") => {
                Ok(Some(Value::Int(i32::from(
                    args.first()
                        .and_then(crate::runtime::host_class::class_name)
                        .is_some_and(|class| class == PROXY_CLASS),
                ))))
            }
            _ => self.invoke_method_handles(r, receiver, args),
        }
    }

    /// `Proxy.newProxyInstance`: a fresh proxy object remembering its
    /// interfaces and handler. Every interface must be one the class model
    /// holds, since only those can say which methods the proxy has.
    fn new_proxy(&mut self, args: &[Value]) -> Result<Value, NativeError> {
        let interfaces = match args.get(1) {
            Some(value @ Value::Host(_)) => self.array(value)?.into_owned(),
            _ => return Err(npe(Some("interfaces"))),
        };
        let handler = args.get(2).cloned().unwrap_or(Value::Ref(None));
        if matches!(handler, Value::Ref(None)) {
            return Err(npe(Some("h")));
        }
        if interfaces.len() > MAX_PROXY_INTERFACES {
            return Err(NativeError::Metadata(format!(
                "Proxy.newProxyInstance names {} interfaces; the bounded proxy takes at most {MAX_PROXY_INTERFACES}",
                interfaces.len()
            )));
        }
        let mut names = Vec::with_capacity(interfaces.len());
        for interface in &interfaces {
            let Some(name) = crate::runtime::host_class::class_name(interface) else {
                return Err(npe(None));
            };
            let name = name.replace('.', "/");
            let is_interface = self
                .class(&name)
                .and_then(crate::runtime::jdk_model::class_access_flags)
                .is_some_and(|flags| flags & 0x0200 != 0);
            if !is_interface && self.class(&name).is_some() {
                // The JVM refuses a class here.
                return Err(NativeError::UncaughtException {
                    class: "java/lang/IllegalArgumentException".into(),
                    message: Some(format!("{} is not an interface", name.replace('/', "."))),
                    frame: None,
                });
            }
            // An interface outside the class model (a JDK or game interface:
            // Architectury's `createLoop` proxies `Runnable`) has no method
            // table here, but the proxy needs none to exist: a call on it
            // names its own method, which `invoke_on_proxy` hands the handler.
            names.push(crate::runtime::host_class::class_value(&name));
        }
        let proxy = self.new_object(PROXY_CLASS);
        let marker = expect_ref(&proxy).cloned().unwrap_or_default();
        let list = self.new_array_value("[Ljava/lang/Class;", names);
        self.fields.insert(proxy_field(&marker, "interfaces"), list);
        self.fields.insert(proxy_field(&marker, "h"), handler);
        Ok(proxy)
    }

    /// The interfaces a proxy implements, in the order it was built with.
    fn proxy_interfaces(&self, marker: &str) -> Vec<String> {
        let Some(list) = self
            .fields
            .get(&proxy_field(marker, "interfaces"))
            .and_then(host_array::array_key)
        else {
            return Vec::new();
        };
        self.arrays
            .get(list)
            .map(|values| {
                values
                    .references()
                    .iter()
                    .filter_map(|value| crate::runtime::host_class::class_name(value).map(str::to_owned))
                    .collect()
            })
            .unwrap_or_default()
    }

    /// `proxy instanceof wanted`: one of its interfaces is (or extends)
    /// `wanted`, or `wanted` is `Proxy` or `Object`.
    pub(super) fn proxy_instance_of(&self, marker: &str, wanted: &str) -> bool {
        if !is_proxy(marker) {
            return false;
        }
        matches!(
            wanted,
            "java/lang/Object" | "java/lang/reflect/Proxy" | "java/io/Serializable"
        ) || self
            .proxy_interfaces(marker)
            .iter()
            .any(|interface| interface == wanted || self.interface_extends(interface, wanted))
    }

    /// The interface that declares `name descriptor` for a proxy: the first
    /// of its interfaces (or their superinterfaces) with that method.
    fn proxy_declaring_interface(
        &self,
        marker: &str,
        name: &str,
        descriptor: &str,
    ) -> Option<String> {
        let mut queue = std::collections::VecDeque::from(self.proxy_interfaces(marker));
        let mut seen = std::collections::BTreeSet::new();
        while let Some(interface) = queue.pop_front() {
            if seen.len() >= MAX_SUPERCLASS_WALK || !seen.insert(interface.clone()) {
                continue;
            }
            let Some(file) = self.class(&interface) else {
                continue;
            };
            if file
                .method(name, descriptor)
                .is_some_and(|method| !method.is_static())
            {
                return Some(interface);
            }
            queue.extend(file.interface_names());
        }
        None
    }

    /// Whether `declaring` is the interface the JDK's `Method` for a proxied
    /// `name`+`descriptor` reports as its declaring class. The JDK takes the
    /// first proxy interface, in the order `newProxyInstance` was given, whose
    /// `getMethods()` has the method; that is the interface itself when it
    /// declares the method, else one of its superinterfaces. Only the first
    /// case is decided here (and only when no earlier interface can have it),
    /// so a method inherited from a superinterface, or an interface the class
    /// model does not hold, is not.
    fn proxy_declaring_is_exact(
        &self,
        marker: &str,
        name: &str,
        descriptor: &str,
        declaring: &str,
    ) -> bool {
        for interface in self.proxy_interfaces(marker) {
            let Some(file) = self.class(&interface) else {
                return false;
            };
            if file
                .method(name, descriptor)
                .is_some_and(|method| !method.is_static())
            {
                return interface == declaring;
            }
            // Not declared here: no superinterface may have it either, or the
            // JDK would stop at this interface with a different class.
            let mut queue = std::collections::VecDeque::from(file.interface_names());
            let mut seen = std::collections::BTreeSet::new();
            while let Some(parent) = queue.pop_front() {
                if seen.len() >= MAX_SUPERCLASS_WALK {
                    return false;
                }
                if !seen.insert(parent.clone()) {
                    continue;
                }
                let Some(parent_file) = self.class(&parent) else {
                    return false;
                };
                if parent_file.method(name, descriptor).is_some() {
                    return false;
                }
                queue.extend(parent_file.interface_names());
            }
        }
        false
    }

    /// A call on a proxy: `handler.invoke(proxy, method, args)`.
    pub(super) fn invoke_on_proxy(
        &mut self,
        marker: &str,
        r: &MethodRef,
        args: &[Value],
    ) -> Result<Value, NativeError> {
        let object_method = matches!(
            (r.name.as_str(), r.descriptor.as_str()),
            ("equals", "(Ljava/lang/Object;)Z")
                | ("hashCode", "()I")
                | ("toString", "()Ljava/lang/String;")
        );
        // Whether `declaring` is the class the JDK's `Method` reports.
        let mut exact = true;
        let declaring = if object_method {
            "java/lang/Object".to_owned()
        } else {
            match self.proxy_declaring_interface(marker, &r.name, &r.descriptor) {
                Some(interface) => {
                    exact =
                        self.proxy_declaring_is_exact(marker, &r.name, &r.descriptor, &interface);
                    interface
                }
                // A call through an interface the class model does not hold
                // is that interface's own method.
                None if self.class(&r.owner).is_none()
                    && self.proxy_interfaces(marker).contains(&r.owner) =>
                {
                    exact = false;
                    r.owner.clone()
                }
                None if r.owner == "java/lang/Object" && r.name == "getClass" => {
                    return Ok(crate::runtime::host_class::class_value(PROXY_CLASS));
                }
                None => {
                    return Err(NativeError::MissingMethod(format!(
                        "proxy method {}#{}{}",
                        r.owner, r.name, r.descriptor
                    )));
                }
            }
        };
        let method = if exact {
            self.reflected_method(&declaring, &r.name, Some(&r.descriptor))
        } else {
            self.reflected_method_asked_on(&declaring, &r.name, Some(&r.descriptor))
        };
        // The JVM passes null, not an empty array, for a no-argument method.
        let parameters = descriptor_arguments(&r.descriptor);
        let arguments = if parameters.is_empty() {
            Value::Ref(None)
        } else {
            let mut boxed = Vec::with_capacity(args.len());
            for (parameter, value) in parameters.iter().zip(args) {
                boxed.push(self.box_primitive(parameter, value)?);
            }
            self.new_array_value("[Ljava/lang/Object;", boxed)
        };
        let handler = self
            .fields
            .get(&proxy_field(marker, "h"))
            .cloned()
            .unwrap_or(Value::Ref(None));
        // The proxy object itself (`jar_object.rs`).
        let call = [crate::runtime::jar_object::stored_value(marker), method, arguments];
        let answer = self.call_invocation_handler(&handler, &call)?;
        let result = return_desc(&r.descriptor);
        Ok(match result {
            "V" => Value::Void,
            "Z" | "B" | "C" | "S" | "I" | "J" | "F" | "D" => {
                if matches!(answer, Value::Ref(None)) {
                    // Unboxing the handler's null for a primitive return.
                    return Err(npe(None));
                }
                unbox_to(result, &answer)
            }
            _ => answer,
        })
    }

    /// Run `InvocationHandler.invoke` on a handler: a lambda through the
    /// callback path, a jar object through its own (or inherited) body.
    fn call_invocation_handler(
        &mut self,
        handler: &Value,
        call: &[Value],
    ) -> Result<Value, NativeError> {
        const INVOKE: &str =
            "(Ljava/lang/Object;Ljava/lang/reflect/Method;[Ljava/lang/Object;)Ljava/lang/Object;";
        let class = crate::runtime::jar_object::object_class(handler).map(str::to_owned);
        if let Some(class) = class
            && let Some((owner, true)) = self.member_owner(&class, "invoke", INVOKE)
        {
            return self.invoke(&owner, "invoke", INVOKE, Some(handler.clone()), call);
        }
        if let Some(value) = self.invoke_callback(handler, call)? {
            return Ok(value);
        }
        self.host.invoke_instance(
            &MethodRef {
                owner: "java/lang/reflect/InvocationHandler".into(),
                name: "invoke".into(),
                descriptor: INVOKE.into(),
            },
            handler,
            call,
        )
    }

    /// `MethodHandles.lookup()`, `privateLookupIn`, `Lookup.unreflect`/
    /// `unreflectSpecial`, the `find*` lookups over jar classes, and
    /// `Module.addReads` (which the JDK 11 default-method path calls first).
    fn invoke_method_handles(
        &mut self,
        r: &MethodRef,
        receiver: Option<&Value>,
        args: &[Value],
    ) -> Result<Option<Value>, NativeError> {
        match (r.owner.as_str(), r.name.as_str(), r.descriptor.as_str()) {
            // `Lookup` handles (`host_invoke.rs`): the caller of `lookup()` is
            // not recorded, nor the modes `in` keeps.
            ("java/lang/invoke/MethodHandles", "lookup", _) => Ok(Some(host_invoke::lookup(None))),
            ("java/lang/invoke/MethodHandles$Lookup", "in", _) => {
                Ok(Some(host_invoke::narrowed_lookup()))
            }
            ("java/lang/invoke/MethodHandles", "publicLookup", _) => {
                Ok(Some(host_invoke::public_lookup()))
            }
            // JDK 25's checks in order: a primitive or array target, then a
            // caller without full privilege, throw; a target the runtime
            // holds gets its full-privilege lookup; one outside the jars
            // (the JDK, the game) depends on the launch's modules: counted.
            (
                "java/lang/invoke/MethodHandles",
                "privateLookupIn",
                "(Ljava/lang/Class;Ljava/lang/invoke/MethodHandles$Lookup;)Ljava/lang/invoke/MethodHandles$Lookup;",
            ) => {
                let (Some(target), Some(caller)) = (args.first(), args.get(1)) else {
                    return Ok(None);
                };
                // Java 25's helpful messages, the caller read first.
                if matches!(caller, Value::Ref(None)) {
                    return Err(npe(Some(
                        "Cannot read field \"allowedModes\" because \"caller\" is null",
                    )));
                }
                if matches!(target, Value::Ref(None)) {
                    return Err(npe(Some(
                        "Cannot invoke \"java.lang.Class.isPrimitive()\" because \"targetClass\" is null",
                    )));
                }
                let Some(class) =
                    crate::runtime::host_class::class_name(target).map(|class| class.replace('.', "/"))
                else {
                    return self.host.unknown_operand_call(r).map(Some);
                };
                let illegal = |message: String| NativeError::UncaughtException {
                    class: "java/lang/IllegalArgumentException".into(),
                    message: Some(message),
                    frame: None,
                };
                if crate::runtime::host_class::is_primitive(&class) {
                    return Err(illegal(format!("{class} is a primitive class")));
                }
                if class.starts_with('[') {
                    return Err(illegal(format!(
                        "class {} is an array class",
                        class.replace('/', ".")
                    )));
                }
                match host_invoke::lookup_mode(caller) {
                    Some("public") => Err(NativeError::UncaughtException {
                        class: "java/lang/IllegalAccessException".into(),
                        message: Some("caller does not have PRIVATE and MODULE lookup mode".into()),
                        frame: None,
                    }),
                    Some("full") if self.class(&class).is_some() => {
                        Ok(Some(host_invoke::lookup(Some(&class))))
                    }
                    _ => self.host.unknown_operand_call(r).map(Some),
                }
            }
            ("java/lang/invoke/MethodHandles$Lookup", "unreflect" | "unreflectSpecial", _) => {
                let Some(method) = args.first().filter(|method| **method != Value::Ref(None))
                else {
                    return Err(npe(None));
                };
                // A direct handle (`method_handles.rs`) on a method the
                // runtime read from a class file; a lookup it could not
                // settle is counted.
                let Some(host_reflect::Member {
                    class,
                    name,
                    descriptor: Some(descriptor),
                    access: Some(access),
                    ..
                }) = host_reflect::method_of(method)
                else {
                    return Ok(None);
                };
                if r.name == "unreflectSpecial" {
                    // The receiver is typed as the special caller.
                    let Some(caller) = args
                        .get(1)
                        .and_then(crate::runtime::host_class::class_name)
                        .map(|caller| caller.replace('.', "/"))
                    else {
                        return Err(npe(None));
                    };
                    return Ok(Some(method_handles::special_handle(
                        &class,
                        &name,
                        &descriptor,
                        &caller,
                    )));
                }
                let kind = if access & 0x0008 != 0 {
                    "static"
                } else {
                    "virtual"
                };
                Ok(method_handles::direct_handle(
                    kind,
                    &class,
                    &name,
                    &descriptor,
                ))
            }
            // A lookup by name over the class model. A static or virtual
            // method the model holds becomes a handle; anything else is the
            // JDK's `NoSuchMethodException` (a caller probing `valueOf` on a
            // JDK type takes its fallback), since the bounded runtime cannot
            // bind a JDK method to a handle. A library type the runtime holds
            // no class file for (not a host-modelled type) has no method table
            // here, so the lookup is counted instead of reporting a miss.
            (
                "java/lang/invoke/MethodHandles$Lookup",
                "findStatic" | "findVirtual",
                "(Ljava/lang/Class;Ljava/lang/String;Ljava/lang/invoke/MethodType;)Ljava/lang/invoke/MethodHandle;",
            ) => {
                // `checkSymbolicClass(refc)` runs first: a null class is a
                // NullPointerException, and an opaque operand is counted.
                let class = match args.first() {
                    Some(Value::Ref(None)) | None => return Err(npe(None)),
                    Some(value) => match crate::runtime::host_class::class_name(value) {
                        Some(class) => class.replace('.', "/"),
                        None => return self.host.unknown_operand_call(r).map(Some),
                    },
                };
                // When the lookup modes or the target class are not proven
                // accessible, count the lookup instead of guessing
                // NullPointerException/NoSuchMethod; this check runs before
                // the MethodType and name checks.
                let lookup_mode = receiver.and_then(host_invoke::lookup_mode);
                let target_accessible = self.lookup_target_is_accessible(&class)
                    || (lookup_mode == Some("full")
                        && receiver.is_some_and(|value| {
                            host_invoke::lookup_has_target(value, &class)
                                || self.lookup_package_target_is_accessible(value, &class)
                        }));
                if !matches!(lookup_mode, Some("public" | "full")) || !target_accessible {
                    return self.host.unknown_operand_call(r).map(Some);
                }
                // `Objects.requireNonNull(type)` runs before the method name
                // is inspected; a null type is a NullPointerException.
                let Some(type_value) = args.get(2) else {
                    return Err(npe(None));
                };
                if matches!(type_value, Value::Ref(None)) {
                    return Err(npe(None));
                }
                let Some(descriptor) = host_invoke::method_type_of(type_value).map(str::to_owned)
                else {
                    // A non-null type we cannot read (an opaque operand): count.
                    return self.host.unknown_operand_call(r).map(Some);
                };
                // `checkMethodName`: a null name is a NullPointerException and
                // a reserved `<...>` name a NoSuchMethodException; an opaque
                // operand is counted.
                let name = match args.get(1) {
                    Some(Value::Ref(None)) | None => return Err(npe(None)),
                    Some(value) => match expect_ref(value) {
                        Some(name) => name.clone(),
                        None => return self.host.unknown_operand_call(r).map(Some),
                    },
                };
                if name.starts_with('<') {
                    // `Lookup.checkMethodName` rejects reserved names such as
                    // `<init>` and `<clinit>` before member resolution.
                    return Err(illegal_lookup_name(&name));
                }
                let wanted_static = r.name == "findStatic";
                let Some(file) = self.class(&class) else {
                    if !self.host.models_class(&class) {
                        // A library type (including primitives and arrays)
                        // whose method table the model does not hold: count
                        // the lookup rather than guess Java's answer.
                        return self.host.unknown_operand_call(r).map(Some);
                    }
                    let Some(kind) =
                        lookup_kind(wanted_static, crate::runtime::host_class::table_is_interface(&class))
                    else {
                        return self.host.unknown_operand_call(r).map(Some);
                    };
                    return no_such_lookup_method(&class, &name, &descriptor, kind)
                        .map(Err)
                        .unwrap_or_else(|| self.host.unknown_operand_call(r).map(Some));
                };
                let interface =
                    crate::runtime::jdk_model::class_access_flags(file).map(|flags| flags & 0x0200 != 0);
                let mut matching = false;
                let mut wrong_kind = false;
                for method in &file.methods {
                    if method.name == name && method.descriptor == descriptor {
                        if method.is_static() == wanted_static {
                            matching = true;
                            break;
                        }
                        wrong_kind = true;
                    }
                }
                if matching {
                    return Ok(method_handles::direct_handle(
                        if wanted_static { "static" } else { "virtual" },
                        &class,
                        &name,
                        &descriptor,
                    ));
                }
                // Java resolves the same-class member and rejects its kind
                // with IllegalAccessException carrying the "no such method"
                // text. `Object`'s instance methods do the same on findStatic,
                // but an interface owner only resolves Object's public methods:
                // protected clone/finalize and private wait0 are a plain miss
                // (NoSuchMethodException).
                let object_method_on_static = wanted_static
                    && OBJECT_DECLARED_METHODS
                        .iter()
                        .any(|(object_name, object_desc)| {
                            *object_name == name && *object_desc == descriptor
                        })
                    && (interface != Some(true)
                        || !matches!(name.as_str(), "clone" | "finalize" | "wait0"));
                if wrong_kind || object_method_on_static {
                    let Some(kind) = lookup_kind(wanted_static, interface) else {
                        return self.host.unknown_operand_call(r).map(Some);
                    };
                    return illegal_access_lookup_method(&class, &name, &descriptor, kind)
                        .map(Err)
                        .unwrap_or_else(|| self.host.unknown_operand_call(r).map(Some));
                }
                if self.has_unheld_supertype(file, wanted_static, &name, &descriptor) {
                    return self.host.unknown_operand_call(r).map(Some);
                }
                let Some(kind) = lookup_kind(wanted_static, interface) else {
                    return self.host.unknown_operand_call(r).map(Some);
                };
                no_such_lookup_method(&class, &name, &descriptor, kind)
                    .map(Err)
                    .unwrap_or_else(|| self.host.unknown_operand_call(r).map(Some))
            }
            (
                "java/lang/invoke/MethodHandles$Lookup",
                "findConstructor",
                "(Ljava/lang/Class;Ljava/lang/invoke/MethodType;)Ljava/lang/invoke/MethodHandle;",
            ) => {
                // A null class is a NullPointerException; an opaque operand is
                // counted instead of guessed.
                let class = match args.first() {
                    Some(Value::Ref(None)) | None => return Err(npe(None)),
                    Some(value) => match crate::runtime::host_class::class_name(value) {
                        Some(class) => class.replace('.', "/"),
                        None => return self.host.unknown_operand_call(r).map(Some),
                    },
                };
                // Java 25 rejects an array owner before inspecting the
                // method type, so `findConstructor(String[].class, null)` is a
                // NoSuchMethodException rather than a NullPointerException.
                if class.starts_with('[') {
                    return Err(NativeError::UncaughtException {
                        class: "java/lang/NoSuchMethodException".into(),
                        message: Some(format!(
                            "no constructor for array class: {}",
                            class.replace('/', ".")
                        )),
                        frame: None,
                    });
                }
                // Accessibility runs before inspecting the MethodType. Count
                // when the lookup modes or target class are not proven
                // accessible, instead of guessing NullPointerException or a
                // definite constructor miss.
                let lookup_mode = receiver.and_then(host_invoke::lookup_mode);
                let target_accessible = self.lookup_target_is_accessible(&class)
                    || (lookup_mode == Some("full")
                        && receiver.is_some_and(|value| {
                            host_invoke::lookup_has_target(value, &class)
                                || self.lookup_package_target_is_accessible(value, &class)
                        }));
                if !matches!(lookup_mode, Some("public" | "full")) || !target_accessible {
                    return self.host.unknown_operand_call(r).map(Some);
                }
                // A null constructor type is a NullPointerException before any
                // class or name check.
                if matches!(args.get(1), Some(Value::Ref(None))) {
                    return Err(npe(None));
                }
                let Some(descriptor) = args
                    .get(1)
                    .and_then(host_invoke::method_type_of)
                    .map(str::to_owned)
                else {
                    return self.host.unknown_operand_call(r).map(Some);
                };
                let Some(file) = self.class(&class) else {
                    if !self.host.models_class(&class) {
                        // A primitive type or library type whose constructor
                        // table the model does not hold: count the lookup.
                        // (Arrays already returned above.)
                        return self.host.unknown_operand_call(r).map(Some);
                    }
                    return no_such_constructor(&class, &descriptor)
                        .map(Err)
                        .unwrap_or_else(|| self.host.unknown_operand_call(r).map(Some));
                };
                let found = file.method("<init>", &descriptor).is_some();
                if found {
                    return Ok(method_handles::direct_handle(
                        "new",
                        &class,
                        "<init>",
                        &descriptor,
                    ));
                }
                no_such_constructor(&class, &descriptor)
                    .map(Err)
                    .unwrap_or_else(|| self.host.unknown_operand_call(r).map(Some))
            }
            // `MethodType.methodType(rtype, ptypes...)` as its descriptor, so a
            // lookup can match a method exactly.
            ("java/lang/invoke/MethodType", "methodType", descriptor)
                if descriptor.ends_with(")Ljava/lang/invoke/MethodType;") =>
            {
                let mut types = Vec::new();
                let declared = descriptor_arguments(descriptor);
                for (index, value) in args.iter().enumerate() {
                    // A null `Class[]` (`methodType(r, p0, (Class[]) null)`).
                    if matches!(value, Value::Ref(None))
                        && declared
                            .get(index)
                            .is_some_and(|parameter| parameter.starts_with('['))
                    {
                        return Err(npe(Some(
                            "Cannot read the array length because \"ptypes\" is null",
                        )));
                    }
                    match value {
                        array if self.owned_array(array).is_some() => {
                            types.extend(self.array(value)?.into_owned());
                        }
                        // `methodType(rtype, List<Class<?>>)`: its elements.
                        value if self.host_collection_kind(value).is_some() => {
                            types.extend(self.collection_elements(value)?);
                        }
                        // `methodType(rtype, MethodType)` and friends.
                        value if host_invoke::method_type_of(value).is_some() => {
                            return Ok(None);
                        }
                        other => types.push(other.clone()),
                    }
                }
                let Some((result, parameters)) = types.split_first() else {
                    return Ok(None);
                };
                // Java 25 interns the type by its hash first: a null return
                // type, then a null parameter, then a `void` one.
                let Some(result) = crate::runtime::host_class::class_name(result) else {
                    return Err(npe(Some(
                        "Cannot invoke \"Object.hashCode()\" because \"this.rtype\" is null",
                    )));
                };
                if parameters
                    .iter()
                    .any(|parameter| crate::runtime::host_class::class_name(parameter).is_none())
                {
                    return Err(npe(Some(
                        "Cannot invoke \"Object.hashCode()\" because \"ptype\" is null",
                    )));
                }
                let mut descriptor = String::from("(");
                for parameter in parameters {
                    let Some(name) = crate::runtime::host_class::class_name(parameter) else {
                        return Err(npe(None));
                    };
                    if name == "void" {
                        return Err(NativeError::UncaughtException {
                            class: "java/lang/IllegalArgumentException".into(),
                            message: Some("parameter type cannot be void".into()),
                            frame: None,
                        });
                    }
                    descriptor.push_str(&class_type_descriptor(name));
                }
                descriptor.push(')');
                descriptor.push_str(&class_type_descriptor(result));
                Ok(Some(host_invoke::method_type(&descriptor)))
            }
            ("java/lang/Module", "addReads", "(Ljava/lang/Module;)Ljava/lang/Module;") => {
                Ok(receiver.cloned())
            }
            _ => Ok(None),
        }
    }
}

/// One boxed handler answer as the primitive `descriptor` names.
fn unbox_to(descriptor: &str, value: &Value) -> Value {
    match descriptor {
        "J" => boxed_long(value).map_or_else(|| value.clone(), Value::Long),
        "F" | "D" => boxed_float(value).map_or_else(|| value.clone(), Value::Float),
        "Z" => {
            boxed_boolean(value).map_or_else(|| value.clone(), |flag| Value::Int(i32::from(flag)))
        }
        _ => boxed_integer(value).map_or_else(|| value.clone(), Value::Int),
    }
}
