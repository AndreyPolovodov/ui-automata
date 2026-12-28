/// Combined cache for anchor element handles and selector find results.
///
/// Owns four maps that share a common invalidation boundary:
///
/// - **`anchors`** — the named element handles resolved by `ShadowDom`
///   (one per registered anchor).
/// - **`children`** — results of previous `find_descendant` calls that have no
///   step parent, keyed by `(scope_name, selector_string)`.
/// - **`parents`** — the "step parent" of each cached child: the element from
///   which the final selector step was resolved.  Used for narrow
///   stale-re-resolution: instead of a full DFS from the anchor root we
///   re-run just the last step from the cached step parent, which is usually
///   an order of magnitude cheaper.
/// - **`containers`** — the parent of each container that selectors start from
///   (`[id=Toolbar]` in `>> [id=Toolbar] >> [id=Save]`), shared by all selectors
///   with the same first step.
///
/// Whenever an anchor handle is inserted or removed, everything found in that scope is
/// forgotten: a new anchor pointer means that descendants found earlier may be stale.
///
/// An anchor that is a window also shares `parents` and `containers` with the other anchors
/// of the same window, and they outlive the anchor. Subflows mount an anchor of their own on
/// the window they work in, so what one subflow found serves the next one.
/// See [`SelectorPath::names_place`](crate::SelectorPath::names_place) for what is shared.
use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};

use crate::Element;

// ── Node ID counter ───────────────────────────────────────────────────────────

static NEXT_NODE_ID: AtomicU64 = AtomicU64::new(1);

fn next_node_id() -> u64 {
    NEXT_NODE_ID.fetch_add(1, Ordering::Relaxed)
}

// ── Liveness check ────────────────────────────────────────────────────────────

/// An element is live if it is still attached to the UIA tree.
/// Two checks combined — both must pass:
///   1. `is_visible()` (`is_offscreen()`) returns `Err` for destroyed UIA elements.
///   2. `has_parent()` returns `false` for detached elements (dismissed dialogs);
///      root windows always have the desktop as parent so they pass this check.
/// For mocks, `kill()` makes `is_visible()` return `Err` and `has_parent()` false.
pub(crate) fn is_live<E: Element>(el: &E) -> bool {
    el.is_visible().is_ok() && el.has_parent()
}

/// Whether an element found earlier can still be searched in.
///
/// A view taken out of the window may answer like a live one, but it is not on the screen.
pub(crate) fn is_shown<E: Element>(el: &E) -> bool {
    matches!(el.is_visible(), Ok(true)) && el.has_parent()
}

// ── CachedNode ────────────────────────────────────────────────────────────────

pub(crate) struct CachedNode<E> {
    pub element: E,
    /// Unique ID assigned at insertion. Used only for trace log messages.
    pub id: u64,
}

// ── NodeCache ─────────────────────────────────────────────────────────────────

pub(crate) struct NodeCache<E: Element> {
    /// Named anchor handles, one per registered anchor.
    anchors: HashMap<String, CachedNode<E>>,
    /// Cached results of `find_descendant` without a step-parent, keyed by scope → selector_string.
    /// Cleared automatically on any anchor insert or remove for that scope.
    children: HashMap<String, HashMap<String, E>>,
    /// Step-parent of each element found, keyed by scope or window → selector_string.
    parents: HashMap<String, HashMap<String, E>>,
    /// Parent of each container, keyed by scope → first selector step.
    containers: HashMap<String, HashMap<String, E>>,
    /// Window of each anchor that is a window: the key of the shared entries.
    windows: HashMap<String, String>,
}

impl<E: Element> NodeCache<E> {
    pub fn new() -> Self {
        NodeCache {
            anchors: HashMap::new(),
            children: HashMap::new(),
            parents: HashMap::new(),
            containers: HashMap::new(),
            windows: HashMap::new(),
        }
    }

