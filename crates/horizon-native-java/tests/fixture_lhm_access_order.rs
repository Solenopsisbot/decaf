//! Java 25 oracle for access-order `LinkedHashMap` touches and map-backed sets.
//!
//! Accessing an existing node moves it to the linked-list tail and increments
//! `modCount` only when it was not already the tail.

#[path = "support/javac_fixture.rs"]
mod javac_fixture;

use horizon_native_java::StdHost;
use javac_fixture::Fixture;

const PROBE: &str = r##"package demo;

import java.util.*;

public final class Probe {
    static LinkedHashMap<String,Integer> map() {
        LinkedHashMap<String,Integer> m = new LinkedHashMap<>(16, .75f, true);
        m.put("a", 1); m.put("b", 2); m.put("c", 3); return m;
    }
    static String removeIf(boolean linked) {
        Map<String,Boolean> m = linked ? new LinkedHashMap<>() : new HashMap<>();
        Set<String> s = Collections.newSetFromMap(m); s.add("b"); s.add("a");
        StringBuilder log = new StringBuilder();
        boolean changed = s.removeIf(x -> { log.append(x); return false; });
        return log + "|" + changed + "|" + s;
    }
    public static String getOrder() { var m=map(); m.get("a"); return m.toString(); }
    public static String getOrDefaultOrder() { var m=map(); m.getOrDefault("a", 9); return m.toString(); }
    public static String putIfAbsentOrder() { var m=map(); m.putIfAbsent("a", 9); return m.toString(); }
    public static String replaceOrder() { var m=map(); m.replace("a", 9); return m.toString(); }
    public static String replaceMismatchOrder() { var m=map(); m.replace("a", 8, 9); return m.toString(); }
    public static String iterGet() {
        var m=map(); StringBuilder b=new StringBuilder();
        try { for(String k:m.keySet()) { b.append(k); if(k.equals("a")) m.get("b"); } b.append("no"); }
        catch(ConcurrentModificationException e) { b.append("CME"); }
        return b+"|"+m;
    }
    public static String entryIterGet() {
        var m=map(); StringBuilder b=new StringBuilder();
        try { for(var e:m.entrySet()) { b.append(e.getKey()); if(e.getKey().equals("a")) m.get("b"); } b.append("no"); }
        catch(ConcurrentModificationException e) { b.append("CME"); }
        return b+"|"+m;
    }
    public static String computeNestedGet() {
        var m=map();
        try { Integer r=m.compute("a",(k,v)->m.get("b")+v); return "no CME "+r+"|"+m; }
        catch(ConcurrentModificationException e) { return "CME|"+m; }
    }
    public static String computeIfPresentNestedGet() {
        var m=map();
        try { Integer r=m.computeIfPresent("a",(k,v)->m.get("b")+v); return "no CME "+r+"|"+m; }
        catch(ConcurrentModificationException e) { return "CME|"+m; }
    }
    public static String mergeNestedGet() {
        var m=map();
        try { Integer r=m.merge("a",4,(x,y)->m.get("b")+x+y); return "no CME "+r+"|"+m; }
        catch(ConcurrentModificationException e) { return "CME|"+m; }
    }
    public static String computeIfAbsentNestedGet() {
        var m=map();
        try { m.computeIfAbsent("z",k->m.get("a")); return "ok|"+m.size()+"|"+m; }
        catch(ConcurrentModificationException e) { return "CME|"+m.size()+"|"+m; }
    }
    public static String computeIfAbsentExisting() {
        var m=map();
        try { Integer r=m.computeIfAbsent("a",k->9); return "ok "+r+"|"+m; }
        catch(ConcurrentModificationException e) { return "CME|"+m; }
    }
    public static String computeIfPresentTail() {
        var m=map();
        try { Integer r=m.computeIfPresent("c",(k,v)->v+1); return "ok "+r+"|"+m; }
        catch(ConcurrentModificationException e) { return "CME|"+m; }
    }
    public static String forEachNestedGet() {
        var m=map(); StringBuilder b=new StringBuilder();
        try { m.forEach((k,v)->{ b.append(k); if(k.equals("a")) m.get("b"); }); return b+"|ok|"+m; }
        catch(ConcurrentModificationException e) { return b+"|CME|"+m; }
    }
    public static String setHashRemoveIf() { return removeIf(false); }
    public static String setLinkedRemoveIf() { return removeIf(true); }
}
"##;

const JAVA25: &str = include_str!("fixtures/lhm_access_order/java25.txt");

fn fixture() -> Fixture {
    Fixture::build("lhm-access-order", &[("demo/Probe.java", PROBE)])
}

fn expected(name: &str) -> &str {
    JAVA25
        .lines()
        .find_map(|line| line.strip_prefix(name)?.strip_prefix('='))
        .unwrap_or_else(|| panic!("missing oracle line {name}"))
}

#[test]
fn access_order_moves_and_fail_fast_checks_match_jdk_25() {
    let fixture = fixture();
    for method in [
        "getOrder",
        "getOrDefaultOrder",
        "putIfAbsentOrder",
        "replaceOrder",
        "replaceMismatchOrder",
        "iterGet",
        "entryIterGet",
        "computeNestedGet",
        "computeIfPresentNestedGet",
        "mergeNestedGet",
        "computeIfAbsentNestedGet",
        "computeIfAbsentExisting",
        "computeIfPresentTail",
        "forEachNestedGet",
    ] {
        let mut host = fixture.jar.seed_host(StdHost::new());
        assert_eq!(
            fixture.text_on(&mut host, method),
            expected(method),
            "{method}"
        );
        assert_eq!(
            host.unknown_host_call_count(),
            0,
            "{method}: {:?}",
            host.unknown_host_calls()
        );
    }
}

#[test]
fn set_from_map_remove_if_uses_backing_map_order() {
    let fixture = fixture();
    for method in ["setHashRemoveIf", "setLinkedRemoveIf"] {
        let mut host = fixture.jar.seed_host(StdHost::new());
        assert_eq!(
            fixture.text_on(&mut host, method),
            expected(method),
            "{method}"
        );
        assert_eq!(
            host.unknown_host_call_count(),
            0,
            "{method}: {:?}",
            host.unknown_host_calls()
        );
    }
}
