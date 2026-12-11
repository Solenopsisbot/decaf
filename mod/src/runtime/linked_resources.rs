//! A linked jar's resources, found by `Class.getResourceAsStream` and
//! `getResource` the way a JVM class path finds them.
//!
//! A JVM's class loader looks a resource up across every jar on the class
//! path, the running jar first and then the others in order, and the first jar
//! that holds the name answers. The host used to answer only the running jar's
//! own resources, so a linked library reading its bundled defaults got `null`:
//! Forge Config API Port's `ForgeConfigApiPortConfig.loadFrom` does
//! `Objects.requireNonNull(getClass().getResourceAsStream("/forgeconfigapiport.toml"))`
//! and failed with an NPE in every Fabric jar that links it.
//!
//! The linked table keeps each linked jar's resources (the bytes `NativeJar`
//! already bounds: 4 MiB a resource, 32 MiB a jar) under the first jar that
//! names them, as it keeps classes. The running jar's own resources still
//! answer first.

use super::*;

impl LinkedClassTable {
    /// Keep `jar`'s resources whose names no earlier jar in the table took (for classpath lookup),
    /// and record `jar`'s `data/` resources with its Fabric metadata for pack-ordered recipe/tag loading.
    /// When `use_jar_markers` is set (called from [`StdHost::link_jar`]), `jar.resources`'s exact
    /// markers (`jar-resource/...`, `module-info.class`, custom markers) are preserved so `StdHost`
    /// does not need its own duplicate copy of every linked jar's resource maps.
    pub(crate) fn link_resources_with_markers(
        &mut self,
        id: &str,
        jar: &NativeJar,
        use_jar_markers: bool,
    ) {
        self.bump_cache_id();
        let mut data_layer = BTreeMap::new();
        // Both `jar.resources` and `jar.resource_bytes` are sorted `BTreeMap`s. Walking them
        // in lockstep finds marker-only entries and pairs each payload entry with its marker
        // in O(N) without repeated `contains_key` / `get` lookups.
        let mut res_iter = jar.resources.iter().peekable();
        let mut bytes_iter = jar.resource_bytes.iter().peekable();
        loop {
            match (res_iter.peek(), bytes_iter.peek()) {
                (Some(&(r_name, r_marker)), Some(&(b_name, _))) if r_name < b_name => {
                    if use_jar_markers && !self.has_resource(r_name.as_str()) {
                        self.marker_only_resources
                            .entry(r_name.clone())
                            .or_insert_with(|| r_marker.clone());
                    }
                    res_iter.next();
                }
                (Some(&(r_name, r_marker)), None) => {
                    if use_jar_markers && !self.has_resource(r_name.as_str()) {
                        self.marker_only_resources
                            .entry(r_name.clone())
                            .or_insert_with(|| r_marker.clone());
                    }
                    res_iter.next();
                }
                (r_peek, Some(&(name, bytes))) => {
                    let matched_marker = if let Some(&(r_name, r_marker)) = r_peek
                        && r_name == name
                    {
                        res_iter.next();
                        Some(r_marker)
                    } else {
                        None
                    };
                    bytes_iter.next();
                    let is_class = name.ends_with(".class");
                    if !is_class && !jar.data_namespaces_unknown && name.starts_with("data/") {
                        data_layer.insert(name.clone(), bytes.clone());
                    }
                    if !use_jar_markers && is_class {
                        continue;
                    }
                    if !self.has_resource(name.as_str()) {
                        let marker = if !self.marker_only_resources.is_empty() {
                            self.marker_only_resources.remove(name.as_str())
                        } else {
                            None
                        }
                        .or_else(|| use_jar_markers.then_some(matched_marker).flatten().cloned())
                        .unwrap_or_else(|| format!("resource-bytes/{name}"));
                        self.resources
                            .insert(Arc::from(name.as_str()), (marker, bytes.clone()));
                    }
                }
                (None, None) => break,
            }
        }
        if !data_layer.is_empty() || !jar.data_namespaces.is_empty() || jar.data_namespaces_unknown
        {
            let fabric_doc = jar
                .resource_bytes
                .get("fabric.mod.json")
                .and_then(|bytes| crate::runtime::fabric_json::fabric_mod_json(bytes).ok());
            let fabric_mod_id = jar.fabric_id.clone().or_else(|| {
                fabric_doc
                    .as_ref()
                    .and_then(|doc| doc.get("id"))
                    .and_then(serde_json::Value::as_str)
                    .map(str::to_owned)
            });
            let resource_load_order = fabric_doc
                .as_ref()
                .and_then(|doc| doc.get("custom"))
                .and_then(|custom| custom.get("fabric:resource_load_order"))
                .cloned();
            self.data_layers.push(crate::runtime::pack_order::JarDataLayer {
                link_id: id.to_owned(),
                fabric_mod_id,
                resource_load_order,
                data_namespaces: if jar.data_namespaces_unknown {
                    BTreeSet::new()
                } else {
                    jar.data_namespaces.clone()
                },
                data_namespaces_unknown: jar.data_namespaces_unknown,
                resources: crate::runtime::pack_order::DataLayerResources::Map(data_layer),
            });
        }
    }

    fn has_resource(&self, name: &str) -> bool {
        self.resources.contains_key(name)
            || self
                .compact_resources
                .as_ref()
                .is_some_and(|compact| compact.contains_key(name))
    }

    /// The marker of a resource a linked jar holds. It does not touch the bytes: a lookup
    /// (`getResource`, a stream's existence check) must not read a disk-backed payload back
    /// (lazyjars) or inflate a deflated one; [`Self::resource_payload`] is for a read.
    pub(crate) fn resource_marker(&self, name: &str) -> Option<&str> {
        self.resources
            .get(name)
            .map(|(marker, _)| marker.as_str())
            .or_else(|| {
                self.compact_resources
                    .as_ref()
                    .and_then(|compact| compact.marker(name))
            })
            .or_else(|| self.marker_only_resources.get(name).map(String::as_str))
    }

    /// The shared payload of a resource a linked jar holds.
    pub(crate) fn resource_payload(&self, name: &str) -> Option<ResourceBytes> {
        self.resources
            .get(name)
            .map(|(_, bytes)| bytes.clone())
            .or_else(|| {
                self.compact_resources
                    .as_ref()
                    .and_then(|compact| compact.payload(name))
            })
    }

    /// All resource names held by linked jars.
    pub(crate) fn resource_names(&self) -> impl Iterator<Item = &str> {
        self.resources
            .keys()
            .map(Arc::as_ref)
            .chain(
                self.compact_resources
                    .iter()
                    .flat_map(crate::runtime::compact_linked::CompactLinkedResources::names),
            )
            .chain(self.marker_only_resources.keys().map(String::as_str))
    }

    /// Per-jar `data/` resource layers across all linked/nested jars.
    pub(crate) fn data_layers(&self) -> &[crate::runtime::pack_order::JarDataLayer] {
        &self.data_layers
    }

    /// Remove any linked/nested data layer owned by `mod_id` when Fabric replaces an older nested
    /// container with a newer or top-level container.
    pub(crate) fn remove_fabric_data_layer(&mut self, mod_id: &str) {
        self.data_layers
            .retain(|layer| layer.fabric_mod_id.as_deref() != Some(mod_id));
    }

    /// Total `data/` entries across all linked jar layers (used for cache invalidation).
    pub(crate) fn data_layer_entry_count(&self) -> usize {
        self.data_layers
            .iter()
            .map(|layer| {
                layer.resources.len()
                    + layer.data_namespaces.len()
                    + usize::from(layer.data_namespaces_unknown)
            })
            .sum()
    }
}