    /// Key of the entries shared by all anchors of the window, or `scope` if it is not a window.
    fn place<'a>(&'a self, scope: &'a str) -> &'a str {
        self.windows.get(scope).map_or(scope, String::as_str)
    }

    fn forget(&mut self, scope: &str) {
        self.children.remove(scope);
        self.parents.remove(scope);
        self.containers.remove(scope);
        self.windows.remove(scope);
    }

    // ── Anchor ops ────────────────────────────────────────────────────────────

    pub fn element(&self, name: &str) -> Option<&E> {
        self.anchors.get(name).map(|n| &n.element)
    }

    pub fn node_id(&self, name: &str) -> Option<u64> {
        self.anchors.get(name).map(|n| n.id)
    }

    pub fn anchor_is_live(&self, name: &str) -> bool {
        self.anchors.get(name).is_some_and(|n| is_live(&n.element))
    }

    /// Insert an anchor element and return the assigned node ID.
    ///
    /// Automatically forgets what was found in this scope, since a new anchor
    /// pointer means previously discovered descendants may no longer be valid.
    pub fn insert(&mut self, name: String, element: E) -> u64 {
        let id = next_node_id();
        self.forget(&name);
        // An element without a window of its own reports 0.
        if let Some(hwnd) = element.hwnd().filter(|h| *h != 0) {
            self.windows.insert(name.clone(), format!("window {hwnd:#x}"));
        }
        self.anchors.insert(name, CachedNode { element, id });
        id
    }

    /// Returns all anchor names currently stored in the cache.
    pub fn anchor_names(&self) -> Vec<String> {
        self.anchors.keys().cloned().collect()
    }

    /// Remove an anchor and return the evicted node (used for log messages).
    ///
    /// Also forgets what was found in this scope.
    pub fn remove(&mut self, name: &str) -> Option<CachedNode<E>> {
        self.forget(name);
        self.anchors.remove(name)
    }

    // ── Found-cache ops ───────────────────────────────────────────────────────

    /// Return a clone of the cached found element for `(scope, sel_key)`, if any.
    pub fn found(&self, scope: &str, sel_key: &str) -> Option<E> {
        self.children.get(scope)?.get(sel_key).cloned()
    }

    /// Return a clone of the cached step-parent for `(scope, sel_key)`, if any.
    pub fn found_parent(&self, scope: &str, sel_key: &str) -> Option<E> {
        let of = |place: &str| self.parents.get(place)?.get(sel_key).cloned();
        of(scope).or_else(|| of(self.place(scope)))
    }

    /// Store a step-parent, or the found element itself if it has none.
    /// With `shared` the step-parent serves every anchor of the same window.
    pub fn set_found(
        &mut self,
        scope: &str,
        sel_key: String,
        el: E,
        parent: Option<E>,
        shared: bool,
    ) {
        self.remove_found(scope, &sel_key);
        let (map, place, value) = match parent {
            Some(p) if shared => {
                let place = self.place(scope).to_string();
                (&mut self.parents, place, p)
            }
            Some(p) => (&mut self.parents, scope.to_string(), p),
            None => (&mut self.children, scope.to_string(), el),
        };
        map.entry(place).or_default().insert(sel_key, value);
    }

    /// Take the remembered parent of the container `key`; it must be stored again after a search.
    pub fn take_container_parent(&mut self, scope: &str, key: &str) -> Option<E> {
        let place = self.place(scope).to_string();
        self.containers.get_mut(&place)?.remove(key)
    }

    pub fn set_container_parent(&mut self, scope: &str, key: String, parent: E) {
        let place = self.place(scope).to_string();
        self.containers
            .entry(place)
            .or_default()
            .insert(key, parent);
    }

    pub fn remove_found(&mut self, scope: &str, sel_key: &str) {
        let place = self.place(scope).to_string();
        for key in [scope, place.as_str()] {
            for map in [&mut self.children, &mut self.parents] {
                if let Some(m) = map.get_mut(key) {
                    m.remove(sel_key);
                }
            }
        }
    }
}
