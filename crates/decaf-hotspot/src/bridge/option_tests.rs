//! `new OptionInstance(.., noTooltip(), .., BOOLEAN_VALUES, ..)` in a client entrypoint (Crawl's
//! `CrawlClient.<clinit>`): both counted arguments may be stored, and no other may be passed.
use super::*;

const OPTION: &str = "net/minecraft/client/OptionInstance";
const INIT: &str = "(Ljava/lang/String;Lnet/minecraft/client/OptionInstance$TooltipSupplier;Lnet/minecraft/client/OptionInstance$CaptionBasedToString;Lnet/minecraft/client/OptionInstance$ValueSet;Ljava/lang/Object;Lnet/minecraft/client/OptionInstance$ValueUpdateListener;)V";

fn member(name: &str, descriptor: &str) -> MethodRef {
    MethodRef {
        owner: OPTION.into(),
        name: name.into(),
        descriptor: descriptor.into(),
    }
}

fn object(key: &str) -> Value {
    Value::Host(HostRef::new(HostKind::JarObject, key))
}

#[test]
fn an_option_built_in_an_entrypoint_stores_its_counted_arguments() {
    let mut state = State::new(StdHost::with_counted_history(), Facts::default())
        .with_routes([RouteSpec {
            kind: RouteKind::Virtual,
            member: member("<init>", INIT),
        }])
        .unwrap();
    let route = Arc::clone(state.route(0).unwrap());
    // As the shim allocates it.
    let option = object("net/minecraft/client/OptionInstance#01");
    let tooltip = member(
        "noTooltip",
        "()Lnet/minecraft/client/OptionInstance$TooltipSupplier;",
    );
    let values = member(
        "BOOLEAN_VALUES",
        "Lnet/minecraft/client/OptionInstance$Enum;",
    );
    let args = [
        Value::Ref(Some("key.crawl".into())),
        placeholder_value(&tooltip),
        object("demo/Text#02"),
        placeholder_value(&values),
        Value::Boxed(Boxed::Boolean(false)),
        object("demo/Listener#03"),
    ];
    // Outside the entrypoints both stay refused.
    let early = state.backend.dispatch(&route, Some(&option), &args, &[]);
    assert!(early.is_err());
    state.backend.host().begin_client_entrypoints();
    let before = state.backend.host().unknown_host_call_count();
    let made = state.backend.dispatch(&route, Some(&option), &args, &[]);
    assert!(matches!(made, Ok(Value::Void)));
    assert_eq!(state.backend.host().unknown_host_call_count(), before);
    // Any other counted argument is still a use.
    let mut other = args.clone();
    other[5] = placeholder_value(&tooltip);
    let other = state.backend.dispatch(&route, Some(&option), &other, &[]);
    assert!(other.is_err());
}
