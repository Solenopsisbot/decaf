//! Diagnostic module compiled into a private copy of the runtime by ownership.py.
//! Count requested bytes released by disjoint owners, after the last RSS sample.
use super::{ClassFile, Cp, NativeJar, StdHost};
use std::{
    alloc::{GlobalAlloc, Layout, System},
    collections::BTreeMap,
    mem::{size_of, take},
    sync::{
        Arc,
        atomic::{AtomicUsize, Ordering::Relaxed},
    },
};

struct Counting;
#[global_allocator]
static ALLOC: Counting = Counting;
static LIVE: AtomicUsize = AtomicUsize::new(0);

// SAFETY: all requests, layouts and pointers pass unchanged to the system allocator.
// The counter uses no memory allocation and only counts successful operations.
unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        let p = unsafe { System.alloc(layout) };
        if !p.is_null() {
            LIVE.fetch_add(layout.size(), Relaxed);
        }
        p
    }
    unsafe fn alloc_zeroed(&self, layout: Layout) -> *mut u8 {
        let p = unsafe { System.alloc_zeroed(layout) };
        if !p.is_null() {
            LIVE.fetch_add(layout.size(), Relaxed);
        }
        p
    }
    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        LIVE.fetch_sub(layout.size(), Relaxed);
        unsafe {
            System.dealloc(ptr, layout);
        }
    }
    unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, new: usize) -> *mut u8 {
        let p = unsafe { System.realloc(ptr, layout, new) };
        if !p.is_null() {
            LIVE.fetch_add(new.wrapping_sub(layout.size()), Relaxed);
        }
        p
    }
}

fn live() -> usize {
    LIVE.load(Relaxed)
}

fn release<T>(value: T) -> usize {
    let before = live();
    drop(value);
    before - live()
}

#[derive(Default)]
struct Classes {
    slots: usize,
    unused_slots: usize,
    utf8: usize,
    raw: usize,
    methods: usize,
    other: usize,
}

impl Classes {
    fn drain(&mut self, map: &mut BTreeMap<String, ClassFile>) {
        for class in map.values_mut() {
            let slots = class.pool.capacity() * size_of::<Cp>();
            self.slots += slots;
            self.unused_slots += slots - class.pool.len() * size_of::<Cp>();
            self.utf8 += release(take(&mut class.pool)) - slots;
            self.raw += release(take(&mut class.raw));
            self.methods += release(take(&mut class.methods));
        }
        self.other += release(take(map));
    }

    fn print(&self, name: &str) {
        println!(
            "{name}\tcp_slots={}\tcp_utf8={}\traw={}\tmethods={}\tother={}",
            self.slots, self.utf8, self.raw, self.methods, self.other
        );
        println!("{name}_unused_pool_capacity\tbytes={}", self.unused_slots);
    }
}

pub fn finish(mut jars: Vec<(NativeJar, bool)>, mut host: StdHost) {
    let start = live();
    let mut roots = Classes::default();
    let mut root_resources = 0;
    let mut runtime_caches = 0;
    for (jar, _) in &mut jars {
        roots.drain(&mut jar.classes);
        let mut caches = jar.meta_cache.runtime_caches.write().unwrap();
        runtime_caches += release(take(&mut *caches));
        root_resources +=
            release(take(&mut jar.resource_bytes)) + release(take(&mut jar.resources));
    }
    let root_other = release(jars);
    let linked = Arc::clone(&host.linked_classes);
    let history = release(take(&mut host.calls))
        + release(take(&mut host.invocations))
        + release(take(&mut host.posted_events));
    let before = live();
    drop(take(&mut host.heap));
    let heap = before - live();
    let host_resources = release(take(&mut host.resources))
        + release(take(&mut host.resource_bytes))
        + release(take(&mut host.primary_data_layer));
    let host_other = release(host);
    let before = live();
    let mut linked = Arc::try_unwrap(linked)
        .ok()
        .expect("outstanding linked class table owner");
    let arc_allocation = before - live();
    let mut links = Classes::default();
    links.drain(&mut linked.classes);
    let linked_resources =
        release(take(&mut linked.resources)) + release(take(&mut linked.data_layers));
    let linked_other = arc_allocation + release(linked);
    let end = live();
    roots.print("owned_roots");
    links.print("owned_linked");
    println!(
        "owned\tstart={start}\tend={end}\troot_resources={root_resources}\troot_other={root_other}\truntime_caches={runtime_caches}\thistory={history}\theap={heap}\thost_resources={host_resources}\thost_other={host_other}\tlinked_resources={linked_resources}\tlinked_other={linked_other}"
    );
}
