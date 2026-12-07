//! Squarified treemap layout.
//!
//! The layout is computed once for the whole tree (and again when the
//! aspect ratio of the view changes noticeably). Every node stores its rect
//! *relative to its parent's content rect* in `[0,1]` coordinates. This keeps
//! `f32` precise at any zoom level: absolute screen rects are derived top-down
//! in `f64` while rendering.

use crate::scan::{NodeId, Tree};

#[derive(Clone, Copy, Default, Debug)]
pub struct RelRect {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

pub struct Layout {
    pub rects: Vec<RelRect>,
    /// Width / height of the root rect this layout was computed for.
    pub aspect: f64,
}

#[derive(Clone, Copy)]
struct R {
    x: f64,
    y: f64,
    w: f64,
    h: f64,
}

pub fn compute(tree: &Tree, aspect: f64) -> Layout {
    let aspect = aspect.clamp(0.05, 20.0);
    let mut rects = vec![RelRect::default(); tree.len()];
    rects[Tree::ROOT as usize] = RelRect { x: 0.0, y: 0.0, w: 1.0, h: 1.0 };

    let mut out: Vec<R> = Vec::new();
    let mut stack: Vec<(NodeId, R)> = vec![(Tree::ROOT, R { x: 0.0, y: 0.0, w: aspect, h: 1.0 })];
    while let Some((id, r)) = stack.pop() {
        let node = tree.node(id);
        if node.child_count == 0 || node.size == 0 {
            continue;
        }
        let range = tree.children(id);
        let sizes = &tree.nodes[range.start as usize..range.end as usize];
        out.clear();
        squarify(sizes.iter().map(|n| n.size), node.size, r, &mut out);
        for (i, cr) in out.iter().enumerate() {
            let cid = range.start + i as NodeId;
            rects[cid as usize] = RelRect {
                x: ((cr.x - r.x) / r.w) as f32,
                y: ((cr.y - r.y) / r.h) as f32,
                w: (cr.w / r.w) as f32,
                h: (cr.h / r.h) as f32,
            };
            let c = tree.node(cid);
            if c.is_dir && c.child_count > 0 && cr.w > 0.0 && cr.h > 0.0 {
                stack.push((cid, *cr));
            }
        }
    }
    Layout { rects, aspect }
}

/// Lays out `sizes` (sorted descending) inside `rect`. Zero sizes get empty rects.
fn squarify(sizes: impl ExactSizeIterator<Item = u64> + Clone, total: u64, rect: R, out: &mut Vec<R>) {
    let n = sizes.len();
    let scale = rect.w * rect.h / total as f64;
    let areas: Vec<f64> = sizes.map(|s| s as f64 * scale).collect();

    let (mut x, mut y, mut w, mut h) = (rect.x, rect.y, rect.w, rect.h);
    let mut i = 0;
    while i < n {
        if areas[i] <= 0.0 {
            // Sorted descending: everything that follows is empty too.
            for _ in i..n {
                out.push(R { x, y, w: 0.0, h: 0.0 });
            }
            return;
        }
        let short = w.min(h).max(1e-300);
        let s2 = short * short;
        // Grow the row while the worst aspect ratio improves.
        let max = areas[i];
        let mut sum = 0.0;
        let mut worst_prev = f64::INFINITY;
        let mut j = i;
        while j < n && areas[j] > 0.0 {
            let new_sum = sum + areas[j];
            let min = areas[j];
            let ns2 = new_sum * new_sum;
            let worst = (s2 * max / ns2).max(ns2 / (s2 * min));
            if worst > worst_prev {
                break;
            }
            worst_prev = worst;
            sum = new_sum;
            j += 1;
        }
        let last_row = j >= n || areas[j] <= 0.0;
        if w >= h {
            // Column on the left side.
            let thick = if last_row { w } else { (sum / h).min(w) };
            let mut cy = y;
            for k in i..j {
                let ih = if k + 1 == j { y + h - cy } else { areas[k] / thick };
                out.push(R { x, y: cy, w: thick, h: ih.max(0.0) });
                cy += ih;
            }
            x += thick;
            w -= thick;
        } else {
            // Row at the top.
            let thick = if last_row { h } else { (sum / w).min(h) };
            let mut cx = x;
            for k in i..j {
                let iw = if k + 1 == j { x + w - cx } else { areas[k] / thick };
                out.push(R { x: cx, y, w: iw.max(0.0), h: thick });
                cx += iw;
            }
            y += thick;
            h -= thick;
        }
        w = w.max(0.0);
        h = h.max(0.0);
        i = j;
    }
}
