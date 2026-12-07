//! Parallel recursive directory scanner and the compact, immutable result tree.

use rayon::prelude::*;
use std::collections::VecDeque;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Instant;

pub type NodeId = u32;
pub const NO_NODE: NodeId = u32::MAX;

#[derive(Clone, Copy, Debug)]
pub struct Node {
    name_off: u32,
    name_len: u32,
    pub parent: NodeId,
    pub first_child: NodeId,
    pub child_count: u32,
    pub size: u64,
    /// Number of files below this node (1 for a file).
    pub files: u64,
    /// Number of directories below this node (not counting itself).
    pub dirs: u64,
    pub is_dir: bool,
    /// Color category of the file extension (see `crate::colors`).
    pub category: u8,
    /// Directory could not be read (access denied etc.).
    pub error: bool,
}

/// Immutable scan result. Children of a node are stored contiguously and
/// sorted by size (largest first), which both the tree view and the treemap
/// layout rely on.
pub struct Tree {
    pub nodes: Vec<Node>,
    names: String,
    pub root_path: PathBuf,
    pub errors: u64,
    pub elapsed: std::time::Duration,
    pub cancelled: bool,
}

impl Tree {
    pub const ROOT: NodeId = 0;

    #[inline]
    pub fn node(&self, id: NodeId) -> &Node {
        &self.nodes[id as usize]
    }

    #[inline]
    pub fn name(&self, id: NodeId) -> &str {
        let n = self.node(id);
        &self.names[n.name_off as usize..(n.name_off + n.name_len) as usize]
    }

    #[inline]
    pub fn children(&self, id: NodeId) -> std::ops::Range<NodeId> {
        let n = self.node(id);
        n.first_child..n.first_child + n.child_count
    }

    pub fn len(&self) -> usize {
        self.nodes.len()
    }

    /// Full filesystem path of a node.
    pub fn path(&self, id: NodeId) -> PathBuf {
        let chain = self.ancestors(id);
        let mut p = self.root_path.clone();
        for &a in chain.iter().skip(1) {
            p.push(self.name(a));
        }
        p
    }

    /// Ancestor chain from the root down to (and including) `id`.
    pub fn ancestors(&self, id: NodeId) -> Vec<NodeId> {
        let mut chain = Vec::new();
        let mut cur = id;
        while cur != NO_NODE {
            chain.push(cur);
            cur = self.node(cur).parent;
        }
        chain.reverse();
        chain
    }

    /// Fraction of the parent's size (1.0 for the root).
    pub fn fraction_of_parent(&self, id: NodeId) -> f64 {
        let n = self.node(id);
        if n.parent == NO_NODE {
            return 1.0;
        }
        let p = self.node(n.parent).size;
        if p == 0 {
            0.0
        } else {
            n.size as f64 / p as f64
        }
    }

    pub fn fraction_of_root(&self, id: NodeId) -> f64 {
        let r = self.node(Self::ROOT).size;
        if r == 0 {
            0.0
        } else {
            self.node(id).size as f64 / r as f64
        }
    }
}

/// Live progress counters shared between the scan thread and the UI.
#[derive(Default)]
pub struct Progress {
    pub files: AtomicU64,
    pub dirs: AtomicU64,
    pub bytes: AtomicU64,
    pub errors: AtomicU64,
    pub cancel: AtomicBool,
    pub current: Mutex<String>,
}

pub struct ScanHandle {
    pub progress: Arc<Progress>,
    pub started: Instant,
    result: Arc<Mutex<Option<Tree>>>,
}

impl ScanHandle {
    pub fn cancel(&self) {
        self.progress.cancel.store(true, Ordering::Relaxed);
    }

    /// Takes the finished tree, if the scan is done.
    pub fn try_take(&self) -> Option<Tree> {
        self.result.lock().ok()?.take()
    }
}

/// Start scanning `root` on a background thread. `on_done` is invoked from the
/// scan thread when finished (used to wake up the UI).
pub fn start_scan(root: PathBuf, on_done: impl FnOnce() + Send + 'static) -> ScanHandle {
    let progress = Arc::new(Progress::default());
    let result = Arc::new(Mutex::new(None));
    let handle = ScanHandle {
        progress: progress.clone(),
        started: Instant::now(),
        result: result.clone(),
    };
    std::thread::Builder::new()
        .name("scanner".into())
        .spawn(move || {
            let t0 = Instant::now();
            // Dedicated pool with large stacks: work stealing can nest deep
            // directory recursions on one thread.
            let threads = std::thread::available_parallelism().map(|n| n.get()).unwrap_or(4).clamp(2, 16);
            let pool = rayon::ThreadPoolBuilder::new()
                .num_threads(threads)
                .stack_size(32 * 1024 * 1024)
                .thread_name(|i| format!("scan-{i}"))
                .build()
                .expect("failed to build scan thread pool");
            let name = root.to_string_lossy().into_owned();
            let raw = pool.install(|| scan_dir(&root, name, &progress));
            drop(pool);
            let cancelled = progress.cancel.load(Ordering::Relaxed);
            let mut tree = flatten(raw, root);
            tree.errors = progress.errors.load(Ordering::Relaxed);
            tree.elapsed = t0.elapsed();
            tree.cancelled = cancelled;
            if let Ok(mut r) = result.lock() {
                *r = Some(tree);
            }
            on_done();
        })
        .expect("failed to spawn scanner thread");
    handle
}

// ---------------------------------------------------------------------------
// Raw (nested) scan result

struct RawDir {
    name: String,
    size: u64,
    files_total: u64,
    dirs_total: u64,
    files: Vec<(String, u64)>,
    dirs: Vec<RawDir>,
    error: bool,
}

fn scan_dir(path: &Path, name: String, progress: &Progress) -> RawDir {
    let mut dir = RawDir {
        name,
        size: 0,
        files_total: 0,
        dirs_total: 0,
        files: Vec::new(),
        dirs: Vec::new(),
        error: false,
    };
    if progress.cancel.load(Ordering::Relaxed) {
        return dir;
    }
    progress.dirs.fetch_add(1, Ordering::Relaxed);
    if let Ok(mut cur) = progress.current.try_lock() {
        cur.clear();
        cur.push_str(&path.to_string_lossy());
    }

    let rd = match std::fs::read_dir(path) {
        Ok(rd) => rd,
        Err(_) => {
            dir.error = true;
            progress.errors.fetch_add(1, Ordering::Relaxed);
            return dir;
        }
    };

    let mut subdirs: Vec<(PathBuf, String)> = Vec::new();
    let mut local_bytes = 0u64;
    for entry in rd {
        let Ok(entry) = entry else {
            progress.errors.fetch_add(1, Ordering::Relaxed);
            continue;
        };
        // On Windows `file_type` comes from the directory listing itself
        // (no extra system call). Symlinks and junctions are not followed.
        let Ok(ft) = entry.file_type() else { continue };
        if ft.is_symlink() {
            continue;
        }
        let name = entry.file_name().to_string_lossy().into_owned();
        if ft.is_dir() {
            subdirs.push((entry.path(), name));
        } else {
            let size = entry.metadata().map(|m| m.len()).unwrap_or(0);
            local_bytes += size;
            dir.files.push((name, size));
        }
    }
    progress.files.fetch_add(dir.files.len() as u64, Ordering::Relaxed);
    progress.bytes.fetch_add(local_bytes, Ordering::Relaxed);

    dir.dirs = subdirs
        .into_par_iter()
        .map(|(p, n)| scan_dir(&p, n, progress))
        .collect();

    dir.size = local_bytes + dir.dirs.iter().map(|d| d.size).sum::<u64>();
    dir.files_total = dir.files.len() as u64 + dir.dirs.iter().map(|d| d.files_total).sum::<u64>();
    dir.dirs_total = dir.dirs.len() as u64 + dir.dirs.iter().map(|d| d.dirs_total).sum::<u64>();
    dir
}

// ---------------------------------------------------------------------------
// Flattening into the compact arena

enum Entry {
    Dir(RawDir),
    File(String, u64),
}

impl Entry {
    fn size(&self) -> u64 {
        match self {
            Entry::Dir(d) => d.size,
            Entry::File(_, s) => *s,
        }
    }
}

fn flatten(root: RawDir, root_path: PathBuf) -> Tree {
    let total = 1 + root.files_total + root.dirs_total;
    let mut nodes: Vec<Node> = Vec::with_capacity(total as usize);
    let mut names = String::new();

    let push_name = |names: &mut String, s: &str| -> (u32, u32) {
        let off = names.len() as u32;
        names.push_str(s);
        (off, s.len() as u32)
    };

    let (off, len) = push_name(&mut names, &root.name);
    nodes.push(Node {
        name_off: off,
        name_len: len,
        parent: NO_NODE,
        first_child: 0,
        child_count: 0,
        size: root.size,
        files: root.files_total,
        dirs: root.dirs_total,
        is_dir: true,
        category: 0,
        error: root.error,
    });

    // Breadth-first so that every node's children end up contiguous.
    let mut queue: VecDeque<(NodeId, RawDir)> = VecDeque::new();
    queue.push_back((0, root));
    while let Some((id, raw)) = queue.pop_front() {
        let mut entries: Vec<Entry> = Vec::with_capacity(raw.files.len() + raw.dirs.len());
        entries.extend(raw.dirs.into_iter().map(Entry::Dir));
        entries.extend(raw.files.into_iter().map(|(n, s)| Entry::File(n, s)));
        entries.sort_by(|a, b| b.size().cmp(&a.size()));

        let first = nodes.len() as NodeId;
        nodes[id as usize].first_child = first;
        nodes[id as usize].child_count = entries.len() as u32;
        for e in entries {
            let child_id = nodes.len() as NodeId;
            match e {
                Entry::Dir(d) => {
                    let (off, len) = push_name(&mut names, &d.name);
                    nodes.push(Node {
                        name_off: off,
                        name_len: len,
                        parent: id,
                        first_child: 0,
                        child_count: 0,
                        size: d.size,
                        files: d.files_total,
                        dirs: d.dirs_total,
                        is_dir: true,
                        category: 0,
                        error: d.error,
                    });
                    queue.push_back((child_id, d));
                }
                Entry::File(n, s) => {
                    let (off, len) = push_name(&mut names, &n);
                    nodes.push(Node {
                        name_off: off,
                        name_len: len,
                        parent: id,
                        first_child: 0,
                        child_count: 0,
                        size: s,
                        files: 1,
                        dirs: 0,
                        is_dir: false,
                        category: crate::colors::category_of(&n),
                        error: false,
                    });
                }
            }
        }
    }
    names.shrink_to_fit();

    Tree {
        nodes,
        names,
        root_path,
        errors: 0,
        elapsed: Default::default(),
        cancelled: false,
    }
}
